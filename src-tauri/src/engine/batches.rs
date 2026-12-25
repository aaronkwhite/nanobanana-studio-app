//! Batches at Google: sent once under our own name, looked up by it when the answer got lost, checked now and then,
//! and collected by key.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;

use serde_json::{json, Value};

use super::files::{self, SaveError};
use super::google::{self, BatchState, CallError};
use super::rules::count;
use super::store::{self, AttemptRow, AttemptState, BatchRow, BatchRowState};
use super::types::{Actor, CardState};
use super::view::{GONE, MAYBE_GONE};
use super::work::{back_to_waiting, finish_ready, finish_without, is_outdated, UNREADABLE};
use super::{key_print, now_ms, Engine, Result};

const MOST_TRIES: u32 = 3;
/// Google drops a batch after 48 hours. After that there is nothing left to find.
const LOOK_FOR_MS: i64 = 48 * 60 * 60 * 1000;
const WAIT_FOR_MS: i64 = 72 * 60 * 60 * 1000;

type Checked = std::result::Result<(), CallError>;

/// What became of the attempts in a batch that has no picture for them.
fn end_all(db: &rusqlite::Connection, batch_id: &str, state: AttemptState, why: &str) -> Result<()> {
    for a in store::attempts_of_batch(db, batch_id)?.into_iter().filter(|a| a.error.as_deref() != Some(UNREADABLE)) {
        if a.state.is_open() || a.state == AttemptState::Unclear && state != AttemptState::Unclear {
            finish_without(db, &a.id, state, why)?;
        }
    }
    Ok(())
}

impl Engine {
    fn change_batch(&self, id: &str, f: impl FnOnce(&rusqlite::Connection, &mut BatchRow) -> Result<()>) {
        let done = self.tx(|db| {
            let mut b = store::batch(db, id)?;
            f(db, &mut b)?;
            store::save_batch(db, &b)
        });
        if let Err(e) = done {
            log::error!("A batch could not be written down: {}", e.message);
        }
    }

    fn end_batch(&self, id: &str, batch: BatchRowState, attempts: AttemptState, why: &str) {
        self.change_batch(id, |db, b| {
            b.state = batch;
            b.next_check = None;
            end_all(db, id, attempts, why)
        });
    }

    /// Google did not take it. Tries again later, a few times when Google was busy, for as long as there is no connection.
    fn send_later(&self, id: &str, error: &CallError) {
        let timing = &self.inner.timing;
        self.change_batch(id, |db, b| {
            b.creating = false;
            for mut a in store::attempts_of_batch(db, id)?.into_iter().filter(|a| a.state == AttemptState::Sending) {
                a.state = AttemptState::Queued;
                store::save_attempt(db, &a)?;
            }
            if *error == CallError::NotSent {
                b.next_check = Some(now_ms() + timing.offline_ms);
            } else if b.tries < MOST_TRIES {
                b.next_check = Some(now_ms() + (timing.busy_ms << b.tries));
                b.tries += 1;
            } else {
                b.state = BatchRowState::Failed;
                b.next_check = None;
                end_all(db, id, AttemptState::Failed, &error.say())?;
            }
            Ok(())
        });
    }

    pub(super) async fn send_batch(&self, id: &str) {
        let Ok((batch, attempts, settings)) = self.read(|db| Ok((store::batch(db, id)?, store::attempts_of_batch(db, id)?, self.settings_in(db)?))) else { return };
        if batch.cancel_wanted {
            return self.end_batch(id, BatchRowState::Cancelled, AttemptState::Cancelled, "Cancelled");
        }
        // The cards line up again, which checks today's limits and whether agents are still on.
        if attempts.iter().any(|a| is_outdated(a, &settings)) {
            return self.unmake(id);
        }
        // Without a key it goes back to the cards, which wait for one.
        let Some(key) = self.key().ok().flatten() else { return self.unmake(id) };
        let file = self.scratch().join(format!("{id}.jsonl"));
        let sent = self.send_file(&batch, attempts, &key, &file).await;
        let _ = std::fs::remove_file(&file);
        if let Some(error) = sent {
            self.heard(Some(&error));
            match &error {
                e if e.is_account() => {
                    self.unmake(id);
                    self.stop_for_key(&error, None);
                }
                CallError::Refused { .. } => self.end_batch(id, BatchRowState::Failed, AttemptState::Failed, &error.say()),
                _ => self.send_later(id, &error),
            }
        }
    }

