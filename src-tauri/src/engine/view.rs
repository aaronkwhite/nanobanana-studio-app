//! Turns rows into what the screens and the agents see, with one plain sentence about each thing.

use std::collections::HashMap;

use chrono::{DateTime, Local, TimeZone};
use rusqlite::Connection;

use super::catalog::{self, dollars};
use super::rules::{self, count, APPROVE, EXPORT, GENERATE, UPSCALE, WRITE_PROMPTS};
use super::store::{self, AttemptRow, AttemptState, BatchRow, BatchRowState, CardRow, RequestRow, RunRow, Sending};
use super::types::*;
use super::{now_ms, Result};

/// The results of a finished batch are gone.
pub const GONE: &str = "This picture was paid for, but Google no longer has it. Trying again pays again.";
/// The whole batch is gone, and nobody saw it finish.
pub const MAYBE_GONE: &str = "Google no longer has this picture. It was probably paid for, and trying again pays again.";
const PAUSED: &str = "Paused. It goes on when you resume.";
pub const ANY_AGENT: &str = "your agent";

/// "9:31", or "Dec 23, 9:31" on another day.
pub fn clock(ms: i64) -> String {
    let Some(at) = Local.timestamp_millis_opt(ms).single() else { return String::new() };
    let format = if at.date_naive() == Local::now().date_naive() { "%-I:%M" } else { "%b %-d, %-I:%M" };
    at.format(format).to_string()
}

fn clock_of(text: &str) -> String {
    DateTime::parse_from_rfc3339(text).map(|t| clock(t.timestamp_millis())).unwrap_or_default()
}

pub fn iso(ms: i64) -> String {
    chrono::Utc.timestamp_millis_opt(ms).single().map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)).unwrap_or_default()
}

pub fn step_kind(run: &RunRow, card: &CardRow) -> &'static str {
    run.steps.get(card.step).or(run.steps.last()).map_or(GENERATE, |s| s.kind())
}

fn is_over(state: CardState) -> bool {
    matches!(state, CardState::Done | CardState::Rejected | CardState::Cancelled)
}

/// Blocked work waits by itself, but only a person can clear the way.
fn shown_state(card: &CardRow) -> CardState {
    if card.blocked.is_some() {
        CardState::NeedsYou
    } else {
        card.state
    }
}

pub fn column(run: &RunRow, cards: &[CardRow], asked: bool) -> Column {
    let g = rules::generate_step(&run.steps);
    let busy = |c: &&CardRow| matches!(c.state, CardState::Waiting | CardState::Working);
    if asked || cards.iter().any(|c| matches!(shown_state(c), CardState::NeedsYou | CardState::Failed | CardState::Unclear)) {
        Column::NeedsYou
    } else if !run.begun && cards.iter().any(|c| !is_over(c.state)) {
        Column::Todo
    } else if cards.iter().filter(busy).any(|c| c.step <= g) {
        Column::Making
    } else if cards.iter().filter(busy).count() > 0 {
        Column::Enlarging
    } else if cards.iter().any(|c| c.state == CardState::NeedsAgent) {
        Column::Todo
    } else {
        Column::Done
    }
}

/// The highest price of this card's next picture.
pub fn generate_cost(card: &CardRow) -> i64 {
    let sent = card.refs.len() + usize::from(card.ask.mode == MakeMode::Change);
    catalog::picture_cost(&card.options, sent).unwrap_or(0)
}

/// What this card can still cost, on top of what it already did.
pub fn cost_left(run: &RunRow, card: &CardRow) -> i64 {
    let state = if card.state == CardState::NeedsAgent { card.agent_from.unwrap_or(CardState::NeedsYou) } else { card.state };
    if is_over(state) {
        return 0;
    }
    // What is being made now is already counted.
    let paid = state == CardState::Working && card.active.is_some();
    let generate = generate_cost(card);
    if step_kind(run, card) == WRITE_PROMPTS && card.step < run.steps.len() {
        let write = if paid { 0 } else { rules::step_cost(&run.steps[card.step]).unwrap_or(0) };
        return write + rules::per_idea(&run.steps) as i64 * rules::cost_from(&run.steps, card.step + 1, generate);
    }
    rules::cost_from(&run.steps, card.step + usize::from(paid), generate)
}

