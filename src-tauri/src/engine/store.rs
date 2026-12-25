//! Rows of the engine's tables, read and written. Decisions are made elsewhere.

use rusqlite::{params, Connection, OptionalExtension, Row, ToSql};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::types::*;
use super::{err, new_id, now_text, Result};

/// What the next picture is made from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ask {
    pub mode: MakeMode,
    pub text: String,
    pub base: Option<String>,
}

impl Ask {
    pub fn prompt(text: &str) -> Ask {
        Ask { mode: MakeMode::New, text: text.into(), base: None }
    }
}

/// How a card was before a decision, for undo.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Before {
    pub state: CardState,
    pub step: usize,
    pub cause: Actor,
    pub put_aside_from: Option<CardState>,
}

#[derive(Debug, Clone)]
pub struct RunRow {
    pub id: String,
    pub kind: JobKind,
    pub name: String,
    pub workflow_id: Option<String>,
    pub workflow_name: String,
    pub steps: Vec<Step>,
    pub started_by: Actor,
    pub begun: bool,
    pub cancelled: bool,
    pub send_now: bool,
    pub cost_limit: Option<i64>,
    pub allowed: bool,
    pub told: Option<Column>,
    pub created_at: String,
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CardRow {
    pub id: String,
    pub run_id: String,
    pub position: i64,
    pub name: String,
    pub idea: String,
    pub prompt: String,
    pub guardrails: Vec<String>,
    pub options: ImageOptions,
    pub refs: Vec<String>,
    pub state: CardState,
    pub step: usize,
    pub ask: Ask,
    pub error: Option<String>,
    pub blocked: Option<String>,
    pub current: Option<String>,
    pub active: Option<String>,
    pub stopping: bool,
    pub limit_ok: bool,
    pub hold_until: Option<i64>,
    pub undo: Option<Before>,
    pub put_aside_from: Option<CardState>,
    pub agent_from: Option<CardState>,
    pub with_agent: Option<String>,
    pub with_agent_since: Option<String>,
    pub cause: Actor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttemptState {
    Queued,
    Sending,
    AtGoogle,
    /// The picture arrived but could not be written yet.
    Saving,
    Ready,
    Failed,
    Unclear,
    Cancelled,
}

impl AttemptState {
    pub fn is_open(self) -> bool {
        matches!(self, AttemptState::Queued | AttemptState::Sending | AttemptState::AtGoogle | AttemptState::Saving)
    }
    /// Counts as spent, or may have been.
    pub fn counts(self) -> bool {
        !matches!(self, AttemptState::Failed | AttemptState::Cancelled)
    }
}

/// Everything needed to send an attempt, fixed when it is made.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Sending {
    Prompts { idea: String, instructions: String, per_idea: u8 },
    /// Version files first, then references.
    Image { text: String, base: Option<String>, refs: Vec<String> },
    Upscale { base: String },
}

#[derive(Debug, Clone)]
pub struct AttemptRow {
    pub id: String,
    pub run_id: String,
    pub card_id: String,
    pub kind: String,
    pub number: u32,
    pub ask: String,
    pub request: Sending,
    pub options: ImageOptions,
    pub state: AttemptState,
    pub error: Option<String>,
    pub folder: String,
    pub path: Option<String>,
    pub thumb: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub cost: i64,
    pub batch_id: Option<String>,
    pub asked_by: Actor,
    pub for_agent: bool,
    pub day: String,
    pub tries: u32,
    pub not_before: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatchRowState {
    Sending,
    AtGoogle,
    Saving,
    Done,
    Failed,
    Cancelled,
    Unclear,
}

impl BatchRowState {
    pub fn is_open(self) -> bool {
        matches!(self, BatchRowState::Sending | BatchRowState::AtGoogle | BatchRowState::Saving | BatchRowState::Unclear)
    }
}

#[derive(Debug, Clone)]
pub struct BatchRow {
    pub id: String,
    pub run_id: String,
    pub google_name: Option<String>,
    pub kind: String,
    pub model: String,
    pub state: BatchRowState,
    pub creating: bool,
    pub google_state: Option<String>,
    pub cancel_wanted: bool,
    pub key_print: Option<String>,
    pub needs_key: bool,
    pub count: u32,
    pub cost: i64,
    pub tries: u32,
    pub checks: u32,
    pub sent: Option<i64>,
    pub last_checked: Option<i64>,
    pub next_check: Option<i64>,
    pub created: i64,
}

#[derive(Debug, Clone)]
pub struct RequestRow {
    pub id: String,
    pub agent_id: String,
    pub agent_name: String,
    pub action: String,
    pub title: String,
    pub text: String,
    pub max_cost: i64,
    pub run_id: Option<String>,
    pub call: String,
    /// The version each of its cards showed when it was asked.
    pub seen: Vec<Option<String>>,
    pub state: super::RequestState,
    pub result: Option<String>,
    pub error: Option<String>,
    pub created: i64,
    pub expires: i64,
    pub answered: Option<i64>,
}

// ---- Values in columns

/// A simple enum as its word: `needs_you`.
pub fn word<T: Serialize>(value: T) -> String {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(s)) => s,
        _ => String::new(),
    }
}

