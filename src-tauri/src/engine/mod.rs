//! The engine: it owns the work, the money, the files and the calls to Google. The screens and the agent tools both
//! call the methods on [`Engine`]. Nothing in here knows about Tauri.
//!
//! Threads: every plain method is quick and safe to call from anywhere. The `async` ones talk to Google.

mod act;
mod batches;
pub mod catalog;
mod changes;
pub mod files;
mod google;
pub mod keys;
mod plan;
pub mod rules;
mod store;
#[cfg(test)]
mod tests;
pub mod types;
mod view;
mod work;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use sha2::{Digest, Sha256};
use tokio::sync::Notify as Poke;
use tokio::task::JoinSet;

use act::{Call, Made, Reply};
use keys::KeyStore;

use serde::{Deserialize, Serialize};
pub use types::*;

/// `code` is for programs, `message` is a plain sentence fit to show a person.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize)]
#[error("{message}")]
pub struct EngineError {
    pub code: &'static str,
    pub message: String,
}

pub type Result<T> = std::result::Result<T, EngineError>;

/// What the engine tells the outside. `Changed` means: read the snapshot again.
#[derive(Debug, Clone, PartialEq)]
pub enum Notice {
    Changed,
    NeedsYou { job_id: String, title: String, text: String },
    AgentAsks { request_id: String, title: String, text: String },
    Finished { job_id: String, title: String, text: String },
    LimitReached { title: String, text: String },
    /// Google turned the key away or it has no credit left. Nothing is sent until a key works.
    KeyTrouble { title: String, text: String },
}

pub type Notifier = Arc<dyn Fn(Notice) + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestState {
    Waiting,
    Allowed,
    Declined,
    Expired,
}

/// A request and what came of it. When it was allowed, the result is in `job`, `cards` or `workflow`, as it is now.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RequestAnswer {
    pub request: Request,
    pub state: RequestState,
    pub job: Option<Job>,
    pub cards: Vec<Card>,
    pub workflow: Option<Workflow>,
    /// Why it could not be done after it was allowed.
    pub error: Option<String>,
}

pub struct EngineOptions {
    /// The database, thumbnails and references live here.
    pub data_dir: PathBuf,
    /// Used until the person picks another one.
    pub default_image_folder: PathBuf,
    /// None is the real Google.
    pub google_url: Option<String>,
    pub keys: Box<dyn KeyStore>,
    pub timing: Timing,
}

/// How long things wait, in milliseconds. Shorter in tests.
#[derive(Debug, Clone)]
pub struct Timing {
    pub hold_ms: i64,
    /// Waits before the first checks of a batch. The last one repeats.
    pub checks_ms: Vec<i64>,
    /// Before looking up a batch whose answer got lost.
    pub look_ms: i64,
    /// Doubled after every "busy" from Google.
    pub busy_ms: i64,
    pub offline_ms: i64,
    /// Before trying the disk again.
    pub save_ms: i64,
}

impl Default for Timing {
    fn default() -> Self {
        let minutes = |n: i64| n * 60_000;
        Timing { hold_ms: 8_000, checks_ms: [1, 2, 4, 8, 15].map(minutes).to_vec(), look_ms: 5_000, busy_ms: 5_000, offline_ms: 15_000, save_ms: 30_000 }
    }
}

impl Timing {
    fn quick() -> Self {
        Timing { hold_ms: 200, checks_ms: vec![100], look_ms: 50, busy_ms: 20, offline_ms: 50, save_ms: 100 }
    }

    fn check_after(&self, checks: u32) -> i64 {
        self.checks_ms.get(checks as usize).or(self.checks_ms.last()).copied().unwrap_or(60_000)
    }
}

struct Inner {
    /// Held while this engine lives, so a second copy of the app cannot send or tidy up the same work.
    _lock: std::fs::File,
    db: Mutex<Connection>,
    data_dir: PathBuf,
    default_image_folder: String,
    google: google::Google,
    keys: Box<dyn KeyStore>,
    /// Read once, so the Keychain is not asked for every picture. Never written anywhere.
    known_key: Mutex<Option<Option<String>>>,
    notifier: Notifier,
    timing: Timing,
    poke: Poke,
    offline: AtomicBool,
    stopped: AtomicBool,
    tasks: Mutex<JoinSet<()>>,
    busy: Mutex<HashSet<String>>,
    unsaved: Mutex<HashMap<String, (i64, Vec<u8>)>>,
    /// Results that could not be written to the database, by attempt, and when to try again.
    unwritten: Mutex<HashMap<String, (i64, work::Write)>>,
}

#[derive(Clone)]
pub struct Engine {
    inner: Arc<Inner>,
    /// See `as_sent`.
    sent: Option<String>,
}

const KEY_WORKED: &str = "key_last_worked";
/// What Google said when it turned the key away, until a key works again.
const KEY_TROUBLE: &str = "key_trouble";
const OLD_KEY: &str = "gemini_api_key";

