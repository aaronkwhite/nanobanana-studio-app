//! The background worker: sends what `plan` lined up, saves what comes back, exports, and starts again after a crash.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use rusqlite::Connection;
use serde_json::Value;

use super::files::{self, SaveError, Saved};
use super::google::{self, CallError};
use super::rules::{self, EXPORT};
use super::store::{self, Ask, AttemptRow, AttemptState, BatchRowState, CardRow, Sending};
use super::types::*;
use super::{new_id, now_ms, now_text, view, Engine, Result};

pub const MOST_LIVE: usize = 4;
const MOST_TRIES: u32 = 3;

/// What an answer means for the database. Kept and tried again when the database cannot be written, as on a full disk.
pub(super) type Write = Arc<dyn Fn(&Connection) -> Result<()> + Send + Sync>;

/// It was paid for, so nobody but a person may try it again.
pub(super) const UNREADABLE: &str = "Google sent a picture that could not be opened. It was charged. The file is in the Originals folder.";

/// Takes the name off the list of things being worked on when the work ends, however it ends.
pub(super) struct Busy {
    engine: Engine,
    id: String,
}

impl Drop for Busy {
    fn drop(&mut self) {
        self.engine.inner.busy.lock().unwrap().remove(&self.id);
        self.engine.inner.poke.notify_one();
    }
}

impl Engine {
    /// None when it is being worked on already.
    pub(super) fn begin(&self, id: &str) -> Option<Busy> {
        self.inner.busy.lock().unwrap().insert(id.to_string()).then(|| Busy { engine: self.clone(), id: id.into() })
    }

    fn spawn(&self, work: impl std::future::Future<Output = ()> + Send + 'static) {
        let mut tasks = self.inner.tasks.lock().unwrap();
        while tasks.try_join_next().is_some() {}
        tasks.spawn(work);
    }

    pub(super) async fn work(&self) {
        while !self.inner.stopped.load(std::sync::atomic::Ordering::SeqCst) {
            match self.plan() {
                Ok(true) => self.tell(super::Notice::Changed),
                Ok(false) => {}
                Err(e) => log::error!("Planning failed: {}", e.message),
            }
            let next = self.start_due().unwrap_or_else(|e| {
                log::error!("Starting work failed: {}", e.message);
                now_ms() + 5_000
            });
            let wait = (next - now_ms()).clamp(5, 60_000) as u64;
            tokio::select! {
                _ = self.inner.poke.notified() => {}
                _ = tokio::time::sleep(Duration::from_millis(wait)) => {}
            }
        }
    }