pub fn json<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

type Sql<T> = rusqlite::Result<T>;

fn from_word<T: DeserializeOwned>(row: &Row, column: &str) -> Sql<T> {
    let text: String = row.get(column)?;
    read(serde_json::from_value(serde_json::Value::String(text)))
}

fn from_opt_word<T: DeserializeOwned>(row: &Row, column: &str) -> Sql<Option<T>> {
    let text: Option<String> = row.get(column)?;
    text.map(|t| read(serde_json::from_value(serde_json::Value::String(t)))).transpose()
}

fn from_json<T: DeserializeOwned>(row: &Row, column: &str) -> Sql<T> {
    let text: String = row.get(column)?;
    read(serde_json::from_str(&text))
}

fn read<T>(parsed: serde_json::Result<T>) -> Sql<T> {
    parsed.map_err(|e| rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e)))
}

fn all<T>(db: &Connection, sql: &str, args: &[&dyn ToSql], f: fn(&Row) -> Sql<T>) -> Result<Vec<T>> {
    let mut statement = db.prepare_cached(sql)?;
    let rows = statement.query_map(args, |row| f(row))?.collect::<Sql<Vec<T>>>()?;
    Ok(rows)
}

fn one<T>(db: &Connection, sql: &str, args: &[&dyn ToSql], f: fn(&Row) -> Sql<T>) -> Result<Option<T>> {
    Ok(db.prepare_cached(sql)?.query_row(args, |row| f(row)).optional()?)
}

// ---- Jobs

fn run_row(r: &Row) -> Sql<RunRow> {
    Ok(RunRow {
        id: r.get("id")?,
        kind: from_word(r, "kind")?,
        name: r.get("name")?,
        workflow_id: r.get("workflow_id")?,
        workflow_name: r.get("workflow_name")?,
        steps: from_json(r, "steps")?,
        started_by: from_json(r, "started_by")?,
        begun: r.get("begun")?,
        cancelled: r.get("cancelled")?,
        send_now: r.get("send_now")?,
        cost_limit: r.get("cost_limit")?,
        allowed: r.get("allowed")?,
        told: from_opt_word(r, "told")?,
        created_at: r.get("created_at")?,
        finished_at: r.get("finished_at")?,
    })
}

pub fn run(db: &Connection, id: &str) -> Result<RunRow> {
    one(db, "SELECT * FROM runs WHERE id = ?1 AND deleted = 0", &[&id], run_row)?.ok_or_else(|| err("not_found", "That job is not here anymore."))
}

pub fn open_runs(db: &Connection) -> Result<Vec<RunRow>> {
    all(db, "SELECT * FROM runs WHERE begun = 1 AND deleted = 0 AND finished_at IS NULL ORDER BY rowid", &[], run_row)
}