fn err(code: &'static str, message: impl Into<String>) -> EngineError {
    EngineError { code, message: message.into() }
}

impl From<rusqlite::Error> for EngineError {
    fn from(e: rusqlite::Error) -> Self {
        log::error!("Database: {e}");
        err("database", "Nana Studio could not read or write its data. Check that there is free space on this Mac.")
    }
}

/// Tells keys apart without keeping them.
fn key_print(key: &str) -> String {
    Sha256::digest(format!("nana studio batch key\n{key}")).iter().take(8).map(|b| format!("{b:02x}")).collect()
}

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn now_text() -> String {
    view::iso(now_ms())
}

/// The day limits count by, on this Mac's clock.
fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

impl Engine {
    /// Opens the data and works out what happened to anything that was open. Sends nothing: `run` does.
    pub fn open(options: EngineOptions, notifier: Notifier) -> Result<Engine> {
        let lock = std::fs::create_dir_all(&options.data_dir).and_then(|()| std::fs::File::create(options.data_dir.join("open.lock")));
        let lock = lock.map_err(|_| err("disk", "Nana Studio cannot open its data folder. Check that there is free space on this Mac."))?;
        lock.try_lock().map_err(|_| err("already_open", "Nana Studio is already open."))?;
        let db = crate::db::open(&options.data_dir)?;
        let engine = Engine {
            inner: Arc::new(Inner {
                _lock: lock,
                db: Mutex::new(db),
                data_dir: options.data_dir,
                default_image_folder: options.default_image_folder.to_string_lossy().into_owned(),
                google: google::Google::new(options.google_url.as_deref().unwrap_or(google::REAL_URL)),
                keys: options.keys,
                known_key: Mutex::new(None),
                notifier,
                timing: options.timing,
                poke: Poke::new(),
                offline: AtomicBool::new(false),
                stopped: AtomicBool::new(false),
                tasks: Mutex::new(JoinSet::new()),
                busy: Mutex::default(),
                unsaved: Mutex::default(),
                unwritten: Mutex::default(),
            }),
            sent: None,
        };
        // A locked Keychain must not keep the app from opening. The old copy stays and is moved next time.
        if let Err(e) = engine.move_old_key() {
            log::warn!("The key was not moved: {}", e.message);
        }
        engine.recover()?;
        Ok(engine)
    }

    /// For tests, here and in the agent part: temporary folders, a key in memory, nothing real is touched and no request
    /// leaves the Mac unless `google_url` answers. Agents are switched on.
    #[doc(hidden)]
    pub fn for_tests(dir: &Path, google_url: &str) -> Engine {
        let options = EngineOptions {
            data_dir: dir.join("data"),
            default_image_folder: dir.join("Pictures"),
            google_url: Some(google_url.into()),
            keys: Box::new(keys::InMemory::with("test-key")),
            timing: Timing::quick(),
        };
        let engine = Engine::open(options, Arc::new(|_| {})).expect("a temporary folder can be used");
        let mut settings = engine.settings().expect("new settings can be read");
        settings.agents_enabled = true;
        engine.save_settings(settings).expect("settings can be saved");
        engine
    }

    /// The old app kept the key in the database. It moves once, and the old copy goes only after the new one reads back.
    fn move_old_key(&self) -> Result<()> {
        let keys = &self.inner.keys;
        let Some(old) = self.read(|db| store::config(db, OLD_KEY))? else { return Ok(()) };
        let old = old.trim().to_string();
        if !keys.lasts() {
            return Ok(());
        }
        if !old.is_empty() {
            if keys.get()?.is_none() {
                keys.set(&old)?;
            }
            if keys.get()?.is_none_or(|k| k.is_empty()) {
                return Err(err("keychain", "The Keychain did not keep the key."));
            }
        }
        self.tx(|db| Ok(db.execute("DELETE FROM config WHERE key = ?1", [OLD_KEY])?))?;
        self.read(|db| Ok(db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?))
    }

    fn read<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        f(&self.inner.db.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// All of it or nothing. An error undoes everything `f` did.
    fn tx<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let mut db = self.inner.db.lock().unwrap_or_else(PoisonError::into_inner);
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let out = f(&tx)?;
        tx.commit()?;
        Ok(out)
    }

    fn tell(&self, notice: Notice) {
        (self.inner.notifier)(notice);
    }

    /// Lines up what the change made possible, then tells the screens and the worker.
    fn after_change(&self, notice: Option<Notice>) {
        if let Err(e) = self.plan() {
            log::error!("Planning failed: {}", e.message);
        }
        if let Some(notice) = notice {
            self.tell(notice);
        }
        self.tell(Notice::Changed);
        self.inner.poke.notify_one();
    }