    /// Starts everything that is due and returns when to look again.
    fn start_due(&self) -> Result<i64> {
        let now = now_ms();
        let mut next = now + 60_000;
        let mut due = |at: i64| {
            if at > now {
                next = next.min(at);
            }
            at <= now
        };

        // Before anything that writes, so a full disk cannot keep it from being tried.
        let ids: Vec<String> = self.inner.unwritten.lock().unwrap().iter().filter(|(_, (at, _))| due(*at)).map(|(id, _)| id.clone()).collect();
        for id in ids {
            let Some(_busy) = self.begin(&id) else { continue };
            let Some((_, write)) = self.inner.unwritten.lock().unwrap().remove(&id) else { continue };
            self.write_down(&id, write);
        }
        let ids: Vec<String> = self.inner.unsaved.lock().unwrap().iter().filter(|(_, (at, _))| due(*at)).map(|(id, _)| id.clone()).collect();
        for id in ids {
            let Some(busy) = self.begin(&id) else { continue };
            let found = self.read(|db| store::attempt(db, &id));
            let Some((_, bytes)) = self.inner.unsaved.lock().unwrap().remove(&id) else { continue };
            let Ok(a) = found else { continue };
            let engine = self.clone();
            self.spawn(async move {
                engine.keep(a, bytes).await;
                drop(busy);
            });
        }

        let mut claimed = false;
        let (paused, unsettled, exports, batches, holds) = self.read(|db| {
            let mut exports = vec![];
            let mut holds = vec![];
            for run in store::open_runs(db)? {
                for card in store::cards(db, &run.id)? {
                    holds.extend(card.hold_until);
                    if card.state == CardState::Working && card.active.is_none() && view::step_kind(&run, &card) == EXPORT {
                        exports.push(card.id);
                    }
                }
            }
            Ok((self.settings_in(db)?.paused, store::unsettled_attempts(db)?, exports, store::open_batches(db)?, holds))
        })?;
        for at in holds {
            due(at);
        }

        if !paused {
            let mut free = MOST_LIVE.saturating_sub(unsettled.iter().filter(|a| a.state == AttemptState::Sending && a.batch_id.is_none()).count());
            for a in unsettled.iter().filter(|a| a.state == AttemptState::Queued && a.batch_id.is_none()) {
                if free == 0 {
                    break;
                }
                if !due(a.not_before) {
                    continue;
                }
                let Some(busy) = self.begin(&a.id) else { continue };
                if let Some(a) = self.claim(&a.id)? {
                    free -= 1;
                    claimed = true;
                    let engine = self.clone();
                    self.spawn(async move {
                        engine.live(a).await;
                        drop(busy);
                    });
                }
            }
        }
        if claimed {
            self.tell(super::Notice::Changed);
        }
        for id in exports {
            let Some(busy) = self.begin(&id) else { continue };
            let engine = self.clone();
            self.spawn(async move {
                let worker = engine.clone();
                let _ = tokio::task::spawn_blocking(move || worker.export(&id)).await;
                engine.after_change(None);
                drop(busy);
            });
        }
        for b in batches {
            let sending = b.state == BatchRowState::Sending && !b.creating;
            if sending && paused && !b.cancel_wanted {
                continue;
            }
            let Some(at) = b.next_check.or(sending.then_some(0)) else { continue };
            if due(at) {
                let Some(busy) = self.begin(&b.id) else { continue };
                let engine = self.clone();
                self.spawn(async move {
                    if sending {
                        engine.send_batch(&b.id).await;
                    } else {
                        let _ = engine.look_at_batch(&b.id).await;
                    }
                    engine.after_change(None);
                    drop(busy);
                });
            }
        }
        Ok(next)
    }

    /// Says "sending" in the database before anything is sent. From here on a crash means nobody knows.
    fn claim(&self, id: &str) -> Result<Option<AttemptRow>> {
        self.tx(|db| {
            let mut a = store::attempt(db, id)?;
            let settings = self.settings_in(db)?;
            if a.state != AttemptState::Queued || settings.paused {
                return Ok(None);
            }
            // It lines up again, which checks today's limits and whether agents are still on.
            if is_outdated(&a, &settings) {
                back_to_waiting(db, id)?;
                return Ok(None);
            }
            a.state = AttemptState::Sending;
            store::save_attempt(db, &a)?;
            Ok(Some(a))
        })
    }

    /// The model and the body to send. An error means a file is gone, and nothing was sent.
    pub(super) async fn request_for(&self, a: &AttemptRow) -> std::result::Result<(String, Value), String> {
        let gone = || "One of the pictures this needs is not on this Mac anymore.".to_string();
        let a = a.clone();
        let mut paths: Vec<Option<String>> = vec![];
        let found = self.read(|db| {
            let mut paths = vec![];
            match &a.request {
                Sending::Prompts { .. } => {}
                Sending::Image { base, refs, .. } => {
                    if let Some(base) = base {
                        paths.push(store::attempt(db, base)?.path);
                    }
                    for id in refs {
                        paths.push(store::reference(db, id)?.map(|r| r.path));
                    }
                }
                Sending::Upscale { base } => paths.push(store::attempt(db, base)?.path),
            }
            Ok(paths)
        });
        paths.extend(found.map_err(|_| gone())?);
        let build = move || {
            let whole = matches!(a.request, Sending::Upscale { .. });
            let mut pictures = vec![];
            for path in paths {
                pictures.push(path.and_then(|p| files::for_request(&p, whole))?);
            }
            Some(match &a.request {
                Sending::Prompts { idea, instructions, per_idea } => (a.options.model.clone(), google::prompts_body(idea, instructions, *per_idea)),
                Sending::Image { text, .. } => (a.options.model.clone(), google::image_body(text, pictures, &a.options)),
                Sending::Upscale { .. } => (a.options.model.clone(), google::upscale_body(pictures.pop()?, &a.options.size)),
            })
        };
        tokio::task::spawn_blocking(build).await.ok().flatten().ok_or_else(gone)
    }