/// What the screens show: board jobs that are unfinished, the latest 50 finished ones, and the latest 40 made in Create.
pub fn shown_runs(db: &Connection) -> Result<Vec<RunRow>> {
    let mut runs = all(db, "SELECT * FROM runs WHERE kind = 'board' AND deleted = 0 AND finished_at IS NULL ORDER BY rowid DESC", &[], run_row)?;
    runs.extend(all(db, "SELECT * FROM runs WHERE kind = 'board' AND deleted = 0 AND finished_at IS NOT NULL ORDER BY finished_at DESC, rowid DESC LIMIT 50", &[], run_row)?);
    runs.extend(all(db, "SELECT * FROM runs WHERE kind = 'create' AND deleted = 0 ORDER BY rowid DESC LIMIT 40", &[], run_row)?);
    Ok(runs)
}

pub fn insert_run(db: &Connection, r: &RunRow) -> Result<()> {
    db.execute(
        "INSERT INTO runs (id, kind, name, workflow_id, workflow_name, steps, started_by, begun, cost_limit, allowed, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![r.id, word(r.kind), r.name, r.workflow_id, r.workflow_name, json(&r.steps), json(&r.started_by), r.begun, r.cost_limit, r.allowed, r.created_at],
    )?;
    Ok(())
}

pub fn save_run(db: &Connection, r: &RunRow) -> Result<()> {
    db.execute(
        "UPDATE runs SET begun = ?2, cancelled = ?3, send_now = ?4, cost_limit = ?5, allowed = ?6, told = ?7, finished_at = ?8 WHERE id = ?1",
        params![r.id, r.begun, r.cancelled, r.send_now, r.cost_limit, r.allowed, r.told.map(word), r.finished_at],
    )?;
    Ok(())
}

// ---- Cards

fn card_row(r: &Row) -> Sql<CardRow> {
    let undo: Option<String> = r.get("undo")?;
    Ok(CardRow {
        id: r.get("id")?,
        run_id: r.get("run_id")?,
        position: r.get("position")?,
        name: r.get("name")?,
        idea: r.get("idea")?,
        prompt: r.get("prompt")?,
        guardrails: from_json(r, "guardrails")?,
        options: from_json(r, "options")?,
        refs: from_json(r, "refs")?,
        state: from_word(r, "state")?,
        step: r.get::<_, i64>("step")? as usize,
        ask: from_json(r, "ask")?,
        error: r.get("error")?,
        blocked: r.get("blocked")?,
        current: r.get("current")?,
        active: r.get("active")?,
        stopping: r.get("stopping")?,
        limit_ok: r.get("limit_ok")?,
        hold_until: r.get("hold_until_ms")?,
        undo: undo.map(|u| read(serde_json::from_str(&u))).transpose()?,
        put_aside_from: from_opt_word(r, "put_aside_from")?,
        agent_from: from_opt_word(r, "agent_from")?,
        with_agent: r.get("with_agent")?,
        with_agent_since: r.get("with_agent_since")?,
        cause: from_json(r, "cause")?,
    })
}

pub fn card(db: &Connection, id: &str) -> Result<CardRow> {
    one(db, "SELECT * FROM cards WHERE id = ?1 AND run_id IN (SELECT id FROM runs WHERE deleted = 0)", &[&id], card_row)?.ok_or_else(|| err("not_found", "That picture is not here anymore."))
}

pub fn cards(db: &Connection, run_id: &str) -> Result<Vec<CardRow>> {
    all(db, "SELECT * FROM cards WHERE run_id = ?1 ORDER BY position", &[&run_id], card_row)
}

pub fn cards_with_agents(db: &Connection) -> Result<Vec<CardRow>> {
    all(db, "SELECT * FROM cards WHERE state = 'needs_agent' AND run_id IN (SELECT id FROM runs WHERE deleted = 0) ORDER BY with_agent_since", &[], card_row)
}