    fn unmake(&self, id: &str) {
        let done = self.tx(|db| {
            for a in store::attempts_of_batch(db, id)?.iter().filter(|a| matches!(a.state, AttemptState::Queued | AttemptState::Sending)) {
                back_to_waiting(db, &a.id)?;
            }
            // It was on its way, so its pictures do not wait for the others again.
            let mut run = store::run(db, &store::batch(db, id)?.run_id)?;
            run.send_now = true;
            store::save_run(db, &run)?;
            store::drop_batch(db, id)
        });
        if let Err(e) = done {
            log::error!("A batch could not be taken apart: {}", e.message);
        }
    }

    /// An error means the batch was not made.
    async fn send_file(&self, batch: &BatchRow, attempts: Vec<AttemptRow>, key: &str, path: &PathBuf) -> Option<CallError> {
        let id = &batch.id;
        let no_room = || CallError::Refused { status: 0, message: "the batch could not be prepared on this Mac.".into() };
        if std::fs::create_dir_all(self.scratch()).is_err() {
            return Some(no_room());
        }
        let Ok(mut out) = std::fs::File::create(path) else { return Some(no_room()) };
        let mut lines = 0;
        for a in attempts.iter().filter(|a| a.state == AttemptState::Queued) {
            match self.request_for(a).await {
                Ok((_, request)) => {
                    if writeln!(out, "{}", json!({ "key": a.id, "request": request })).is_err() {
                        return Some(no_room());
                    }
                    lines += 1;
                }
                Err(why) => {
                    let _ = self.tx(|db| finish_without(db, &a.id, AttemptState::Failed, &why));
                }
            }
        }
        if lines == 0 {
            self.change_batch(id, |_, b| {
                b.state = BatchRowState::Failed;
                Ok(())
            });
            return None;
        }
        // Uploading costs nothing and may be repeated, so an unclear end is simply tried again.
        let file = match self.inner.google.upload(key, path, id).await {
            Ok(file) => file,
            Err(CallError::Unclear) => return Some(CallError::Busy),
            Err(e) => return Some(e),
        };
        let go = self.tx(|db| {
            let mut b = store::batch(db, id)?;
            // Creating it twice would pay twice.
            if b.creating || b.cancel_wanted || b.state != BatchRowState::Sending || self.settings_in(db)?.paused || self.key()?.as_deref() != Some(key) {
                return Ok(false);
            }
            // It got past midnight, or agents were turned off. Starting over checks both.
            let settings = self.settings_in(db)?;
            if store::attempts_of_batch(db, id)?.iter().any(|a| is_outdated(a, &settings)) {
                return Ok(false);
            }
            b.creating = true;
            b.key_print = Some(key_print(key));
            b.sent = Some(now_ms());
            b.next_check = None;
            b.count = lines;
            store::save_batch(db, &b)?;
            for mut a in store::attempts_of_batch(db, id)?.into_iter().filter(|a| a.state == AttemptState::Queued) {
                a.state = AttemptState::Sending;
                store::save_attempt(db, &a)?;
            }
            Ok(true)
        });
        if !go.unwrap_or(false) {
            return None;
        }
        match self.inner.google.create_batch(key, &batch.model, id, &file).await {
            Ok(name) => {
                self.heard(None);
                self.change_batch(id, |db, b| {
                    self.is_at_google(db, b, name)?;
                    b.checks = 0;
                    b.next_check = Some(now_ms() + self.inner.timing.check_after(0));
                    store::event(db, &b.run_id, None, &Actor::You, &format!("Sent {} to Google in a batch", count(b.count as usize, "picture")), None)
                });
                None
            }
            Err(CallError::Unclear) => {
                self.change_batch(id, |_, b| {
                    b.state = BatchRowState::Unclear;
                    b.next_check = Some(now_ms() + self.inner.timing.look_ms);
                    Ok(())
                });
                None
            }
            Err(e) => Some(e),
        }
    }