    async fn live(&self, a: AttemptRow) {
        let (model, body) = match self.request_for(&a).await {
            Ok(ready) => ready,
            Err(why) => return self.settle(&a.id, AttemptState::Failed, &why),
        };
        let Some(key) = self.key().ok().flatten() else {
            // Removed a moment ago. The card waits for a new one.
            let id = a.id.clone();
            return self.write_down(&a.id, Arc::new(move |db| back_to_waiting(db, &id)));
        };
        let answer = self.inner.google.generate(&key, &model, &body).await;
        self.heard(answer.as_ref().err());
        let answer = match answer {
            Ok(answer) => answer,
            Err(CallError::Unclear) => return self.settle(&a.id, AttemptState::Unclear, "The connection dropped before Google answered. This may have been charged."),
            Err(CallError::NotSent) => return self.wait_again(&a.id, false),
            Err(CallError::Busy) if a.tries < MOST_TRIES => return self.wait_again(&a.id, true),
            Err(e) if e.is_account() => return self.stop_for_key(&e, Some(&a.id)),
            Err(e) => return self.settle(&a.id, AttemptState::Failed, &e.say()),
        };
        if let Sending::Prompts { per_idea, .. } = &a.request {
            return match google::read_prompts(&answer, *per_idea) {
                Ok((prompts, cost)) => {
                    let id = a.id.clone();
                    self.write_down(&a.id, Arc::new(move |db| finish_prompts(db, &id, &prompts, cost)));
                }
                Err(why) => self.settle(&a.id, AttemptState::Failed, &why),
            };
        }
        match google::read_picture(&answer) {
            Ok(bytes) => self.keep(a, bytes).await,
            Err(why) => self.settle(&a.id, AttemptState::Failed, &why),
        }
    }

    /// Into the folder it was lined up for, or else the one picked since.
    pub(super) fn save_picture(&self, a: &AttemptRow, bytes: &[u8]) -> std::result::Result<Saved, SaveError> {
        let saved = files::save_picture(&a.folder, &self.thumbs(), &a.id, bytes);
        let Err(SaveError::Disk(_)) = &saved else { return saved };
        match self.settings() {
            Ok(now) if now.image_folder != a.folder => files::save_picture(&now.image_folder, &self.thumbs(), &a.id, bytes),
            _ => saved,
        }
    }

    /// The file first, then the row. A paid picture that cannot be written stays in memory and is tried again.
    async fn keep(&self, a: AttemptRow, bytes: Vec<u8>) {
        let (engine, row) = (self.clone(), a.clone());
        let saved = tokio::task::spawn_blocking(move || (engine.save_picture(&row, &bytes), bytes)).await;
        let Ok((saved, bytes)) = saved else { return self.settle(&a.id, AttemptState::Unclear, UNREADABLE) };
        match saved {
            Ok(saved) => {
                let id = a.id.clone();
                self.write_down(&a.id, Arc::new(move |db| finish_ready(db, &id, &saved)));
            }
            Err(SaveError::NotAPicture) => self.settle(&a.id, AttemptState::Unclear, UNREADABLE),
            Err(SaveError::Disk(e)) => {
                log::warn!("A picture could not be written: {}", e.kind());
                self.inner.unsaved.lock().unwrap().insert(a.id.clone(), (now_ms() + self.inner.timing.save_ms, bytes));
                // Only for the screens. On a full disk this fails too, and the picture is still tried again.
                let _ = self.tx(|db| {
                    let mut a = store::attempt(db, &a.id)?;
                    a.state = AttemptState::Saving;
                    store::save_attempt(db, &a)
                });
                self.after_change(None);
            }
        }
    }