pub fn save_card(db: &Connection, c: &CardRow) -> Result<()> {
    db.prepare_cached(
        "INSERT OR REPLACE INTO cards (id, run_id, position, name, idea, prompt, guardrails, options, refs, state, step, ask, error, blocked, current, active,
             stopping, limit_ok, hold_until_ms, undo, put_aside_from, agent_from, with_agent, with_agent_since, cause)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25)",
    )?
    .execute(params![
        c.id,
        c.run_id,
        c.position,
        c.name,
        c.idea,
        c.prompt,
        json(&c.guardrails),
        json(&c.options),
        json(&c.refs),
        word(c.state),
        c.step as i64,
        json(&c.ask),
        c.error,
        c.blocked,
        c.current,
        c.active,
        c.stopping,
        c.limit_ok,
        c.hold_until,
        c.undo.as_ref().map(json),
        c.put_aside_from.map(word),
        c.agent_from.map(word),
        c.with_agent,
        c.with_agent_since,
        json(&c.cause),
    ])?;
    Ok(())
}

// ---- Attempts

fn attempt_row(r: &Row) -> Sql<AttemptRow> {
    Ok(AttemptRow {
        id: r.get("id")?,
        run_id: r.get("run_id")?,
        card_id: r.get("card_id")?,
        kind: r.get("kind")?,
        number: r.get("number")?,
        ask: r.get("ask")?,
        request: from_json(r, "request")?,
        options: from_json(r, "options")?,
        state: from_word(r, "state")?,
        error: r.get("error")?,
        folder: r.get("folder")?,
        path: r.get("path")?,
        thumb: r.get("thumb")?,
        width: r.get("width")?,
        height: r.get("height")?,
        cost: r.get("cost")?,
        batch_id: r.get("batch_id")?,
        asked_by: from_json(r, "asked_by")?,
        for_agent: r.get("for_agent")?,
        day: r.get("day")?,
        tries: r.get("tries")?,
        not_before: r.get("not_before_ms")?,
        created_at: r.get("created_at")?,
    })
}

pub fn attempt(db: &Connection, id: &str) -> Result<AttemptRow> {
    one(db, "SELECT * FROM attempts WHERE id = ?1", &[&id], attempt_row)?.ok_or_else(|| err("not_found", "That try is not here anymore."))
}

pub fn attempts_of_run(db: &Connection, run_id: &str) -> Result<Vec<AttemptRow>> {
    all(db, "SELECT * FROM attempts WHERE run_id = ?1 ORDER BY rowid", &[&run_id], attempt_row)
}

pub fn attempts_of_card(db: &Connection, card_id: &str) -> Result<Vec<AttemptRow>> {
    all(db, "SELECT * FROM attempts WHERE card_id = ?1 ORDER BY rowid", &[&card_id], attempt_row)
}

pub fn attempts_of_batch(db: &Connection, batch_id: &str) -> Result<Vec<AttemptRow>> {
    all(db, "SELECT * FROM attempts WHERE batch_id = ?1 ORDER BY rowid", &[&batch_id], attempt_row)
}

pub fn attempt_folders(db: &Connection) -> Result<Vec<String>> {
    all(db, "SELECT DISTINCT folder FROM attempts", &[], |r| r.get(0))
}

/// Every attempt without an ending, and the ones whose ending is not known.
pub fn unsettled_attempts(db: &Connection) -> Result<Vec<AttemptRow>> {
    all(db, "SELECT * FROM attempts WHERE state IN ('queued', 'sending', 'at_google', 'saving', 'unclear') ORDER BY rowid", &[], attempt_row)
}

pub fn insert_attempt(db: &Connection, a: &AttemptRow) -> Result<()> {
    db.prepare_cached(
        "INSERT INTO attempts (id, run_id, card_id, kind, number, ask, request, options, state, folder, cost, batch_id, asked_by, for_agent, day, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
    )?
    .execute(params![a.id, a.run_id, a.card_id, a.kind, a.number, a.ask, json(&a.request), json(&a.options), word(a.state), a.folder, a.cost, a.batch_id, json(&a.asked_by), a.for_agent, a.day, a.created_at])?;
    Ok(())
}

/// For an attempt that never reached Google, or that Google turned away before doing anything.
pub fn drop_attempt(db: &Connection, id: &str) -> Result<()> {
    db.execute("DELETE FROM attempts WHERE id = ?1", [id])?;
    Ok(())
}