    fn key(&self) -> Result<Option<String>> {
        let mut known = self.inner.known_key.lock().unwrap();
        if known.is_none() {
            *known = Some(self.inner.keys.get()?.filter(|k| !k.is_empty()));
        }
        Ok(known.clone().flatten())
    }

    fn settings_in(&self, db: &Connection) -> Result<Settings> {
        if let Some(settings) = store::settings(db)? {
            return Ok(settings);
        }
        let image_folder = store::config(db, "results_dir")?.filter(|f| Path::new(f).is_absolute()).unwrap_or_else(|| self.inner.default_image_folder.clone());
        Ok(Settings {
            appearance: "auto".into(),
            image_folder,
            shortcuts: true,
            defaults: ImageOptions { model: catalog::DEFAULT_MODEL.into(), size: "1K".into(), shape: "16:9".into(), when: When::Now },
            default_guardrails: vec![],
            agents_enabled: false,
            permissions: Permissions { look: Permission::Allow, make: Permission::Allow, start: Permission::Allow, approve: Permission::Ask, edit_workflow: Permission::Ask },
            limits: Limits { agent_start: 1.0, agents_day: 5.0, everyone_day: 20.0 },
            notify: Notify { needs_you: true, agent_asks: true, finished: true, limit: true },
            paused: false,
        })
    }

    fn job_in(&self, db: &Connection, id: &str) -> Result<Job> {
        self.job_view(db, &store::run(db, id)?, &open_requests(db)?)
    }

    fn job_view(&self, db: &Connection, run: &store::RunRow, requests: &[store::RequestRow]) -> Result<Job> {
        let now = view::Now { paused: self.settings_in(db)?.paused, offline: self.inner.offline.load(Ordering::SeqCst) };
        view::job(db, run, &now, requests)
    }

    fn cards_in(&self, db: &Connection, ids: &[String]) -> Result<Vec<Card>> {
        let mut jobs: HashMap<String, Job> = HashMap::new();
        let mut cards = Vec::with_capacity(ids.len());
        for id in ids {
            let run = store::card(db, id)?.run_id;
            if !jobs.contains_key(&run) {
                jobs.insert(run.clone(), self.job_in(db, &run)?);
            }
            cards.extend(jobs[&run].cards.iter().find(|c| c.id == *id).cloned());
        }
        Ok(cards)
    }

    fn cards(&self, ids: &[String]) -> Result<Vec<Card>> {
        self.read(|db| self.cards_in(db, ids))
    }

    fn card_now(&self, id: &str) -> Result<Card> {
        self.cards(&[id.to_string()])?.pop().ok_or_else(|| err("not_found", "That picture is not here anymore."))
    }

    fn outcome<T>(&self, reply: Reply, show: impl FnOnce(Made) -> Result<T>) -> Result<Outcome<T>> {
        Ok(match reply {
            Reply::Done { made } => Outcome::Done { value: show(made)? },
            Reply::Waiting { request_id } => Outcome::WaitingForPerson { request: self.read(|db| Ok(view::request(&store::request(db, &request_id)?)))? },
        })
    }

    fn job_outcome(&self, reply: Reply) -> Result<Outcome<Job>> {
        self.outcome(reply, |made| match made {
            Made::Job { id } => self.read(|db| self.job_in(db, &id)),
            _ => Err(mixed_up()),
        })
    }

    fn cards_outcome(&self, reply: Reply) -> Result<Outcome<Vec<Card>>> {
        self.outcome(reply, |made| match made {
            Made::Cards { ids } => self.cards(&ids),
            _ => Err(mixed_up()),
        })
    }

    /// Runs the background work until `stop`. Spawn it once on a Tokio runtime.
    pub async fn run(&self) {
        self.work().await;
    }

    /// Drops everything in progress, the same way quitting the app does.
    pub fn stop(&self) {
        self.inner.stopped.store(true, Ordering::SeqCst);
        self.inner.tasks.lock().unwrap().abort_all();
        self.inner.poke.notify_one();
    }

    /// `agents` is left empty: the agent part fills it.
    pub fn snapshot(&self) -> Result<Snapshot> {
        let key = self.key_status()?;
        self.read(|db| {
            let requests = open_requests(db)?;
            let jobs = store::shown_runs(db)?.iter().map(|run| self.job_view(db, run, &requests)).collect::<Result<_>>()?;
            let batches = store::shown_batches(db)?.iter().map(|b| view::batch(db, b)).collect::<Result<_>>()?;
            let (everyone, agents) = store::spent_on(db, &today())?;
            Ok(Snapshot {
                jobs,
                workflows: store::workflows(db)?,
                requests: requests.iter().map(view::request).collect(),
                batches,
                agents: vec![],
                settings: self.settings_in(db)?,
                spend: Spend { today: catalog::dollars(everyone), agents_today: catalog::dollars(agents) },
                key,
                models: catalog::models(),
                offline: self.inner.offline.load(Ordering::SeqCst),
            })
        })
    }