    /// Back in line: Google did not take it, so sending it again cannot pay twice.
    fn wait_again(&self, id: &str, busy: bool) {
        let (attempt, busy_ms, offline_ms) = (id.to_string(), self.inner.timing.busy_ms, self.inner.timing.offline_ms);
        self.write_down(
            id,
            Arc::new(move |db| {
                let mut a = store::attempt(db, &attempt)?;
                if store::card(db, &a.card_id).is_ok_and(|c| c.stopping) {
                    return finish_without(db, &attempt, AttemptState::Cancelled, "Cancelled");
                }
                a.state = AttemptState::Queued;
                a.not_before = now_ms() + if busy { busy_ms << a.tries } else { offline_ms };
                a.tries += u32::from(busy);
                store::save_attempt(db, &a)
            }),
        );
    }

    fn settle(&self, id: &str, state: AttemptState, why: &str) {
        let (attempt, why) = (id.to_string(), why.to_string());
        self.write_down(id, Arc::new(move |db| finish_without(db, &attempt, state, &why)));
    }

    fn write_down(&self, id: &str, write: Write) {
        if let Err(e) = self.tx(|db| write(db)) {
            log::error!("A result could not be written down: {}", e.message);
            // An attempt that is gone has nothing left to write.
            if self.read(|db| store::attempt(db, id)).is_ok() {
                self.inner.unwritten.lock().unwrap().insert(id.into(), (now_ms() + self.inner.timing.save_ms, write));
            }
        }
        self.after_change(None);
    }

    /// Google turned the key away: takes everything that is not sent out of the line, tells the person once, and leaves
    /// the cards waiting until a key works.
    pub(super) fn stop_for_key(&self, error: &CallError, refused: Option<&str>) {
        let first = self.tx(|db| {
            if let Some(id) = refused {
                back_to_waiting(db, id)?;
            }
            for a in store::unsettled_attempts(db)?.iter().filter(|a| a.state == AttemptState::Queued) {
                back_to_waiting(db, &a.id)?;
            }
            for b in store::open_batches(db)?.iter().filter(|b| b.state == BatchRowState::Sending && !b.creating) {
                store::drop_batch(db, &b.id)?;
            }
            let first = super::plan::trouble(db)?.is_none();
            store::set_config(db, super::KEY_TROUBLE, &error.say())?;
            Ok(first)
        });
        let notice = matches!(first, Ok(true)).then(|| super::Notice::KeyTrouble { title: "Nana Studio has stopped".into(), text: error.say() });
        self.after_change(notice);
    }

    /// Notes from each answer whether Google can be reached and the key works.
    pub(super) fn heard(&self, error: Option<&CallError>) {
        let offline = matches!(error, Some(CallError::NotSent));
        if error != Some(&CallError::Unclear) {
            self.inner.offline.store(offline, std::sync::atomic::Ordering::SeqCst);
        }
        if error.is_none() {
            let _ = self.tx(|db| store::set_config(db, super::KEY_WORKED, &now_text()));
        }
    }