pub fn save_attempt(db: &Connection, a: &AttemptRow) -> Result<()> {
    db.prepare_cached("UPDATE attempts SET state = ?2, error = ?3, path = ?4, thumb = ?5, width = ?6, height = ?7, cost = ?8, tries = ?9, not_before_ms = ?10 WHERE id = ?1")?
        .execute(params![a.id, word(a.state), a.error, a.path, a.thumb, a.width, a.height, a.cost, a.tries, a.not_before])?;
    Ok(())
}

const COUNTED: &str = "state NOT IN ('failed', 'cancelled')";

/// (everyone, agents) for one day. Work still open and work that ended unclear are in it.
pub fn spent_on(db: &Connection, day: &str) -> Result<(i64, i64)> {
    Ok(db.query_row(&format!("SELECT COALESCE(SUM(cost), 0), COALESCE(SUM(CASE WHEN for_agent THEN cost END), 0) FROM attempts WHERE day = ?1 AND {COUNTED}"), [day], |r| Ok((r.get(0)?, r.get(1)?)))?)
}

pub fn spent_by_run(db: &Connection, run_id: &str) -> Result<i64> {
    Ok(db.query_row(&format!("SELECT COALESCE(SUM(cost), 0) FROM attempts WHERE run_id = ?1 AND {COUNTED}"), [run_id], |r| r.get(0))?)
}

/// What running jobs started by agents may still spend, up to the cost each one was started with.
pub fn promised_to_agents(db: &Connection) -> Result<i64> {
    let mut sum = 0;
    for r in open_runs(db)? {
        if let Some(limit) = r.cost_limit {
            sum += (limit - spent_by_run(db, &r.id)?).max(0);
        }
    }
    Ok(sum)
}

// ---- Batches

fn batch_row(r: &Row) -> Sql<BatchRow> {
    Ok(BatchRow {
        id: r.get("id")?,
        run_id: r.get("run_id")?,
        google_name: r.get("google_name")?,
        kind: r.get("kind")?,
        model: r.get("model")?,
        state: from_word(r, "state")?,
        creating: r.get("creating")?,
        google_state: r.get("google_state")?,
        cancel_wanted: r.get("cancel_wanted")?,
        key_print: r.get("key_print")?,
        needs_key: r.get("needs_key")?,
        count: r.get("count")?,
        cost: r.get("cost")?,
        tries: r.get("tries")?,
        checks: r.get("checks")?,
        sent: r.get("sent_ms")?,
        last_checked: r.get("last_checked_ms")?,
        next_check: r.get("next_check_ms")?,
        created: r.get("created_ms")?,
    })
}

pub fn batch(db: &Connection, id: &str) -> Result<BatchRow> {
    one(db, "SELECT * FROM batches WHERE id = ?1", &[&id], batch_row)?.ok_or_else(|| err("not_found", "That batch is not here anymore."))
}

pub fn open_batches(db: &Connection) -> Result<Vec<BatchRow>> {
    all(db, "SELECT * FROM batches WHERE state IN ('sending', 'at_google', 'saving', 'unclear') ORDER BY created_ms", &[], batch_row)
}

pub fn batches_of_run(db: &Connection, run_id: &str) -> Result<Vec<BatchRow>> {
    all(db, "SELECT * FROM batches WHERE run_id = ?1 ORDER BY created_ms", &[&run_id], batch_row)
}

/// Open ones first, then the latest 20 that ended.
pub fn shown_batches(db: &Connection) -> Result<Vec<BatchRow>> {
    let mut list = open_batches(db)?;
    list.reverse();
    list.extend(all(db, "SELECT * FROM batches WHERE state IN ('done', 'failed', 'cancelled') ORDER BY created_ms DESC LIMIT 20", &[], batch_row)?);
    Ok(list)
}

pub fn drop_batch(db: &Connection, id: &str) -> Result<()> {
    db.execute("DELETE FROM batches WHERE id = ?1", [id])?;
    Ok(())
}