    pub fn get_card(&self, card_id: &str) -> Result<Card> {
        let mut card = self.card_now(card_id)?;
        card.history = self.read(|db| store::events(db, &card.job_id, card_id))?;
        Ok(card)
    }

    /// The card once it is known whether it can be sent now or has to wait for a person.
    pub fn lined_up(&self, card_id: &str) -> Result<Card> {
        if self.plan()? {
            self.after_change(None);
        }
        self.card_now(card_id)
    }

    /// For one call with a call id: `sent` is what the agent itself sent. A repeat is known by that, and not by the
    /// request it was turned into, which changes when the person changes a default.
    pub fn as_sent(&self, sent: &str) -> Engine {
        Engine { inner: self.inner.clone(), sent: Some(sent.into()) }
    }

    /// Dollars agents can still spend today without asking. What their running jobs may still cost is taken off.
    pub fn agents_left_today(&self) -> Result<f64> {
        self.read(|db| {
            let limits = self.settings_in(db)?.limits;
            let (everyone, agents) = store::spent_on(db, &today())?;
            let left = catalog::micros(limits.agents_day) - agents - store::promised_to_agents(db)?;
            Ok(catalog::dollars(left.min(catalog::micros(limits.everyone_day) - everyone).max(0)))
        })
    }

    pub fn make_picture(&self, actor: &Actor, call_id: Option<&str>, mut request: MakeRequest) -> Result<Outcome<Card>> {
        request.references = once(&request.references);
        let reply = self.act(actor, call_id, Call::MakePicture { request })?;
        self.outcome(reply, |made| match made {
            Made::Cards { ids } if ids.len() == 1 => self.card_now(&ids[0]),
            _ => Err(mixed_up()),
        })
    }

    pub fn select_version(&self, actor: &Actor, card_id: &str, version_id: &str) -> Result<Card> {
        self.tx(|db| {
            self.agent_may(db, actor, |p| p.make)?;
            let mut card = act::from_agent(store::card(db, card_id)?);
            let mut run = store::run(db, &card.run_id)?;
            let version = store::attempt(db, version_id)?;
            if version.card_id != card.id || version.state != store::AttemptState::Ready || version.path.is_none() {
                return Err(err("not_found", "That try has no picture."));
            }
            if card.state == CardState::Working || (card.state == CardState::Waiting && card.blocked.is_none()) {
                return Err(err("still_making", "This picture is still on its way. Wait for it, or cancel it."));
            }
            act::refuse_unclear(actor, &card)?;
            card.current = Some(version.id.clone());
            if version.kind == "image" {
                // Another picture has not been approved yet.
                let g = rules::generate_step(&run.steps);
                if let Some(approve) = run.steps.iter().skip(g).position(|s| s.kind() == rules::APPROVE) {
                    card.step = g + approve;
                    card.state = CardState::NeedsYou;
                } else {
                    card.step = run.steps.len();
                    card.state = CardState::Done;
                }
                card.active = None;
                card.error = None;
                card.blocked = None;
                card.hold_until = None;
                card.undo = None;
                card.put_aside_from = None;
                run.cancelled = false;
                run.finished_at = None;
                store::save_run(db, &run)?;
            }
            store::save_card(db, &card)?;
            store::event(db, &run.id, Some(card_id), actor, &format!("Picked try {}", version.number), None)
        })?;
        self.after_change(None);
        self.card_now(card_id)
    }

    /// For the few things an agent can do that never wait for an answer.
    fn agent_may(&self, db: &Connection, actor: &Actor, permission: impl Fn(&Permissions) -> Permission) -> Result<()> {
        if matches!(actor, Actor::Agent { .. }) {
            let settings = self.settings_in(db)?;
            if !settings.agents_enabled {
                return Err(err("agents_off", "Agents are turned off in Nana Studio's Settings."));
            }
            if permission(&settings.permissions) != Permission::Allow {
                return Err(err("not_allowed", "The person does not let agents do this. It can be changed in Nana Studio's Settings."));
            }
        }
        Ok(())
    }

    pub fn estimate(&self, request: &StartRequest) -> Result<Estimate> {
        self.read(|db| act::estimate(db, request))
    }

    pub fn start_job(&self, actor: &Actor, call_id: Option<&str>, request: StartRequest) -> Result<Outcome<Job>> {
        let reply = self.act(actor, call_id, Call::StartJob { request })?;
        self.job_outcome(reply)
    }

    pub fn begin_job(&self, actor: &Actor, job_id: &str) -> Result<Outcome<Job>> {
        let reply = self.act(actor, None, Call::BeginJob { job_id: job_id.into() })?;
        self.job_outcome(reply)
    }

    pub fn cancel_job(&self, actor: &Actor, job_id: &str) -> Result<Outcome<Job>> {
        let reply = self.act(actor, None, Call::CancelJob { job_id: job_id.into() })?;
        self.job_outcome(reply)
    }