    fn export(&self, card_id: &str) {
        let job = self.read(|db| {
            let card = store::card(db, card_id)?;
            let run = store::run(db, &card.run_id)?;
            let number = store::cards(db, &run.id)?.iter().position(|c| c.id == card.id).unwrap_or(0) + 1;
            let path = card.current.as_deref().map(|id| store::attempt(db, id)).transpose()?.and_then(|a| a.path);
            Ok((card, run, number, path, self.settings_in(db)?.image_folder))
        });
        let Ok((card, run, number, path, image_folder)) = job else { return };
        let Some(Step::Export { folder, name_pattern }) = run.steps.get(card.step) else { return };
        let folder = folder.clone().map(PathBuf::from).unwrap_or_else(|| Path::new(&image_folder).join(rules::file_name(&run.name)));
        let name = rules::export_name(name_pattern, number, &card.name, &run.name, &super::today());
        let done = match path {
            Some(path) => files::copy_new(Path::new(&path), &folder, &name).map_err(|_| format!("The picture could not be exported to {}.", folder.display())),
            None => Err("There is no picture to export.".into()),
        };
        let written = self.tx(|db| {
            let mut card = store::card(db, card_id)?;
            if card.state != CardState::Working || card.active.is_some() {
                return Ok(());
            }
            let said = match &done {
                Ok(path) => {
                    card.step += 1;
                    card.state = CardState::Waiting;
                    format!("Exported to {}", path.display())
                }
                Err(why) => {
                    card.state = CardState::Failed;
                    card.error = Some(why.clone());
                    why.clone()
                }
            };
            store::save_card(db, &card)?;
            store::event(db, &card.run_id, Some(card_id), &Actor::You, &said, None)
        });
        if let Err(e) = written {
            log::error!("An export could not be written down: {}", e.message);
        }
    }

    /// Once at launch, before anything is sent: works out what happened to everything that was open.
    pub(super) fn recover(&self) -> Result<()> {
        let open = self.read(store::unsettled_attempts)?;
        let thumbs = self.thumbs();
        let folder = self.settings()?.image_folder;
        let find = |a: &AttemptRow| files::find_saved(&a.folder, &thumbs, &a.id).or_else(|| files::find_saved(&folder, &thumbs, &a.id));
        let found: Vec<(String, Option<Saved>)> = open.iter().filter(|a| a.kind != "prompts").map(|a| (a.id.clone(), find(a))).collect();
        self.tx(|db| {
            for (id, saved) in found {
                if let Some(saved) = saved {
                    finish_ready(db, &id, &saved)?;
                }
            }
            for a in store::unsettled_attempts(db)? {
                match a.state {
                    AttemptState::Sending if a.batch_id.is_none() => finish_without(db, &a.id, AttemptState::Unclear, "Nana Studio closed before Google answered.")?,
                    AttemptState::Saving => finish_without(db, &a.id, AttemptState::Unclear, "Nana Studio closed before the picture was saved.")?,
                    _ => {}
                }
            }
            for mut b in store::open_batches(db)? {
                match b.state {
                    BatchRowState::Sending if b.creating => b.state = BatchRowState::Unclear,
                    BatchRowState::Sending => {
                        b.next_check = None;
                        store::save_batch(db, &b)?;
                        continue;
                    }
                    BatchRowState::Unclear if b.next_check.is_none() && !b.needs_key => continue,
                    _ => {}
                }
                b.next_check = Some(now_ms());
                store::save_batch(db, &b)?;
            }
            Ok(())
        })?;
        let _ = std::fs::remove_dir_all(self.scratch());
        Ok(())
    }

    pub(super) fn thumbs(&self) -> PathBuf {
        self.inner.data_dir.join("thumbs")
    }

    pub(super) fn scratch(&self) -> PathBuf {
        self.inner.data_dir.join("sending")
    }
}

/// Lined up yesterday, or for an agent before agents were turned off, and not sent yet.
pub(super) fn is_outdated(a: &AttemptRow, settings: &Settings) -> bool {
    a.state == AttemptState::Queued && (a.day != super::today() || a.for_agent && !settings.agents_enabled)
}

/// The card this attempt belongs to, when it still waits for it.
fn waiting_card(db: &Connection, a: &AttemptRow) -> Option<CardRow> {
    store::card(db, &a.card_id).ok().filter(|c| c.active.as_ref() == Some(&a.id) && matches!(c.state, CardState::Working | CardState::Unclear))
}

/// A finished job goes on when one of its cards does.
fn reopen(db: &Connection, run_id: &str) -> Result<()> {
    let Ok(mut run) = store::run(db, run_id) else { return Ok(()) };
    if run.finished_at.take().is_some() {
        store::save_run(db, &run)?;
    }
    Ok(())
}