pub fn save_batch(db: &Connection, b: &BatchRow) -> Result<()> {
    db.execute(
        "INSERT OR REPLACE INTO batches (id, run_id, google_name, kind, model, state, creating, google_state, cancel_wanted, count, cost, tries, checks, sent_ms, last_checked_ms, next_check_ms, created_ms, key_print, needs_key)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)",
        params![b.id, b.run_id, b.google_name, b.kind, b.model, word(b.state), b.creating, b.google_state, b.cancel_wanted, b.count, b.cost, b.tries, b.checks, b.sent, b.last_checked, b.next_check, b.created, b.key_print, b.needs_key],
    )?;
    Ok(())
}

// ---- History, notes, references

pub fn event(db: &Connection, run_id: &str, card_id: Option<&str>, by: &Actor, text: &str, cost: Option<i64>) -> Result<()> {
    db.prepare_cached("INSERT INTO events (run_id, card_id, at, by, text, cost) VALUES (?1, ?2, ?3, ?4, ?5, ?6)")?.execute(params![run_id, card_id, now_text(), json(by), text, cost])?;
    Ok(())
}

/// What happened to a card, with what happened to its whole job.
pub fn events(db: &Connection, run_id: &str, card_id: &str) -> Result<Vec<Event>> {
    all(db, "SELECT * FROM events WHERE run_id = ?1 AND (card_id = ?2 OR card_id IS NULL) ORDER BY id", &[&run_id, &card_id], |r| {
        Ok(Event { at: r.get("at")?, by: from_json(r, "by")?, text: r.get("text")?, cost: r.get::<_, Option<i64>>("cost")?.map(super::catalog::dollars) })
    })
}

pub fn notes(db: &Connection, run_id: &str) -> Result<Vec<(String, Note)>> {
    all(db, "SELECT * FROM notes WHERE card_id IN (SELECT id FROM cards WHERE run_id = ?1) ORDER BY rowid", &[&run_id], |r| {
        Ok((r.get("card_id")?, Note { id: r.get("id")?, by: from_json(r, "by")?, text: r.get("text")?, created_at: r.get("created_at")? }))
    })
}

pub fn insert_note(db: &Connection, card_id: &str, by: &Actor, text: &str) -> Result<()> {
    db.execute("INSERT INTO notes (id, card_id, by, text, created_at) VALUES (?1, ?2, ?3, ?4, ?5)", params![new_id(), card_id, json(by), text, now_text()])?;
    Ok(())
}

pub fn reference(db: &Connection, id: &str) -> Result<Option<Reference>> {
    one(db, "SELECT * FROM refs WHERE id = ?1", &[&id], |r| Ok(Reference { id: r.get("id")?, name: r.get("name")?, path: r.get("path")?, thumb: r.get("thumb")? }))
}

pub fn save_reference(db: &Connection, r: &Reference) -> Result<()> {
    db.execute("INSERT OR REPLACE INTO refs (id, name, path, thumb) VALUES (?1, ?2, ?3, ?4)", params![r.id, r.name, r.path, r.thumb])?;
    Ok(())
}

// ---- Workflows

fn workflow_row(r: &Row) -> Sql<Workflow> {
    Ok(Workflow { id: r.get("id")?, name: r.get("name")?, description: r.get("description")?, steps: from_json(r, "steps")?, built_in: false, made_by: from_json(r, "made_by")?, updated_at: r.get("updated_at")? })
}

pub fn workflows(db: &Connection) -> Result<Vec<Workflow>> {
    let mut list = super::rules::built_in();
    list.extend(all(db, "SELECT * FROM workflows ORDER BY rowid", &[], workflow_row)?);
    Ok(list)
}

pub fn workflow(db: &Connection, id: &str) -> Result<Workflow> {
    workflows(db)?.into_iter().find(|w| w.id == id).ok_or_else(|| err("not_found", "That workflow is not here anymore."))
}

pub fn save_workflow(db: &Connection, w: &Workflow) -> Result<()> {
    db.execute(
        "INSERT INTO workflows (id, name, description, steps, made_by, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(id) DO UPDATE SET name = ?2, description = ?3, steps = ?4, updated_at = ?6",
        params![w.id, w.name, w.description, json(&w.steps), json(&w.made_by), w.updated_at],
    )?;
    Ok(())
}