    /// For the person only. The pictures stay in the image folder and what was spent stays counted.
    pub fn delete_job(&self, job_id: &str) -> Result<()> {
        use store::AttemptState::{AtGoogle, Cancelled, Queued, Saving, Sending};
        self.tx(|db| {
            store::run(db, job_id)?;
            let attempts = store::attempts_of_run(db, job_id)?;
            if attempts.iter().any(|a| matches!(a.state, Sending | AtGoogle | Saving) || a.state == Queued && a.batch_id.is_some()) {
                return Err(err("at_google", "Google is still working on this job. Cancel it first, or wait until it is back."));
            }
            for mut a in attempts.into_iter().filter(|a| a.state == Queued) {
                a.state = Cancelled;
                store::save_attempt(db, &a)?;
            }
            db.execute("UPDATE runs SET deleted = 1 WHERE id = ?1", [job_id])?;
            db.execute("UPDATE requests SET state = 'expired' WHERE run_id = ?1 AND state = 'waiting'", [job_id])?;
            Ok(())
        })?;
        self.after_change(None);
        Ok(())
    }

    /// Agents must give a reason.
    pub fn decide(&self, actor: &Actor, call_id: Option<&str>, card_ids: &[String], decision: Decision, reason: Option<&str>) -> Result<Outcome<Vec<Card>>> {
        let reply = self.act(actor, call_id, Call::Decide { card_ids: once(card_ids), decision, reason: reason.map(String::from) })?;
        self.cards_outcome(reply)
    }

    pub fn undo(&self, card_ids: &[String]) -> Result<Vec<Card>> {
        self.tx(|db| self.undo_cards(db, card_ids))?;
        self.after_change(None);
        self.cards(card_ids)
    }

    pub fn retry_cards(&self, actor: &Actor, call_id: Option<&str>, card_ids: &[String], prompt: Option<&str>) -> Result<Outcome<Vec<Card>>> {
        let reply = self.act(actor, call_id, Call::RetryCards { card_ids: once(card_ids), prompt: prompt.map(String::from) })?;
        self.cards_outcome(reply)
    }

    pub fn add_note(&self, actor: &Actor, card_id: &str, text: &str, to_agent: bool) -> Result<Card> {
        let text = text.trim();
        if text.is_empty() {
            return Err(err("no_text", "Write the note first."));
        }
        let from_person = *actor == Actor::You;
        self.tx(|db| {
            self.agent_may(db, actor, |p| p.look)?;
            let mut card = store::card(db, card_id)?;
            if from_person && to_agent && card.state != CardState::NeedsAgent {
                if card.state == CardState::Working || (card.state == CardState::Waiting && card.blocked.is_none()) {
                    return Err(err("still_making", "This picture is still on its way. Send it to an agent when it is back."));
                }
                let mut run = store::run(db, &card.run_id)?;
                let asked = store::attempts_of_card(db, card_id)?;
                let agent = [&run.started_by].into_iter().chain(asked.iter().rev().map(|a| &a.asked_by)).find_map(|a| if let Actor::Agent { name, .. } = a { Some(name.clone()) } else { None });
                card.agent_from = Some(card.state);
                card.state = CardState::NeedsAgent;
                card.with_agent = Some(agent.unwrap_or_else(|| view::ANY_AGENT.into()));
                card.with_agent_since = Some(now_text());
                card.hold_until = None;
                card.undo = None;
                store::save_card(db, &card)?;
                run.finished_at = None;
                store::save_run(db, &run)?;
            } else if matches!(actor, Actor::Agent { name, .. } if act::sent_to(&card, name)) {
                // The agent answered, so it is the person's turn again.
                store::save_card(db, &act::from_agent(card.clone()))?;
            }
            store::insert_note(db, card_id, actor, text)?;
            store::event(db, &card.run_id, Some(card_id), actor, if from_person && to_agent { "Sent back to the agent with a note" } else { "Left a note" }, None)
        })?;
        self.after_change(None);
        self.card_now(card_id)
    }

    pub fn take_back(&self, card_id: &str) -> Result<Card> {
        self.tx(|db| {
            let card = store::card(db, card_id)?;
            if card.state != CardState::NeedsAgent {
                return Err(err("not_with_agent", "This picture is not with an agent anymore."));
            }
            store::event(db, &card.run_id, Some(card_id), &Actor::You, "Took it back from the agent", None)?;
            store::save_card(db, &act::from_agent(card))
        })?;
        self.after_change(None);
        self.card_now(card_id)
    }

    /// Cards a person sent to this agent, or to whichever agent looks first.
    pub fn list_feedback(&self, agent_name: &str) -> Result<Vec<Card>> {
        self.read(|db| {
            let ids: Vec<String> = store::cards_with_agents(db)?.into_iter().filter(|c| act::sent_to(c, agent_name)).map(|c| c.id).collect();
            self.cards_in(db, &ids)
        })
    }