fn batch_say(b: &BatchRow) -> String {
    let sent = clock(b.sent.unwrap_or(b.created));
    let next = |now: i64| match b.next_check {
        Some(at) if at > now => format!("Next check {}.", clock(at)),
        _ => "Checking now.".into(),
    };
    match b.state {
        _ if b.needs_key && b.state.is_open() => "This batch can only be collected with the Google key that sent it. Put that key back in Settings.".into(),
        _ if b.cancel_wanted && b.state.is_open() => format!("Asked Google to stop the batch sent {sent}."),
        BatchRowState::Sending => format!("Sending a batch of {} to Google.", count(b.count as usize, "picture")),
        BatchRowState::Unclear => format!("Looking for the batch from {sent} at Google. {}", if b.next_check.is_some() { next(now_ms()) } else { "It was not found.".into() }),
        BatchRowState::Saving => format!("Saving the batch sent {sent}."),
        _ => format!("Batch sent {sent}. {}", next(now_ms())),
    }
}

struct Around<'a> {
    run: &'a RunRow,
    cards: &'a [CardRow],
    attempts: &'a [AttemptRow],
    batches: &'a [BatchRow],
    paused: bool,
    offline: bool,
}

impl Around<'_> {
    fn active(&self, card: &CardRow) -> Option<&AttemptRow> {
        self.attempts.iter().find(|a| Some(&a.id) == card.active.as_ref())
    }

    fn batch_of(&self, card: &CardRow) -> Option<&BatchRow> {
        let id = self.active(card)?.batch_id.as_ref()?;
        self.batches.iter().find(|b| b.id == *id)
    }

    fn uses_batch(&self, card: &CardRow) -> bool {
        match self.run.steps.get(card.step) {
            Some(Step::Generate { .. }) => card.options.when == When::Batch,
            Some(Step::Upscale { when, .. }) => *when == When::Batch,
            _ => false,
        }
    }

    fn card(&self, c: &CardRow) -> String {
        let kind = step_kind(self.run, c);
        if let Some(blocked) = &c.blocked {
            return blocked.clone();
        }
        let next = match kind {
            _ if c.step >= self.run.steps.len() => "",
            UPSCALE => " Enlarging next.",
            EXPORT => " Exporting next.",
            _ => "",
        };
        match c.state {
            _ if c.stopping => "Stopping. Google may still finish it.".into(),
            _ if c.hold_until.is_some() && c.state != CardState::Rejected => format!("Approved.{next}"),
            CardState::Waiting if !self.run.begun => "Not started".into(),
            CardState::Waiting if self.paused && kind != EXPORT => PAUSED.into(),
            CardState::Waiting if self.uses_batch(c) => "Waiting to go in a batch with the others".into(),
            CardState::Waiting => "Waiting".into(),
            CardState::Working => match self.active(c) {
                _ if kind == EXPORT => "Exporting".into(),
                Some(a) if a.state == AttemptState::Saving => "The picture is here but could not be saved. Check the image folder.".into(),
                Some(a) if a.batch_id.is_some() => self.batch_of(c).map(batch_say).unwrap_or_else(|| "In a batch at Google".into()),
                Some(a) if a.state == AttemptState::Queued && self.offline => "Waiting for a connection to Google".into(),
                Some(a) if a.state == AttemptState::Queued && self.paused => PAUSED.into(),
                Some(a) if a.state == AttemptState::Queued && a.tries > 0 => "Google is busy. Trying again soon.".into(),
                Some(a) if a.state == AttemptState::Queued => "Waiting its turn".into(),
                _ if kind == WRITE_PROMPTS => "Writing the prompt".into(),
                _ if kind == UPSCALE => format!("Enlarging {}", c.name),
                _ => format!("Making {}", c.name),
            },
            CardState::NeedsYou => "Approve or reject".into(),
            CardState::NeedsAgent => format!("With {} since {}", c.with_agent.as_deref().unwrap_or(ANY_AGENT), clock_of(c.with_agent_since.as_deref().unwrap_or(""))),
            CardState::Failed => c.error.clone().unwrap_or_else(|| "It did not work.".into()),
            CardState::Unclear if c.error.as_deref().is_some_and(|e| [GONE, MAYBE_GONE, super::work::UNREADABLE].contains(&e)) => c.error.clone().unwrap_or_default(),
            CardState::Unclear => "May have been charged. Try again only if you want to risk paying twice.".into(),
            CardState::Rejected => "Rejected".into(),
            CardState::Cancelled => "Cancelled".into(),
            CardState::Done => "Done".into(),
        }
    }

    fn job(&self, column: Column, asked: Option<&RequestRow>, cost_max: i64) -> String {
        let with = |state: CardState| self.cards.iter().filter(|c| shown_state(c) == state).collect::<Vec<_>>();
        if let [only] = self.cards {
            if asked.is_none() && column != Column::Todo {
                return self.card(only);
            }
        }
        match column {
            Column::NeedsYou => {
                if let Some(request) = asked {
                    return request.text.clone();
                }
                if let Some(c) = self.cards.iter().find(|c| c.blocked.is_some()) {
                    return self.card(c);
                }
                let unclear = with(CardState::Unclear).len();
                let failed = with(CardState::Failed).len();
                let ready = with(CardState::NeedsYou).len();
                let mut parts = Vec::new();
                if unclear > 0 {
                    parts.push(format!("{} may have been charged", count(unclear, "picture")));
                }
                if failed > 0 {
                    parts.push(format!("{failed} failed"));
                }
                if ready > 0 {
                    parts.push(format!("{ready} to approve"));
                }
                parts.join(", ")
            }
            Column::Todo if !self.run.begun => format!("Not started. Up to {}.", rules::money(cost_max)),
            Column::Todo => with(CardState::NeedsAgent).first().map(|c| self.card(c)).unwrap_or_default(),
            Column::Making | Column::Enlarging => {
                let busy: Vec<&CardRow> = self.cards.iter().filter(|c| matches!(c.state, CardState::Working | CardState::Waiting)).collect();
                let sent = |c: &&&CardRow| self.active(c).is_some_and(|a| a.batch_id.is_none() && a.state == AttemptState::Sending);
                let now: Vec<_> = busy.iter().filter(|c| c.state == CardState::Working).filter(sent).collect();
                match now.as_slice() {
                    [] => {}
                    [one] => return self.card(one),
                    many => {
                        return match step_kind(self.run, many[0]) {
                            WRITE_PROMPTS => format!("Writing prompts for {}", count(many.len(), "idea")),
                            UPSCALE => format!("Enlarging {}", count(many.len(), "picture")),
                            _ => format!("Making {}", count(many.len(), "picture")),
                        }
                    }
                }
                let working = busy.iter().find(|c| c.state == CardState::Working);
                working.or(busy.first()).map(|c| self.card(c)).unwrap_or_default()
            }
            Column::Done => {
                let done = with(CardState::Done).len();
                let mut parts = vec![format!("{done} done")];
                for (state, what) in [(CardState::Rejected, "rejected"), (CardState::Cancelled, "cancelled")] {
                    let n = with(state).len();
                    if n > 0 {
                        parts.push(format!("{n} {what}"));
                    }
                }
                if done == 0 && parts.len() > 1 {
                    parts.remove(0);
                }
                parts.join(", ")
            }
        }
    }
}