// ---- Requests and remembered calls

fn request_row(r: &Row) -> Sql<RequestRow> {
    Ok(RequestRow {
        id: r.get("id")?,
        agent_id: r.get("agent_id")?,
        agent_name: r.get("agent_name")?,
        action: r.get("action")?,
        title: r.get("title")?,
        text: r.get("text")?,
        max_cost: r.get("max_cost")?,
        run_id: r.get("run_id")?,
        call: r.get("call")?,
        seen: from_json(r, "seen")?,
        state: from_word(r, "state")?,
        result: r.get("result")?,
        error: r.get("error")?,
        created: r.get("created_ms")?,
        expires: r.get("expires_ms")?,
        answered: r.get("answered_ms")?,
    })
}

pub fn request(db: &Connection, id: &str) -> Result<RequestRow> {
    one(db, "SELECT * FROM requests WHERE id = ?1", &[&id], request_row)?.ok_or_else(|| err("not_found", "That request is not here anymore."))
}

pub fn waiting_requests(db: &Connection) -> Result<Vec<RequestRow>> {
    all(db, "SELECT * FROM requests WHERE state = 'waiting' ORDER BY created_ms", &[], request_row)
}

/// The latest request for exactly the same thing.
pub fn same_request(db: &Connection, fingerprint: &str) -> Result<Option<RequestRow>> {
    one(db, "SELECT * FROM requests WHERE fingerprint = ?1 ORDER BY created_ms DESC, rowid DESC LIMIT 1", &[&fingerprint], request_row)
}

pub fn insert_request(db: &Connection, r: &RequestRow, fingerprint: &str) -> Result<()> {
    db.execute(
        "INSERT INTO requests (id, agent_id, agent_name, action, title, text, max_cost, run_id, call, fingerprint, state, created_ms, expires_ms, seen)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        params![r.id, r.agent_id, r.agent_name, r.action, r.title, r.text, r.max_cost, r.run_id, r.call, fingerprint, word(r.state), r.created, r.expires, json(&r.seen)],
    )?;
    Ok(())
}

pub fn save_request(db: &Connection, r: &RequestRow) -> Result<()> {
    db.execute("UPDATE requests SET state = ?2, result = ?3, error = ?4, answered_ms = ?5, run_id = ?6 WHERE id = ?1", params![r.id, word(r.state), r.result, r.error, r.answered, r.run_id])?;
    Ok(())
}

/// What this call id was used for. Kept for good: a repeat may come after a long sleep, and the rows are small.
pub fn remembered(db: &Connection, actor: &str, call_id: &str) -> Result<Option<(String, String)>> {
    one(db, "SELECT fingerprint, result FROM calls WHERE actor = ?1 AND call_id = ?2", &[&actor, &call_id], |r| Ok((r.get(0)?, r.get(1)?)))
}

pub fn remember(db: &Connection, actor: &str, call_id: &str, fingerprint: &str, result: &str) -> Result<()> {
    db.execute("INSERT OR REPLACE INTO calls (actor, call_id, fingerprint, result, created_ms) VALUES (?1, ?2, ?3, ?4, ?5)", params![actor, call_id, fingerprint, result, super::now_ms()])?;
    Ok(())
}

// ---- Settings and small values

pub fn config(db: &Connection, key: &str) -> Result<Option<String>> {
    one(db, "SELECT value FROM config WHERE key = ?1", &[&key], |r| r.get(0))
}

pub fn set_config(db: &Connection, key: &str, value: &str) -> Result<()> {
    db.execute("INSERT INTO config (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = ?2", params![key, value])?;
    Ok(())
}

const SETTINGS: &str = "studio_settings";

pub fn settings(db: &Connection) -> Result<Option<Settings>> {
    config(db, SETTINGS)?.map(|s| serde_json::from_str(&s).map_err(|_| err("database", "The settings could not be read."))).transpose()
}

pub fn save_settings(db: &Connection, s: &Settings) -> Result<()> {
    set_config(db, SETTINGS, &json(s))
}