fn go_on(card: &mut CardRow) {
    card.active = None;
    card.error = None;
    card.step += 1;
    card.put_aside_from = None;
    card.state = if card.stopping { CardState::Cancelled } else { CardState::Waiting };
    card.stopping = false;
}

pub(super) fn finish_ready(db: &Connection, id: &str, saved: &Saved) -> Result<()> {
    let mut a = store::attempt(db, id)?;
    a.state = AttemptState::Ready;
    a.error = None;
    a.path = Some(saved.path.clone());
    a.thumb = saved.thumb.clone();
    a.width = Some(saved.width);
    a.height = Some(saved.height);
    store::save_attempt(db, &a)?;
    let said = if a.kind == "upscale" { a.ask.clone() } else { format!("Try {} made", a.number) };
    store::event(db, &a.run_id, Some(&a.card_id), &a.asked_by, &said, Some(a.cost))?;
    if let Some(mut card) = waiting_card(db, &a) {
        card.current = Some(a.id.clone());
        go_on(&mut card);
        store::save_card(db, &card)?;
        reopen(db, &a.run_id)?;
    } else if let Ok(mut card) = store::card(db, &a.card_id) {
        if card.current.is_none() {
            card.current = Some(a.id.clone());
            store::save_card(db, &card)?;
        }
    }
    Ok(())
}

/// Ends an attempt that has no picture: failed, cancelled, or nobody knows.
pub(super) fn finish_without(db: &Connection, id: &str, state: AttemptState, why: &str) -> Result<()> {
    let mut a = store::attempt(db, id)?;
    if a.state == state && a.error.as_deref() == Some(why) {
        return Ok(());
    }
    a.state = state;
    a.error = Some(why.into());
    store::save_attempt(db, &a)?;
    store::event(db, &a.run_id, Some(&a.card_id), &a.asked_by, why, None)?;
    if let Some(mut card) = waiting_card(db, &a) {
        let ended = if state == AttemptState::Unclear { CardState::Unclear } else { CardState::Failed };
        // An unclear attempt can still turn up, so the card keeps waiting for it.
        if state != AttemptState::Unclear {
            card.active = None;
        }
        card.error = Some(why.into());
        if card.stopping {
            card.put_aside_from = (state != AttemptState::Cancelled).then_some(ended);
            card.state = CardState::Cancelled;
            card.stopping = false;
        } else {
            card.state = ended;
        }
        store::save_card(db, &card)?;
        reopen(db, &a.run_id)?;
    }
    Ok(())
}

/// Forgets an attempt Google never took. Its card lines up again when it can.
pub(super) fn back_to_waiting(db: &Connection, id: &str) -> Result<()> {
    let a = store::attempt(db, id)?;
    if let Some(mut card) = waiting_card(db, &a) {
        card.active = None;
        card.state = if card.stopping { CardState::Cancelled } else { CardState::Waiting };
        card.stopping = false;
        store::save_card(db, &card)?;
    }
    store::drop_attempt(db, id)
}

fn finish_prompts(db: &Connection, id: &str, prompts: &[String], cost: Option<i64>) -> Result<()> {
    let mut a = store::attempt(db, id)?;
    a.state = AttemptState::Ready;
    a.cost = cost.unwrap_or(a.cost);
    store::save_attempt(db, &a)?;
    store::event(db, &a.run_id, Some(&a.card_id), &a.asked_by, "Prompt written", Some(a.cost))?;
    let Some(mut card) = waiting_card(db, &a) else { return Ok(()) };
    go_on(&mut card);
    for (n, prompt) in prompts.iter().enumerate() {
        let mut one = card.clone();
        one.prompt = prompt.clone();
        one.ask = Ask::prompt(prompt);
        if n > 0 {
            one.id = new_id();
            one.name = format!("{} {}", card.name, n + 1);
            one.position += n as i64;
            store::event(db, &a.run_id, Some(&one.id), &a.asked_by, "Prompt written", None)?;
        }
        store::save_card(db, &one)?;
    }
    Ok(())
}