    pub fn save_workflow(&self, actor: &Actor, workflow: Workflow) -> Result<Outcome<Workflow>> {
        self.save_workflow_once(actor, None, workflow)
    }

    /// The same with a call id, so a repeat does not add a second workflow.
    pub fn save_workflow_once(&self, actor: &Actor, call_id: Option<&str>, mut workflow: Workflow) -> Result<Outcome<Workflow>> {
        for step in &mut workflow.steps {
            if let Step::Generate { references, .. } = step {
                *references = once(references);
            }
        }
        let reply = self.act(actor, call_id, Call::SaveWorkflow { workflow })?;
        self.outcome(reply, |made| match made {
            Made::Workflow { id } => self.read(|db| store::workflow(db, &id)),
            _ => Err(mixed_up()),
        })
    }

    pub fn duplicate_workflow(&self, id: &str) -> Result<Workflow> {
        let copy = self.tx(|db| {
            let all = store::workflows(db)?;
            let from = store::workflow(db, id)?;
            let mut name = format!("{} copy", from.name);
            let mut n = 2;
            while all.iter().any(|w| w.name == name) {
                name = format!("{} copy {n}", from.name);
                n += 1;
            }
            let copy = Workflow { id: new_id(), name, built_in: false, made_by: Actor::You, updated_at: now_text(), ..from };
            store::save_workflow(db, &copy)?;
            Ok(copy)
        })?;
        self.after_change(None);
        Ok(copy)
    }

    /// Jobs keep their own copy of the steps, so running ones go on.
    pub fn delete_workflow(&self, id: &str) -> Result<()> {
        self.tx(|db| {
            if store::workflow(db, id)?.built_in {
                return Err(err("built_in", "This workflow came with the app and cannot be deleted."));
            }
            db.execute("DELETE FROM workflows WHERE id = ?1", [id])?;
            Ok(())
        })?;
        self.after_change(None);
        Ok(())
    }

    /// Allowing runs exactly what was asked, at once.
    pub fn answer_request(&self, request_id: &str, allow: bool) -> Result<()> {
        self.answer(request_id, allow)
    }

    pub fn get_request(&self, id: &str) -> Result<RequestAnswer> {
        self.read(|db| {
            let r = store::request(db, id)?;
            let state = if r.state == RequestState::Waiting && r.expires <= now_ms() { RequestState::Expired } else { r.state };
            let mut answer = RequestAnswer { request: view::request(&r), state, job: None, cards: vec![], workflow: None, error: r.error.clone() };
            // What it made may have been deleted since.
            match r.result.as_deref().and_then(|m| serde_json::from_str(m).ok()) {
                Some(Made::Job { id }) => answer.job = self.job_in(db, &id).ok(),
                Some(Made::Cards { ids }) => answer.cards = self.cards_in(db, &ids).unwrap_or_default(),
                Some(Made::Workflow { id }) => answer.workflow = store::workflow(db, &id).ok(),
                Some(Made::Batch { id }) => answer.job = store::batch(db, &id).and_then(|b| self.job_in(db, &b.run_id)).ok(),
                None => {}
            }
            Ok(answer)
        })
    }

    pub fn add_references(&self, paths: &[String]) -> Result<Vec<Reference>> {
        paths
            .iter()
            .map(|path| {
                let path = Path::new(path);
                let name = rules::one_line(&path.file_stem().unwrap_or_default().to_string_lossy());
                self.keep_reference(path, &name)
            })
            .collect()
    }

    fn keep_reference(&self, path: &Path, name: &str) -> Result<Reference> {
        let reference = files::add_reference(&self.inner.data_dir, path, name)?;
        self.tx(|db| store::save_reference(db, &reference))?;
        Ok(reference)
    }

    pub fn reference_from_version(&self, version_id: &str) -> Result<Reference> {
        let path = self.version_path(version_id)?;
        let name = self.read(|db| Ok(store::card(db, &store::attempt(db, version_id)?.card_id)?.name))?;
        self.keep_reference(&path, &name)
    }

    /// Where a version's picture is.
    pub fn version_path(&self, version_id: &str) -> Result<PathBuf> {
        let path = self.read(|db| Ok(store::attempt(db, version_id)?.path))?.ok_or_else(|| err("not_found", "That try has no picture."))?;
        let path = PathBuf::from(path);
        if !path.exists() {
            return Err(err("file_gone", "The picture file is not there anymore. It may have been moved or deleted."));
        }
        Ok(path)
    }

    pub fn version_thumb(&self, version_id: &str) -> Option<PathBuf> {
        self.read(|db| Ok(store::attempt(db, version_id)?.thumb)).ok().flatten().map(PathBuf::from)
    }