fn version(a: &AttemptRow) -> Version {
    let state = match a.state {
        AttemptState::Ready => VersionState::Ready,
        AttemptState::Failed | AttemptState::Cancelled => VersionState::Failed,
        AttemptState::Unclear => VersionState::Unclear,
        _ => VersionState::Making,
    };
    Version {
        id: a.id.clone(),
        number: a.number,
        kind: a.kind.clone(),
        ask: a.ask.clone(),
        state,
        error: a.error.clone(),
        path: a.path.clone(),
        thumb: a.thumb.clone(),
        width: a.width,
        height: a.height,
        options: a.options.clone(),
        cost: if a.state.counts() { dollars(a.cost) } else { 0.0 },
        batch_id: a.batch_id.clone(),
        asked_by: a.asked_by.clone(),
        base: if let Sending::Image { base, .. } = &a.request { base.clone() } else { None },
        created_at: a.created_at.clone(),
    }
}

pub struct Now {
    pub paused: bool,
    pub offline: bool,
}

pub fn job(db: &Connection, run: &RunRow, now: &Now, requests: &[RequestRow]) -> Result<Job> {
    let cards = store::cards(db, &run.id)?;
    let attempts = store::attempts_of_run(db, &run.id)?;
    let batches = store::batches_of_run(db, &run.id)?;
    let mut notes: HashMap<String, Vec<Note>> = HashMap::new();
    for (card, note) in store::notes(db, &run.id)? {
        notes.entry(card).or_default().push(note);
    }
    let around = Around { run, cards: &cards, attempts: &attempts, batches: &batches, paused: now.paused, offline: now.offline };
    let asked = requests.iter().find(|r| r.run_id.as_ref() == Some(&run.id));
    let column = column(run, &cards, asked.is_some());
    let spent: i64 = attempts.iter().filter(|a| a.state.counts()).map(|a| a.cost).sum();
    let cost_max = spent + cards.iter().map(|c| cost_left(run, c)).sum::<i64>();
    let mut views = Vec::with_capacity(cards.len());
    for c in &cards {
        let mut references = Vec::new();
        for id in &c.refs {
            references.extend(store::reference(db, id)?);
        }
        let shown = shown_state(c);
        let deciding = c.state == CardState::NeedsYou && step_kind(run, c) == APPROVE;
        views.push(Card {
            id: c.id.clone(),
            job_id: run.id.clone(),
            name: c.name.clone(),
            idea: c.idea.clone(),
            prompt: c.prompt.clone(),
            guardrails: c.guardrails.clone(),
            options: c.options.clone(),
            references,
            state: shown,
            step: step_kind(run, c).into(),
            say: around.card(c),
            error: c.blocked.clone().or_else(|| c.error.clone()),
            current: c.current.clone(),
            versions: attempts.iter().filter(|a| a.card_id == c.id && !matches!(a.request, Sending::Prompts { .. })).map(version).collect(),
            notes: notes.remove(&c.id).unwrap_or_default(),
            with_agent: (c.state == CardState::NeedsAgent).then(|| WithAgent { name: c.with_agent.clone().unwrap_or_else(|| ANY_AGENT.into()), since: c.with_agent_since.clone().unwrap_or_default() }),
            next_cost: match c.state {
                _ if c.blocked.is_some() => Some(dollars(super::act::retry_price(run, c))),
                CardState::Failed if super::act::is_refused(c) => None,
                CardState::Failed | CardState::Unclear => Some(dollars(super::act::retry_price(run, c))),
                _ => deciding.then(|| dollars(rules::cost_after_approval(&run.steps, c.step))),
            },
            follow_cost: dollars(rules::cost_after_approval(&run.steps, rules::generate_step(&run.steps))),
            history: vec![],
        });
    }
    let per_idea = rules::per_idea(&run.steps) as u32;
    let unwritten = |c: &CardRow| !is_over(c.state) && step_kind(run, c) == WRITE_PROMPTS;
    Ok(Job {
        id: run.id.clone(),
        name: run.name.clone(),
        kind: run.kind,
        workflow_id: run.workflow_id.clone(),
        workflow_name: run.workflow_name.clone(),
        steps: run.steps.clone(),
        started_by: run.started_by.clone(),
        column,
        say: around.job(column, asked, cost_max),
        total: cards.iter().map(|c| if unwritten(c) { per_idea } else { 1 }).sum(),
        made: cards.iter().filter(|c| c.current.is_some()).count() as u32,
        cost_so_far: dollars(spent),
        cost_max: dollars(cost_max),
        created_at: run.created_at.clone(),
        finished_at: run.finished_at.clone(),
        cards: views,
    })
}