    fn is_at_google(&self, db: &rusqlite::Connection, b: &mut BatchRow, name: String) -> Result<()> {
        b.google_name = Some(name);
        b.state = BatchRowState::AtGoogle;
        for mut a in store::attempts_of_batch(db, &b.id)? {
            if matches!(a.state, AttemptState::Sending | AttemptState::Unclear) {
                a.state = AttemptState::AtGoogle;
                a.error = None;
                store::save_attempt(db, &a)?;
                if let Ok(mut card) = store::card(db, &a.card_id) {
                    if card.active.as_ref() == Some(&a.id) && card.state == CardState::Unclear {
                        card.state = CardState::Working;
                        card.error = None;
                        store::save_card(db, &card)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Asks Google about a batch and collects it when it is done.
    pub(super) async fn look_at_batch(&self, id: &str) -> Checked {
        let Ok(batch) = self.read(|db| store::batch(db, id)) else { return Ok(()) };
        if !batch.state.is_open() || batch.state == BatchRowState::Sending && !batch.creating {
            return Ok(());
        }
        let key = match self.key() {
            Ok(Some(key)) => key,
            Ok(None) => {
                self.needs_its_key(id);
                return Err(CallError::Refused { status: 401, message: String::new() });
            }
            // The Keychain did not answer, which says nothing about the key.
            Err(e) => {
                self.change_batch(id, |_, b| {
                    b.next_check = Some(now_ms() + self.inner.timing.offline_ms);
                    Ok(())
                });
                return Err(CallError::Refused { status: 0, message: e.message });
            }
        };
        let own_key = batch.key_print.is_none() || batch.key_print == Some(key_print(&key));
        let checked = self.look(&batch, &key, own_key).await;
        self.heard(checked.as_ref().err());
        if let Err(e) = &checked {
            if matches!(e, CallError::NotSent) {
                self.change_batch(id, |_, b| {
                    b.next_check = Some(now_ms() + self.inner.timing.offline_ms);
                    Ok(())
                });
            } else if e.is_account() && !own_key {
                self.needs_its_key(id);
            } else {
                self.check_later(id);
                if e.is_account() {
                    self.stop_for_key(e, None);
                }
            }
        }
        checked
    }

    /// The key in use cannot see this batch. It is left alone until the key changes.
    fn needs_its_key(&self, id: &str) {
        self.change_batch(id, |_, b| {
            b.needs_key = true;
            b.next_check = None;
            Ok(())
        });
    }

    fn check_later(&self, id: &str) {
        self.change_batch(id, |_, b| {
            b.last_checked = Some(now_ms());
            b.checks += 1;
            b.next_check = Some(now_ms() + self.inner.timing.check_after(b.checks));
            Ok(())
        });
    }

    async fn look(&self, batch: &BatchRow, key: &str, own_key: bool) -> Checked {
        let id = &batch.id;
        let google = &self.inner.google;
        let age = now_ms() - batch.sent.unwrap_or(batch.created);
        let name = match &batch.google_name {
            Some(name) => name.clone(),
            None => match google.find_batch(key, id).await? {
                Some(name) => {
                    self.change_batch(id, |db, b| self.is_at_google(db, b, name.clone()));
                    name
                }
                None if !own_key => {
                    self.needs_its_key(id);
                    return Ok(());
                }
                None => {
                    self.check_later(id);
                    self.change_batch(id, |db, b| {
                        b.state = BatchRowState::Unclear;
                        if age > LOOK_FOR_MS {
                            b.next_check = None;
                        }
                        // Google's list can be a moment behind, so one look is not enough.
                        if b.checks >= 2 {
                            end_all(db, id, AttemptState::Unclear, "Google may or may not have received this batch.")?;
                        }
                        Ok(())
                    });
                    return Ok(());
                }
            },
        };
        let answer = match google.get_batch(key, &name).await {
            Err(CallError::Refused { status: 404, .. }) => {
                if own_key {
                    self.end_batch(id, BatchRowState::Failed, AttemptState::Unclear, MAYBE_GONE);
                } else {
                    self.needs_its_key(id);
                }
                return Ok(());
            }
            answer => answer?,
        };
        self.change_batch(id, |_, b| {
            b.google_state = answer.word.clone();
            b.last_checked = Some(now_ms());
            Ok(())
        });
        let why = match answer.state {
            BatchState::Waiting if age > WAIT_FOR_MS => {
                self.end_batch(id, BatchRowState::Unclear, AttemptState::Unclear, "Google did not finish this batch.");
                return Ok(());
            }
            BatchState::Waiting => {
                self.check_later(id);
                let wants_out = self.read(|db| store::batch(db, id)).is_ok_and(|b| b.cancel_wanted);
                if wants_out {
                    google.cancel_batch(key, &name).await?;
                    self.change_batch(id, |_, b| {
                        b.checks = 0;
                        b.next_check = Some(now_ms() + self.inner.timing.check_after(0));
                        Ok(())
                    });
                }
                return Ok(());
            }
            BatchState::Succeeded => "Google sent nothing back for this picture.".to_string(),
            BatchState::Failed => match &answer.error {
                Some(message) => format!("Google could not make this batch: {message}"),
                None => "Google could not make this batch and gave no reason.".into(),
            },
            BatchState::Expired => "Google did not get to this batch within 48 hours.".into(),
            BatchState::Cancelled => "The batch was cancelled.".into(),
        };
        let cancelled = answer.state == BatchState::Cancelled;
        self.change_batch(id, |_, b| {
            b.state = BatchRowState::Saving;
            b.next_check = Some(now_ms() + self.inner.timing.save_ms);
            Ok(())
        });
        self.tell(super::Notice::Changed);
        let mut whole = true;
        if answer.has_results() {
            // Nowhere to put them yet, so they are not fetched over and over.
            let folder = self.settings().map(|s| s.image_folder).unwrap_or_default();
            let theirs = self.read(|db| store::attempts_of_batch(db, id)).ok().and_then(|all| all.into_iter().next()).map(|a| a.folder);
            if !files::can_write(&folder) && !theirs.is_some_and(|f| f != folder && files::can_write(&f)) {
                return Ok(());
            }
            let mut path = None;
            if let Some(file) = &answer.file {
                let to = self.scratch().join(format!("{id}.results"));
                if std::fs::create_dir_all(self.scratch()).is_err() {
                    return Err(CallError::Unclear);
                }
                match google.download(key, file, &to).await {
                    Err(CallError::Refused { status: 404, .. }) if own_key => {
                        self.end_batch(id, BatchRowState::Failed, AttemptState::Unclear, GONE);
                        return Ok(());
                    }
                    Err(CallError::Refused { status: 404, .. }) => {
                        self.needs_its_key(id);
                        return Ok(());
                    }
                    done => {
                        if done.is_err() {
                            let _ = std::fs::remove_file(&to);
                        }
                        done?;
                        path = Some(to);
                    }
                }
            }
            let (engine, batch_id) = (self.clone(), id.clone());
            whole = tokio::task::spawn_blocking(move || {
                let whole = engine.collect(&batch_id, path.as_deref(), answer.inline);
                if let Some(path) = path {
                    let _ = std::fs::remove_file(path);
                }
                whole
            })
            .await
            .unwrap_or(false);
        }
        if !whole {
            // Stays "saving". The results are still at Google and are fetched again.
            return Ok(());
        }
        self.change_batch(id, |db, b| {
            let left = if cancelled { AttemptState::Cancelled } else { AttemptState::Failed };
            end_all(db, id, left, &why)?;
            let saved = store::attempts_of_batch(db, id)?.iter().filter(|a| a.state == AttemptState::Ready).count();
            b.state = match answer.state {
                BatchState::Cancelled => BatchRowState::Cancelled,
                BatchState::Succeeded => BatchRowState::Done,
                _ if saved > 0 => BatchRowState::Done,
                _ => BatchRowState::Failed,
            };
            b.next_check = None;
            store::event(db, &b.run_id, None, &Actor::You, &format!("Batch is back with {}", count(saved, "picture")), None)
        });
        Ok(())
    }

    /// Saves each result under its key. False when the disk said no and it has to be done again.
    fn collect(&self, id: &str, file: Option<&std::path::Path>, inline: Vec<Value>) -> bool {
        let Ok(attempts) = self.read(|db| store::attempts_of_batch(db, id)) else { return false };
        let mut waiting: HashMap<String, AttemptRow> = attempts.into_iter().filter(|a| a.state.is_open() || a.state == AttemptState::Unclear).map(|a| (a.id.clone(), a)).collect();
        let lines: Box<dyn Iterator<Item = Option<Value>>> = match file {
            Some(path) => match std::fs::File::open(path) {
                Ok(f) => Box::new(BufReader::new(f).split(b'\n').map(|line| line.ok().and_then(|l| serde_json::from_slice(&l).ok()))),
                Err(_) => return false,
            },
            None => Box::new(inline.into_iter().map(Some)),
        };
        for line in lines.flatten() {
            let Some((key, answer)) = google::read_result(&line) else { continue };
            let Some(a) = waiting.remove(&key) else { continue };
            let done = match answer.and_then(|answer| google::read_picture(&answer)) {
                Ok(bytes) => match self.save_picture(&a, &bytes) {
                    Ok(saved) => self.tx(|db| finish_ready(db, &a.id, &saved)),
                    Err(SaveError::NotAPicture) => self.tx(|db| finish_without(db, &a.id, AttemptState::Unclear, UNREADABLE)),
                    Err(SaveError::Disk(_)) => return false,
                },
                Err(why) => self.tx(|db| finish_without(db, &a.id, AttemptState::Failed, &why)),
            };
            if done.is_err() {
                return false;
            }
            self.after_change(None);
        }
        true
    }
}