    /// Sends what is ready without waiting for the other cards.
    pub fn send_batch_now(&self, actor: &Actor, call_id: Option<&str>, job_id: &str) -> Result<Outcome<Job>> {
        let reply = self.act(actor, call_id, Call::SendBatch { job_id: job_id.into() })?;
        self.job_outcome(reply)
    }

    pub async fn check_batch(&self, id: &str) -> Result<Batch> {
        self.read(|db| store::batch(db, id))?;
        if let Some(_busy) = self.begin(id) {
            let looked = self.look_at_batch(id).await;
            self.after_change(None);
            looked.map_err(|e| err("google", e.say()))?;
        }
        self.read(|db| view::batch(db, &store::batch(db, id)?))
    }

    pub async fn cancel_batch(&self, actor: &Actor, id: &str) -> Result<Outcome<Batch>> {
        let reply = self.act(actor, None, Call::CancelBatch { batch_id: id.into() })?;
        self.outcome(reply, |made| match made {
            Made::Batch { id } => self.read(|db| view::batch(db, &store::batch(db, &id)?)),
            _ => Err(mixed_up()),
        })
    }

    pub fn settings(&self) -> Result<Settings> {
        self.read(|db| self.settings_in(db))
    }

    /// `paused` in here is ignored: only `set_paused` changes it.
    pub fn save_settings(&self, mut settings: Settings) -> Result<Settings> {
        if !["auto", "light", "dark"].contains(&settings.appearance.as_str()) {
            return Err(err("bad_settings", "Pick light, dark, or match the Mac."));
        }
        catalog::check_options(&settings.defaults)?;
        let limits = &settings.limits;
        if [limits.agent_start, limits.agents_day, limits.everyone_day].iter().any(|l| !l.is_finite() || !(0.0..=100_000.0).contains(l)) {
            return Err(err("bad_settings", "A limit can be from $0 to $100,000."));
        }
        let moved = self.settings()?.image_folder != settings.image_folder;
        if !Path::new(&settings.image_folder).is_absolute() || moved && !files::can_write(&settings.image_folder) {
            return Err(err("bad_folder", "Nana Studio cannot save pictures in that folder. Pick another one."));
        }
        settings.default_guardrails = settings.default_guardrails.iter().map(|g| g.trim().to_string()).filter(|g| !g.is_empty()).collect();
        let saved = self.tx(|db| {
            settings.paused = self.settings_in(db)?.paused;
            store::save_settings(db, &settings)?;
            Ok(settings)
        })?;
        self.after_change(None);
        Ok(saved)
    }

    pub fn set_paused(&self, paused: bool) -> Result<()> {
        self.tx(|db| {
            let mut settings = self.settings_in(db)?;
            settings.paused = paused;
            store::save_settings(db, &settings)
        })?;
        self.after_change(None);
        Ok(())
    }

    pub fn key_status(&self) -> Result<KeyStatus> {
        // A locked Keychain shows as no key instead of an app that cannot open.
        let has_key = self.key().ok().flatten().is_some();
        let last_worked = self.read(|db| store::config(db, KEY_WORKED))?.filter(|t| has_key && !t.is_empty());
        Ok(KeyStatus { has_key, last_worked })
    }

    /// Refused with `batch_running` while pictures are at Google that this key cannot collect, unless `confirm`.
    pub fn save_key(&self, key: &str, confirm: bool) -> Result<KeyStatus> {
        let key = key.trim();
        if key.is_empty() || !key.chars().all(|c| c.is_ascii_graphic()) {
            return Err(err("bad_key", "That does not look like a Google key."));
        }
        self.check_batches(Some(key), confirm)?;
        self.inner.keys.set(key)?;
        if self.inner.keys.get()?.as_deref() != Some(key) {
            return Err(err("keychain", "The Mac's Keychain did not keep the key. Unlock it and try again."));
        }
        self.forget_key()
    }

    fn check_batches(&self, new: Option<&str>, confirm: bool) -> Result<()> {
        let (now, new) = (self.key()?, new.map(key_print));
        let same = now.as_deref().map(key_print) == new;
        // One that was never sent goes out with whatever key is there.
        let left_behind = |b: &store::BatchRow| match &b.key_print {
            Some(sent_with) => Some(sent_with) != new.as_ref(),
            None => now.is_some() && !same,
        };
        let open = self.read(store::open_batches)?;
        let unfinished = |b: &&store::BatchRow| b.needs_key || b.next_check.is_some() || b.state != store::BatchRowState::Unclear;
        let pictures: u32 = open.iter().filter(unfinished).filter(|b| left_behind(b)).map(|b| b.count).sum();
        if pictures > 0 && !confirm {
            let are = if pictures == 1 { "is" } else { "are" };
            return Err(err("batch_running", format!("{} {are} at Google. Only the key that sent them can collect them.", rules::count(pictures as usize, "picture"))));
        }
        Ok(())
    }