pub fn batch(db: &Connection, b: &BatchRow) -> Result<Batch> {
    let attempts = store::attempts_of_batch(db, &b.id)?;
    let cards = store::cards(db, &b.run_id)?;
    Ok(Batch {
        id: b.id.clone(),
        kind: b.kind.clone(),
        state: store::word(b.state),
        stopping: b.cancel_wanted && b.state.is_open(),
        google_state: b.google_state.clone(),
        count: b.count,
        saved: attempts.iter().filter(|a| a.state == AttemptState::Ready).count() as u32,
        names: attempts.iter().filter_map(|a| cards.iter().find(|c| c.id == a.card_id)).map(|c| c.name.clone()).collect(),
        job_ids: vec![b.run_id.clone()],
        sent_at: b.sent.map(iso),
        last_checked: b.last_checked.map(iso),
        next_check: b.next_check.filter(|_| b.state.is_open()).map(iso),
        cost: dollars(b.cost),
    })
}

pub fn request(r: &RequestRow) -> Request {
    Request {
        id: r.id.clone(),
        agent: r.agent_name.clone(),
        action: r.action.clone(),
        title: r.title.clone(),
        text: r.text.clone(),
        max_cost: dollars(r.max_cost),
        card_ids: serde_json::from_str(&r.call).map(|call: super::act::Call| call.cards()).unwrap_or_default(),
        created_at: iso(r.created),
        expires_at: iso(r.expires),
    }
}