    /// Refused with `batch_running` while pictures are at Google, unless `confirm`.
    pub fn delete_key(&self, confirm: bool) -> Result<KeyStatus> {
        self.check_batches(None, confirm)?;
        self.inner.keys.delete()?;
        self.tx(|db| Ok(db.execute("DELETE FROM config WHERE key = ?1", [OLD_KEY])?))?;
        self.forget_key()
    }

    fn forget_key(&self) -> Result<KeyStatus> {
        *self.inner.known_key.lock().unwrap() = None;
        self.tx(|db| {
            store::set_config(db, KEY_WORKED, "")?;
            store::set_config(db, KEY_TROUBLE, "")?;
            // The new key may be the one these were waiting for.
            db.execute("UPDATE batches SET needs_key = 0, next_check_ms = ?1 WHERE needs_key = 1 OR state IN ('at_google', 'saving')", [now_ms()])?;
            Ok(())
        })?;
        self.after_change(None);
        self.key_status()
    }

    /// Asks Google for its list of models, which costs nothing.
    pub async fn test_key(&self) -> Result<KeyStatus> {
        let key = self.key()?.ok_or_else(|| err("no_key", "Add your Google key in Settings first."))?;
        let answer = self.inner.google.test_key(&key).await;
        self.heard(answer.as_ref().err());
        match &answer {
            Ok(()) => self.tx(|db| store::set_config(db, KEY_TROUBLE, ""))?,
            Err(e) if e.is_account() => self.tx(|db| store::set_config(db, KEY_TROUBLE, &e.say()))?,
            Err(_) => {}
        }
        self.after_change(None);
        answer.map_err(|e| err("google", e.say()))?;
        self.key_status()
    }

    /// Pictures that would be lost, maybe after being charged, if the app closed now: live requests without an answer and
    /// pictures that are not on the disk yet. Batches are safe at Google.
    pub fn at_risk(&self) -> usize {
        self.live_out(true)
    }

    /// True while Google works on a live request, which a sleeping Mac would cut off.
    pub fn is_sending(&self) -> bool {
        self.live_out(false) > 0
    }

    fn live_out(&self, and_unsaved: bool) -> usize {
        use store::AttemptState::{Saving, Sending};
        self.read(store::unsettled_attempts).map_or(0, |all| all.iter().filter(|a| a.batch_id.is_none() && (a.state == Sending || and_unsaved && a.state == Saving)).count())
    }

    /// The only folders whose pictures the screens may show: small ones, references, and wherever versions were saved.
    pub fn picture_folders(&self) -> Result<Vec<PathBuf>> {
        let mut folders = vec![self.thumbs(), self.inner.data_dir.join("references"), Path::new(&self.settings()?.image_folder).join(files::ORIGINALS)];
        for folder in self.read(store::attempt_folders)? {
            let folder = Path::new(&folder).join(files::ORIGINALS);
            if !folders.contains(&folder) {
                folders.push(folder);
            }
        }
        Ok(folders)
    }

    /// Records that this agent was here now.
    pub fn touch_agent(&self, id: &str) -> Result<()> {
        self.tx(|db| Ok(db.execute("INSERT OR REPLACE INTO agents (id, last_active) VALUES (?1, ?2)", [id, &now_text()])?))?;
        self.tell(Notice::Changed);
        Ok(())
    }

    /// For the agent list: when it was last here, how many of its jobs are being made now, and how much waits for the
    /// person: its requests, and its other jobs in Needs you.
    pub fn agent_activity(&self, id: &str) -> Result<AgentActivity> {
        self.read(|db| {
            let last_active = db.query_row("SELECT last_active FROM agents WHERE id = ?1", [id], |r| r.get(0)).optional()?;
            let (mut running, mut waiting) = (0, open_requests(db)?.iter().filter(|r| r.agent_id == id).count() as u32);
            for run in store::open_runs(db)?.iter().filter(|r| matches!(&r.started_by, Actor::Agent { id: by, .. } if by == id)) {
                match view::column(run, &store::cards(db, &run.id)?, false) {
                    Column::Making | Column::Enlarging => running += 1,
                    Column::NeedsYou => waiting += 1,
                    _ => {}
                }
            }
            Ok(AgentActivity { last_active, running, waiting })
        })
    }
}

fn open_requests(db: &Connection) -> Result<Vec<store::RequestRow>> {
    let now = now_ms();
    Ok(store::waiting_requests(db)?.into_iter().filter(|r| r.expires > now).collect())
}

/// The same card or reference twice in one call is one.
fn once(ids: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    ids.iter().filter(|id| seen.insert(id.as_str())).cloned().collect()
}

fn mixed_up() -> EngineError {
    err("database", "The answer to this was not what was expected.")
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentActivity {
    pub last_active: Option<String>,
    pub running: u32,
    pub waiting: u32,
}
