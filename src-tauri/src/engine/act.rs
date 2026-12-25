//! Everything someone can ask for, who may ask for it, and what it changes. Nothing here talks to Google: it only
//! writes down what should happen, and `work` does it.

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::google::BLOCKED;
use super::rules::{self, count, money, APPROVE, GENERATE};
use super::store::{self, Ask, AttemptState, Before, CardRow, RequestRow, RunRow};
use super::types::*;
use super::view;
use super::{catalog, changes, err, new_id, now_ms, now_text, today, Engine, Notice, RequestState, Result};

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
const REQUEST_LASTS_MS: i64 = 7 * DAY_MS;
const MOST_WAITING: usize = 10;

/// One thing asked for. Kept as it was asked when a person has to say yes first.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "call", rename_all = "snake_case")]
pub enum Call {
    MakePicture { request: MakeRequest },
    StartJob { request: StartRequest },
    BeginJob { job_id: String },
    CancelJob { job_id: String },
    Decide { card_ids: Vec<String>, decision: Decision, reason: Option<String> },
    RetryCards { card_ids: Vec<String>, prompt: Option<String> },
    SaveWorkflow { workflow: Workflow },
    SendBatch { job_id: String },
    CancelBatch { batch_id: String },
}

impl Call {
    fn action(&self) -> &'static str {
        match self {
            Call::MakePicture { .. } => "make_picture",
            Call::StartJob { .. } => "start_job",
            Call::BeginJob { .. } => "begin_job",
            Call::CancelJob { .. } => "cancel_job",
            Call::Decide { .. } => "decide",
            Call::RetryCards { .. } => "retry_cards",
            Call::SaveWorkflow { .. } => "save_workflow",
            Call::SendBatch { .. } => "send_batch",
            Call::CancelBatch { .. } => "cancel_batch",
        }
    }

    /// The pictures this is about.
    pub fn cards(&self) -> Vec<String> {
        match self {
            Call::Decide { card_ids, .. } | Call::RetryCards { card_ids, .. } => card_ids.clone(),
            Call::MakePicture { request } => request.card_id.clone().into_iter().collect(),
            _ => vec![],
        }
    }

    /// An agent repeats a call when it did not hear the answer. Without an id that would pay twice.
    fn needs_call_id(&self) -> bool {
        matches!(self, Call::MakePicture { .. } | Call::StartJob { .. } | Call::Decide { .. } | Call::RetryCards { .. } | Call::SendBatch { .. })
    }

    /// The same for two calls that ask for the same thing in other words.
    fn fingerprint(&self, who: &str) -> String {
        let mut same = self.clone();
        match &mut same {
            Call::Decide { reason, .. } => *reason = None,
            Call::SaveWorkflow { workflow } => workflow.updated_at.clear(),
            _ => {}
        }
        digest(who, &store::json(&same))
    }
}

fn quoted_list(texts: &[String], between: &str) -> String {
    texts.iter().map(|t| rules::quoted(&rules::clean_line(t))).collect::<Vec<_>>().join(between)
}

fn digest(who: &str, text: &str) -> String {
    Sha256::digest(format!("{who}\n{text}")).iter().map(|b| format!("{b:02x}")).collect()
}

/// What came of it, by id, so it can be shown as it is now.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "made", rename_all = "snake_case")]
pub enum Made {
    Job { id: String },
    Cards { ids: Vec<String> },
    Workflow { id: String },
    Batch { id: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "reply", rename_all = "snake_case")]
pub enum Reply {
    Done { made: Made },
    Waiting { request_id: String },
}

/// The version each picture in this call shows now, or when its workflow was last changed. A yes is only for these.
fn seen_by(db: &Connection, call: &Call) -> Result<Vec<Option<String>>> {
    let ids = match call {
        Call::StartJob { request: StartRequest { workflow_id: id, .. } } | Call::SaveWorkflow { workflow: Workflow { id, .. } } if !id.is_empty() => {
            return Ok(vec![Some(store::workflow(db, id).map_or("gone".into(), |w| w.updated_at))]);
        }
        _ => call.cards(),
    };
    // A deleted card counts as changed.
    Ok(ids.iter().map(|id| store::card(db, id).map_or(Some("gone".into()), |c| c.current)).collect())
}

struct AskFor {
    title: String,
    text: String,
    /// What the agent wrote, on a line of its own after the text.
    wrote: Option<String>,
    max_cost: i64,
    run_id: Option<String>,
}

fn who(actor: &Actor) -> &str {
    match actor {
        Actor::You => "you",
        Actor::Agent { id, .. } => id,
    }
}

fn is_agent(actor: &Actor) -> bool {
    matches!(actor, Actor::Agent { .. })
}

fn same_agent(a: &Actor, b: &Actor) -> bool {
    matches!((a, b), (Actor::Agent { id: x, .. }, Actor::Agent { id: y, .. }) if x == y)
}

fn declined() -> super::EngineError {
    err("declined", "The person said no to this. It can be asked again 24 hours after that.")
}

impl Engine {
    /// The one way in for anything that makes, spends or changes work.
    pub(super) fn act(&self, actor: &Actor, call_id: Option<&str>, call: Call) -> Result<Reply> {
        let fingerprint = call.fingerprint(who(actor));
        // Waiting and declined requests are still found by what would happen, so other words do not ask twice.
        let as_sent = self.sent.as_deref().map_or_else(|| fingerprint.clone(), |sent| digest(who(actor), sent));
        let call_id = call_id.map(str::trim).filter(|id| !id.is_empty());
        if is_agent(actor) && call.needs_call_id() && call_id.is_none() {
            return Err(err("call_id_needed", "Give this call an id of your own, and use the same id if you repeat it."));
        }
        let (reply, notice) = self.tx(|db| {
            if is_agent(actor) && !self.settings_in(db)?.agents_enabled {
                return Err(err("agents_off", "Agents are turned off in Nana Studio's Settings."));
            }
            if let Some(id) = call_id {
                if let Some((before, result)) = store::remembered(db, who(actor), id)? {
                    if before != as_sent {
                        return Err(err("call_id_used", "This call id was already used for a different request. If this is a repeat, check get_status first. Use a new id only for new work."));
                    }
                    return Ok((replay(db, &result)?, None));
                }
            }
            let (reply, notice) = match self.gate(db, actor, &call)? {
                None => (Reply::Done { made: self.perform(db, actor, &call, false)? }, None),
                Some(ask) => {
                    // Say now what could not be done anyway, instead of after a person said yes.
                    db.execute_batch("SAVEPOINT attempt")?;
                    let possible = self.perform(db, actor, &call, true);
                    db.execute_batch("ROLLBACK TO attempt; RELEASE attempt")?;
                    possible?;
                    let (request, new) = file_request(db, actor, &call, &fingerprint, ask)?;
                    let notice = new.then(|| Notice::AgentAsks { request_id: request.id.clone(), title: format!("{} asks: {}", request.agent_name, request.title), text: request.text.lines().next().unwrap_or("").into() });
                    (Reply::Waiting { request_id: request.id }, notice)
                }
            };
            if let Some(id) = call_id {
                store::remember(db, who(actor), id, &as_sent, &store::json(&reply))?;
            }
            Ok((reply, notice))
        })?;
        self.after_change(notice);
        Ok(reply)
    }

    pub(super) fn answer(&self, request_id: &str, allow: bool) -> Result<()> {
        let failed = self.tx(|db| {
            let mut request = store::request(db, request_id)?;
            if request.state != RequestState::Waiting || request.expires <= now_ms() {
                return Err(err("answered", "This request was already answered or has expired."));
            }
            request.answered = Some(now_ms());
            request.state = if allow { RequestState::Allowed } else { RequestState::Declined };
            let mut failed = None;
            let call: Call = serde_json::from_str(&request.call).map_err(|_| err("database", "This request could not be read."))?;
            let actor = Actor::Agent { id: request.agent_id.clone(), name: request.agent_name.clone() };
            let outdated = if allow { self.outdated(db, &actor, &call, &request) } else { None };
            if let Some(e) = outdated {
                request.error = Some(e.message.clone());
                failed = Some(e);
            } else if allow {
                db.execute_batch("SAVEPOINT attempt")?;
                match self.perform(db, &actor, &call, true) {
                    Ok(made) => {
                        if let Made::Job { id } = &made {
                            store::event(db, id, None, &Actor::You, &format!("Allowed {} to do this", request.agent_name), None)?;
                        }
                        request.result = Some(store::json(&made));
                    }
                    Err(e) => {
                        db.execute_batch("ROLLBACK TO attempt")?;
                        request.error = Some(e.message.clone());
                        failed = Some(e);
                    }
                }
                db.execute_batch("RELEASE attempt")?;
            }
            store::save_request(db, &request)?;
            Ok(failed)
        })?;
        self.after_change(None);
        failed.map_or(Ok(()), Err)
    }

    /// Why a yes does not count anymore: what the person saw is not what would happen now.
    fn outdated(&self, db: &Connection, actor: &Actor, call: &Call, request: &RequestRow) -> Option<super::EngineError> {
        if seen_by(db, call).map_or(true, |seen| seen != request.seen) {
            return Some(match call {
                Call::StartJob { .. } => err("workflow_changed", "The workflow has changed since this was asked, so nothing was started."),
                Call::SaveWorkflow { .. } => err("workflow_changed", "The workflow has changed since this was asked, so nothing was saved."),
                _ => err("picture_changed", "The picture has changed since this was asked, so nothing was done."),
            });
        }
        match self.needs(db, actor, call) {
            Ok(Some((_, ask, _))) if ask.max_cost > request.max_cost => Some(err("costs_more", "This would cost more now than when it was asked, so nothing was done.")),
            Ok(_) => None,
            Err(e) => Some(e),
        }
    }

    /// What an agent's call needs: the permission it falls under, how to ask a person, and whether its cost is money nobody
    /// has agreed to yet. None when it needs nothing.
    fn needs(&self, db: &Connection, actor: &Actor, call: &Call) -> Result<Option<(Permission, AskFor, bool)>> {
        let Actor::Agent { name, .. } = actor else { return Ok(None) };
        let settings = self.settings_in(db)?;
        let allowed = &settings.permissions;
        let ask = |title: String, text: String, max_cost: i64, run_id: Option<String>| AskFor { title, text: format!("{name} wants to {text}"), wrote: None, max_cost, run_id };
        let wrote = |what: &str, text: &str| Some(format!("{what}: {}", rules::quoted(&rules::clean_line(text))));
        let mut fresh_money = true;
        let (permission, ask) = match call {
            Call::MakePicture { request } => {
                let sent = request.references.len() + usize::from(request.mode == MakeMode::Change);
                let mut cost = catalog::picture_cost(&request.options, sent)?;
                let mut known = settings.default_guardrails.clone();
                let (title, run_id) = match &request.card_id {
                    Some(id) => {
                        let card = store::card(db, id)?;
                        known = card.guardrails;
                        let run = store::run(db, &card.run_id)?;
                        cost += rules::cost_after_approval(&run.steps, rules::generate_step(&run.steps));
                        (card.name, Some(run.id))
                    }
                    None => (rules::short_name(&request.text), None),
                };
                let (what, label) = if request.mode == MakeMode::Change { ("change this picture", "Change") } else { ("make this picture", "Prompt") };
                let mut lines = wrote(label, &request.text);
                // They are sent with the prompt, so any the person did not set are shown.
                if request.guardrails != known {
                    let rules = if request.guardrails.is_empty() { "none".into() } else { quoted_list(&request.guardrails, ", ") };
                    lines = lines.map(|l| format!("{l}\nGuardrails: {rules}"));
                }
                (allowed.make, AskFor { wrote: lines, ..ask(title, format!("{what}, for up to {}.", money(cost)), cost, run_id) })
            }
            Call::StartJob { request } => {
                let plan = plan_job(db, request)?;
                let cost = if request.start { plan.cost } else { 0 };
                let what = if request.start { format!("start this: {}, up to {}.", count(plan.pictures as usize, "picture"), money(cost)) } else { format!("add this job: {}.", count(plan.pictures as usize, "picture")) };
                let ideas = Some(format!("Ideas:\n{}", quoted_list(&plan.ideas, "\n")));
                (allowed.start, AskFor { wrote: ideas, ..ask(plan.name, what, cost, None) })
            }
            Call::BeginJob { job_id } => {
                let run = store::run(db, job_id)?;
                if run.begun {
                    return Ok(None);
                }
                let cards = store::cards(db, job_id)?;
                let cost = cards.iter().map(|c| view::cost_left(&run, c)).sum();
                let pictures = cards.len() * rules::per_idea(&run.steps) as usize;
                (allowed.start, ask(run.name, format!("start this: {}, up to {}.", count(pictures, "picture"), money(cost)), cost, Some(run.id)))
            }
            Call::CancelJob { job_id } => {
                let run = store::run(db, job_id)?;
                if same_agent(&run.started_by, actor) {
                    return Ok(None);
                }
                (Permission::Ask, ask(run.name, "cancel this job. It did not start it.".into(), 0, Some(run.id)))
            }
            Call::CancelBatch { batch_id } => {
                let run = store::run(db, &store::batch(db, batch_id)?.run_id)?;
                if same_agent(&run.started_by, actor) {
                    return Ok(None);
                }
                (Permission::Ask, ask(run.name, "cancel a batch in this job. It did not start it.".into(), 0, Some(run.id)))
            }
            Call::Decide { card_ids, decision, reason } => {
                let (mut cost, mut own) = (0, true);
                let (title, run_id) = title_of(db, card_ids)?;
                for id in card_ids {
                    let card = store::card(db, id)?;
                    let run = store::run(db, &card.run_id)?;
                    own &= same_agent(&run.started_by, actor);
                    cost += rules::cost_after_approval(&run.steps, card.step);
                }
                let pictures = count(card_ids.len(), "picture");
                let why = reason.as_deref().filter(|r| !r.trim().is_empty()).and_then(|r| wrote("Its reason", r));
                let (permission, ask) = match decision {
                    // Its own job was started with the whole cost in view.
                    Decision::Approve => {
                        fresh_money = !own;
                        let price = if cost > 0 { format!(", which costs up to {}", money(cost)) } else { String::new() };
                        (allowed.approve, ask(title, format!("approve {pictures}{price}."), cost, run_id))
                    }
                    Decision::Reject => (allowed.make, ask(title, format!("reject {pictures}."), 0, run_id)),
                    Decision::Restore => {
                        let mut cost = 0;
                        for id in card_ids {
                            let mut card = store::card(db, id)?;
                            let run = store::run(db, &card.run_id)?;
                            bring_back(&run, &mut card);
                            cost += view::cost_left(&run, &card);
                        }
                        (allowed.make, ask(title, format!("bring back {pictures}, for up to {}.", money(cost)), cost, run_id))
                    }
                };
                (permission, AskFor { wrote: why, ..ask })
            }
            Call::RetryCards { card_ids, prompt } => {
                let (title, run_id) = title_of(db, card_ids)?;
                let mut cost = 0;
                for id in card_ids {
                    let card = store::card(db, id)?;
                    check_not_refused(&from_agent(card.clone()), prompt.as_deref())?;
                    let run = store::run(db, &card.run_id)?;
                    cost += if prompt.is_some() { new_picture_price(&run, &card) } else { retry_price(&run, &card) };
                }
                let new = prompt.as_deref().filter(|p| !p.trim().is_empty()).and_then(|p| wrote("New prompt", p));
                (allowed.make, AskFor { wrote: new, ..ask(title, format!("make {} again, for up to {}.", count(card_ids.len(), "picture"), money(cost)), cost, run_id) })
            }
            Call::SaveWorkflow { workflow } => {
                let before = if workflow.id.is_empty() { None } else { Some(store::workflow(db, &workflow.id)?) };
                let own = before.as_ref().is_none_or(|w| same_agent(&w.made_by, actor));
                let (title, what) = match &before {
                    Some(old) => (&old.name, format!("change this workflow:\n{}", changes::list(old, workflow))),
                    None => (&workflow.name, format!("add this workflow: {}.", changes::steps(&workflow.steps))),
                };
                (if own { allowed.make } else { allowed.edit_workflow }, ask(rules::one_line(title), what, 0, None))
            }
            Call::SendBatch { job_id } => {
                let run = store::run(db, job_id)?;
                let ready: Vec<CardRow> = store::cards(db, job_id)?.into_iter().filter(|c| ready_for_batch(&run, c)).collect();
                let cost = ready.iter().map(|c| price_ahead(&run, c)).sum();
                fresh_money = !same_agent(&run.started_by, actor);
                let what = format!("send {} in this job now, for up to {}, without waiting for the rest.", count(ready.len(), "picture"), money(cost));
                (allowed.start, ask(run.name, what, cost, Some(run.id)))
            }
        };
        Ok(Some((permission, ask, fresh_money)))
    }

    /// None: go ahead. Some: a person has to say yes. An error: no.
    fn gate(&self, db: &Connection, actor: &Actor, call: &Call) -> Result<Option<AskFor>> {
        let Some((permission, mut ask, fresh_money)) = self.needs(db, actor, call)? else { return Ok(None) };
        let settings = self.settings_in(db)?;
        if permission == Permission::Never {
            return Err(err("not_allowed", "The person does not let agents do this. It can be changed in Nana Studio's Settings."));
        }
        let mut needs_yes = permission == Permission::Ask;
        if ask.max_cost > 0 && fresh_money {
            let limits = &settings.limits;
            let (everyone, agents) = store::spent_on(db, &today())?;
            let over = if ask.max_cost > catalog::micros(limits.agent_start) {
                Some(format!("That is over the {} it can spend without asking.", money(catalog::micros(limits.agent_start))))
            } else if agents + store::promised_to_agents(db)? + about_to_be_lined_up(db)? + ask.max_cost > catalog::micros(limits.agents_day) {
                Some(format!("That would go over the {} agents can spend in a day.", money(catalog::micros(limits.agents_day))))
            } else if everyone + ask.max_cost > catalog::micros(limits.everyone_day) {
                Some(format!("That would go over today's limit of {}.", money(catalog::micros(limits.everyone_day))))
            } else {
                None
            };
            if let Some(why) = over {
                ask.text = format!("{} {why}", ask.text);
                needs_yes = true;
            }
        }
        if let Some(wrote) = &ask.wrote {
            ask.text = format!("{}\n{wrote}", ask.text);
        }
        Ok(needs_yes.then_some(ask))
    }

    /// Does it. `allowed` means a person said yes to exactly this, cost included.
    fn perform(&self, db: &Connection, actor: &Actor, call: &Call, allowed: bool) -> Result<Made> {
        match call {
            Call::MakePicture { request } => self.make(db, actor, request, allowed),
            Call::StartJob { request } => {
                if request.start {
                    self.need_key()?;
                }
                let plan = plan_job(db, request)?;
                let run = RunRow {
                    id: new_id(),
                    kind: JobKind::Board,
                    name: plan.name,
                    workflow_id: Some(plan.workflow.id),
                    workflow_name: plan.workflow.name,
                    steps: plan.workflow.steps,
                    started_by: actor.clone(),
                    begun: request.start,
                    cancelled: false,
                    send_now: false,
                    cost_limit: is_agent(actor).then_some(plan.cost),
                    allowed,
                    told: None,
                    created_at: now_text(),
                    finished_at: None,
                };
                store::insert_run(db, &run)?;
                let Some(Step::Generate { guardrails, options, references }) = run.steps.get(rules::generate_step(&run.steps)) else {
                    return Err(err("bad_workflow", "This workflow has no step that makes the picture."));
                };
                for (n, idea) in plan.ideas.iter().enumerate() {
                    // Room between ideas, for the extra cards when one gets several prompts.
                    let card = CardRow {
                        idea: idea.clone(),
                        prompt: if rules::writes_prompts(&run.steps) { String::new() } else { idea.clone() },
                        ..new_card(&run, (n as i64 + 1) * 10, rules::short_name(idea), idea, guardrails.clone(), options.clone(), references.clone(), actor)
                    };
                    store::save_card(db, &card)?;
                }
                let what = if request.start { "Started" } else { "Added to To do" };
                store::event(db, &run.id, None, actor, &format!("{what} with {}", count(plan.ideas.len(), "idea")), None)?;
                Ok(Made::Job { id: run.id })
            }
            Call::BeginJob { job_id } => {
                let mut run = store::run(db, job_id)?;
                if !run.begun {
                    self.need_key()?;
                    if run.cancelled {
                        return Err(err("cancelled", "This job was cancelled. Bring its pictures back first."));
                    }
                    let mut cost = 0;
                    for mut card in store::cards(db, job_id)? {
                        cost += view::cost_left(&run, &card);
                        card.cause = actor.clone();
                        store::save_card(db, &card)?;
                    }
                    run.begun = true;
                    run.allowed = allowed;
                    // Work an agent added but a person started has a person's yes.
                    run.cost_limit = is_agent(actor).then_some(cost);
                    store::save_run(db, &run)?;
                    store::event(db, job_id, None, actor, "Started", None)?;
                }
                Ok(Made::Job { id: run.id })
            }
            Call::CancelJob { job_id } => cancel_job(db, actor, job_id),
            Call::CancelBatch { batch_id } => {
                let mut batch = store::batch(db, batch_id)?;
                if !batch.state.is_open() {
                    return Err(err("batch_over", "That batch has already ended."));
                }
                batch.cancel_wanted = true;
                batch.next_check = Some(now_ms());
                store::save_batch(db, &batch)?;
                for attempt in store::attempts_of_batch(db, batch_id)? {
                    let mut card = store::card(db, &attempt.card_id)?;
                    if card.active.as_ref() == Some(&attempt.id) && card.state == CardState::Working {
                        card.stopping = true;
                        store::save_card(db, &card)?;
                    }
                }
                store::event(db, &batch.run_id, None, actor, "Asked Google to stop the batch", None)?;
                Ok(Made::Batch { id: batch_id.clone() })
            }
            Call::Decide { card_ids, decision, reason } => self.decide_cards(db, actor, card_ids, *decision, reason.as_deref(), allowed),
            Call::RetryCards { card_ids, prompt } => self.retry(db, actor, card_ids, prompt.as_deref(), allowed),
            Call::SaveWorkflow { workflow } => save_workflow(db, actor, workflow),
            Call::SendBatch { job_id } => {
                let mut run = store::run(db, job_id)?;
                let ready: Vec<CardRow> = store::cards(db, job_id)?.into_iter().filter(|c| ready_for_batch(&run, c)).collect();
                if !run.begun || ready.is_empty() {
                    return Err(err("nothing_ready", "No picture in this job is ready to send in a batch."));
                }
                for mut card in ready {
                    card.cause = actor.clone();
                    card.limit_ok |= allowed;
                    store::save_card(db, &card)?;
                }
                run.send_now = true;
                store::save_run(db, &run)?;
                store::event(db, job_id, None, actor, "Sent what was ready without waiting for the rest", None)?;
                Ok(Made::Job { id: run.id })
            }
        }
    }

    fn need_key(&self) -> Result<()> {
        self.key()?.map(|_| ()).ok_or_else(|| err("no_key", "Add your Google key in Settings first."))
    }

    fn make(&self, db: &Connection, actor: &Actor, request: &MakeRequest, allowed: bool) -> Result<Made> {
        self.need_key()?;
        let text = request.text.trim();
        if text.is_empty() {
            return Err(err("no_text", if request.mode == MakeMode::Change { "Say what should change." } else { "Write what the picture should show." }));
        }
        catalog::check_options(&request.options)?;
        check_references(db, &request.references, usize::from(request.mode == MakeMode::Change))?;
        let mut existing = request.card_id.as_deref().map(|id| store::card(db, id)).transpose()?;
        let base = match request.mode {
            MakeMode::New => None,
            MakeMode::Change => {
                let id = request.base_version.clone().or_else(|| existing.as_ref().and_then(|c| c.current.clone())).ok_or_else(|| err("no_base", "Pick the picture that should change."))?;
                let base = store::attempt(db, &id)?;
                if existing.as_ref().is_some_and(|c| c.id != base.card_id) {
                    return Err(err("other_picture", "That try belongs to another picture. Change that picture instead, or use it as a reference."));
                }
                if base.state != AttemptState::Ready || base.path.is_none() {
                    return Err(err("no_base", "That try has no picture to change."));
                }
                Some(id)
            }
        };
        let ask = Ask { mode: request.mode, text: text.into(), base };
        let (run, mut card) = match existing.take() {
            Some(card) => {
                let mut run = store::run(db, &card.run_id)?;
                let mut card = from_agent(card);
                let g = rules::generate_step(&run.steps);
                if !run.begun {
                    return Err(err("not_started", "This job has not started yet."));
                }
                if card.state == CardState::Working || (card.state == CardState::Waiting && card.blocked.is_none() && card.step <= g) {
                    return Err(err("still_making", "This picture is still being made. Wait for it, or cancel it."));
                }
                refuse_unclear(actor, &card)?;
                if is_refused(&card) && ask == card.ask && request.guardrails == card.guardrails && request.options == card.options && request.references == card.refs {
                    return Err(refused(&card));
                }
                card.step = g;
                card.guardrails = request.guardrails.clone();
                card.options = request.options.clone();
                card.refs = request.references.clone();
                run.cancelled = false;
                run.finished_at = None;
                store::save_run(db, &run)?;
                (run, card)
            }
            None => {
                let step = Step::Generate { guardrails: request.guardrails.clone(), options: request.options.clone(), references: request.references.clone() };
                let name = rules::short_name(text);
                let run = RunRow {
                    id: new_id(),
                    // Create belongs to the person. What an agent asks for goes on the board.
                    kind: if is_agent(actor) { JobKind::Board } else { JobKind::Create },
                    name: name.clone(),
                    workflow_id: None,
                    workflow_name: "Create".into(),
                    steps: vec![step],
                    started_by: actor.clone(),
                    begun: true,
                    cancelled: false,
                    send_now: false,
                    cost_limit: None,
                    allowed: false,
                    told: None,
                    created_at: now_text(),
                    finished_at: None,
                };
                store::insert_run(db, &run)?;
                let card = new_card(&run, 10, name, text, request.guardrails.clone(), request.options.clone(), request.references.clone(), actor);
                (run, card)
            }
        };
        if ask.mode == MakeMode::New {
            card.prompt = text.into();
        }
        card.ask = ask;
        send_again(&mut card, actor, allowed);
        store::save_card(db, &card)?;
        let what = if request.mode == MakeMode::Change { format!("Asked for a change: {text}") } else { "Asked for a picture".to_string() };
        store::event(db, &run.id, Some(&card.id), actor, &what, None)?;
        Ok(Made::Cards { ids: vec![card.id] })
    }

    fn decide_cards(&self, db: &Connection, actor: &Actor, ids: &[String], decision: Decision, reason: Option<&str>, allowed: bool) -> Result<Made> {
        let reason = reason.map(str::trim).filter(|r| !r.is_empty());
        if ids.is_empty() {
            return Err(err("no_cards", "Pick at least one picture."));
        }
        if is_agent(actor) && reason.is_none() && decision != Decision::Restore {
            return Err(err("reason_needed", "Say in a few words why."));
        }
        for id in ids {
            let card = from_agent(store::card(db, id)?);
            let mut run = store::run(db, &card.run_id)?;
            let mut card = card;
            let step = run.steps.get(card.step);
            let person_only = matches!(step, Some(Step::Approve { person_only: true }));
            if is_agent(actor) && person_only {
                return Err(err("person_only", "Only a person can decide this step."));
            }
            let before = Before { state: card.state, step: card.step, cause: card.cause.clone(), put_aside_from: card.put_aside_from };
            let said = match decision {
                Decision::Approve => {
                    if card.state != CardState::NeedsYou {
                        return Err(err("not_waiting", format!("{} is not waiting for approval.", rules::quoted(&card.name))));
                    }
                    card.step += 1;
                    card.state = if card.step >= run.steps.len() { CardState::Done } else { CardState::Waiting };
                    card.cause = actor.clone();
                    card.limit_ok = allowed;
                    "Approved"
                }
                Decision::Reject => {
                    let open = matches!(card.state, CardState::NeedsYou | CardState::Failed | CardState::Unclear | CardState::Done) || card.blocked.is_some();
                    if !open {
                        return Err(err("not_waiting", format!("{} cannot be rejected right now.", rules::quoted(&card.name))));
                    }
                    refuse_unclear(actor, &card)?;
                    card.put_aside_from = Some(card.state);
                    card.state = CardState::Rejected;
                    card.blocked = None;
                    "Rejected"
                }
                Decision::Restore => {
                    if !matches!(card.state, CardState::Rejected | CardState::Cancelled) {
                        return Err(err("not_waiting", format!("{} was not rejected or cancelled.", rules::quoted(&card.name))));
                    }
                    bring_back(&run, &mut card);
                    refuse_unclear(actor, &card)?;
                    card.cause = actor.clone();
                    card.limit_ok = allowed;
                    run.cancelled = false;
                    "Brought back"
                }
            };
            if decision == Decision::Restore {
                card.undo = None;
                card.hold_until = None;
            } else {
                card.undo = Some(before);
                card.hold_until = Some(now_ms() + self.inner.timing.hold_ms);
            }
            run.finished_at = None;
            store::save_run(db, &run)?;
            store::save_card(db, &card)?;
            let text = reason.map_or(said.to_string(), |r| format!("{said}: {r}"));
            store::event(db, &run.id, Some(id), actor, &text, None)?;
        }
        Ok(Made::Cards { ids: ids.to_vec() })
    }

    pub(super) fn undo_cards(&self, db: &Connection, ids: &[String]) -> Result<()> {
        for id in ids {
            let mut card = store::card(db, id)?;
            let before = card.undo.take().filter(|_| card.hold_until.is_some_and(|t| t > now_ms())).ok_or_else(|| err("too_late", "It is too late to undo this."))?;
            card.state = before.state;
            card.step = before.step;
            card.cause = before.cause;
            card.put_aside_from = before.put_aside_from;
            card.hold_until = None;
            card.limit_ok = false;
            store::save_card(db, &card)?;
            store::event(db, &card.run_id, Some(id), &Actor::You, "Undone", None)?;
        }
        Ok(())
    }

    fn retry(&self, db: &Connection, actor: &Actor, ids: &[String], prompt: Option<&str>, allowed: bool) -> Result<Made> {
        self.need_key()?;
        if ids.is_empty() {
            return Err(err("no_cards", "Pick at least one picture."));
        }
        let prompt = prompt.map(str::trim).filter(|p| !p.is_empty());
        for id in ids {
            let mut card = from_agent(store::card(db, id)?);
            let mut run = store::run(db, &card.run_id)?;
            let busy = card.state == CardState::Working || (card.state == CardState::Waiting && card.blocked.is_none());
            if busy || !run.begun && card.state != CardState::Cancelled {
                return Err(err("still_making", format!("{} is still on its way. Wait for it, or cancel it.", rules::quoted(&card.name))));
            }
            refuse_unclear(actor, &card)?;
            check_not_refused(&card, prompt)?;
            if card.blocked.is_some() && is_agent(actor) && !allowed {
                return Err(err("needs_person", format!("{} needs a person: {}", rules::quoted(&card.name), card.blocked.as_deref().unwrap_or(""))));
            }
            if prompt.is_some() || starts_over(&run, &card) {
                card.step = rules::generate_step(&run.steps);
            }
            if let Some(prompt) = prompt {
                card.prompt = prompt.into();
                card.ask = Ask::prompt(prompt);
            }
            send_again(&mut card, actor, allowed || !is_agent(actor));
            run.cancelled = false;
            run.finished_at = None;
            store::save_run(db, &run)?;
            store::save_card(db, &card)?;
            store::event(db, &run.id, Some(id), actor, if prompt.is_some() { "Asked again with a new prompt" } else { "Asked again" }, None)?;
        }
        Ok(Made::Cards { ids: ids.to_vec() })
    }
}

fn replay(db: &Connection, result: &str) -> Result<Reply> {
    let reply: Reply = serde_json::from_str(result).map_err(|_| err("database", "The first answer to this call could not be read."))?;
    let Reply::Waiting { request_id } = &reply else { return Ok(reply) };
    let request = store::request(db, request_id)?;
    match request.state {
        RequestState::Waiting if request.expires > now_ms() => Ok(reply),
        RequestState::Allowed => match request.result.as_deref().and_then(|r| serde_json::from_str(r).ok()) {
            Some(made) => Ok(Reply::Done { made }),
            None => Err(err("not_done", request.error.unwrap_or_else(|| "This was allowed but did not work.".into()))),
        },
        RequestState::Declined => Err(declined()),
        _ => Err(err("expired", "Nobody answered this request within 7 days. Ask again with a new call id.")),
    }
}

/// The request, and whether it is a new one.
fn file_request(db: &Connection, actor: &Actor, call: &Call, fingerprint: &str, ask: AskFor) -> Result<(RequestRow, bool)> {
    let Actor::Agent { id, name } = actor else { return Err(err("not_allowed", "Only agents ask.")) };
    let now = now_ms();
    let seen = seen_by(db, call)?;
    let fingerprint = &format!("{fingerprint} {}", store::json(&seen));
    if let Some(same) = store::same_request(db, fingerprint)? {
        match same.state {
            RequestState::Waiting if same.expires > now => return Ok((same, false)),
            RequestState::Declined if same.answered.is_some_and(|t| t + DAY_MS > now) => return Err(declined()),
            _ => {}
        }
    }
    if store::waiting_requests(db)?.iter().filter(|r| r.agent_id == *id && r.expires > now).count() >= MOST_WAITING {
        return Err(err("too_many_requests", format!("{MOST_WAITING} of your requests are already waiting for a person.")));
    }
    let request = RequestRow {
        id: new_id(),
        agent_id: id.clone(),
        agent_name: name.clone(),
        action: call.action().into(),
        title: ask.title,
        text: ask.text,
        max_cost: ask.max_cost,
        run_id: ask.run_id,
        call: store::json(call),
        seen,
        state: RequestState::Waiting,
        result: None,
        error: None,
        created: now,
        expires: now + REQUEST_LASTS_MS,
        answered: None,
    };
    store::insert_request(db, &request, fingerprint)?;
    Ok((request, true))
}

struct JobPlan {
    name: String,
    workflow: Workflow,
    ideas: Vec<String>,
    pictures: u32,
    until: i64,
    cost: i64,
}

fn plan_job(db: &Connection, request: &StartRequest) -> Result<JobPlan> {
    let mut workflow = store::workflow(db, &request.workflow_id)?;
    for step in &mut workflow.steps {
        match step {
            Step::Generate { options, .. } => {
                options.when = request.when.unwrap_or(options.when);
                if let Some(model) = &request.model {
                    options.model = model.clone();
                }
            }
            Step::Upscale { when, .. } => *when = request.when.unwrap_or(*when),
            _ => {}
        }
    }
    rules::check_steps(&workflow.steps)?;
    if let Some(Step::Generate { references, .. }) = workflow.steps.get(rules::generate_step(&workflow.steps)) {
        check_references(db, references, 0)?;
    }
    let ideas: Vec<String> = request.ideas.iter().map(|i| i.trim().to_string()).filter(|i| !i.is_empty()).collect();
    let Some(first) = ideas.first() else { return Err(err("no_ideas", "Write at least one idea.")) };
    let name = match request.name.as_deref().map(rules::one_line).filter(|n| !n.is_empty()) {
        Some(name) => name,
        None if ideas.len() == 1 => rules::short_name(first),
        None => format!("{} and {} more", rules::short_name(first), ideas.len() - 1),
    };
    let wanted = ideas.len() * rules::per_idea(&workflow.steps) as usize;
    if wanted > rules::MOST_PICTURES {
        return Err(err("too_many", format!("A job can have at most {} pictures. This one would have {wanted}. Split it into smaller jobs.", rules::MOST_PICTURES)));
    }
    let (pictures, until, cost) = rules::estimate(&workflow.steps, ideas.len())?;
    Ok(JobPlan { name, workflow, ideas, pictures, until, cost })
}

pub fn estimate(db: &Connection, request: &StartRequest) -> Result<Estimate> {
    let plan = plan_job(db, request)?;
    Ok(Estimate { pictures: plan.pictures, until_approval: catalog::dollars(plan.until), if_all_approved: catalog::dollars(plan.cost) })
}

#[allow(clippy::too_many_arguments)]
pub fn new_card(run: &RunRow, position: i64, name: String, text: &str, guardrails: Vec<String>, options: ImageOptions, refs: Vec<String>, cause: &Actor) -> CardRow {
    CardRow {
        id: new_id(),
        run_id: run.id.clone(),
        position,
        name,
        idea: text.into(),
        prompt: text.into(),
        guardrails,
        options,
        refs,
        state: CardState::Waiting,
        step: 0,
        ask: Ask::prompt(text),
        error: None,
        blocked: None,
        current: None,
        active: None,
        stopping: false,
        limit_ok: false,
        hold_until: None,
        undo: None,
        put_aside_from: None,
        agent_from: None,
        with_agent: None,
        with_agent_since: None,
        cause: cause.clone(),
    }
}

/// Puts a card back in line for the step it is on.
fn send_again(card: &mut CardRow, cause: &Actor, limit_ok: bool) {
    card.state = CardState::Waiting;
    card.active = None;
    card.error = None;
    // Only a card that was stopped by a limit has had that limit in view.
    card.limit_ok = limit_ok && (card.blocked.as_deref().is_some_and(super::plan::is_limit) || is_agent(cause));
    card.blocked = None;
    card.stopping = false;
    card.hold_until = None;
    card.undo = None;
    card.put_aside_from = None;
    card.cause = cause.clone();
}

fn bring_back(run: &RunRow, card: &mut CardRow) {
    let from = card.put_aside_from.take();
    let waits = view::step_kind(run, card) == APPROVE && card.step < run.steps.len();
    card.state = match from {
        Some(CardState::Working) | None if waits => CardState::NeedsYou,
        Some(CardState::Working) | None => CardState::Waiting,
        Some(state) => state,
    };
    card.stopping = false;
}

/// Whether this agent is the one a card waits for.
pub fn sent_to(card: &CardRow, agent_name: &str) -> bool {
    card.state == CardState::NeedsAgent && card.with_agent.as_deref().is_none_or(|n| n == agent_name || n == view::ANY_AGENT)
}

/// A card that was with an agent goes on from where it was.
pub fn from_agent(mut card: CardRow) -> CardRow {
    if card.state == CardState::NeedsAgent {
        card.state = card.agent_from.take().unwrap_or(CardState::NeedsYou);
        card.with_agent = None;
        card.with_agent_since = None;
    }
    card
}

/// In this state now, or put aside from it: rejecting or cancelling a card does not change what happened at Google.
fn was(card: &CardRow, state: CardState) -> bool {
    card.state == state || matches!(card.state, CardState::Rejected | CardState::Cancelled) && card.put_aside_from == Some(state)
}

pub fn refuse_unclear(actor: &Actor, card: &CardRow) -> Result<()> {
    if is_agent(actor) && was(card, CardState::Unclear) {
        return Err(err("unclear_person_only", format!("{} may already have been charged, so only a person can try it again.", rules::quoted(&card.name))));
    }
    Ok(())
}

fn check_references(db: &Connection, ids: &[String], others: usize) -> Result<()> {
    rules::check_reference_count(ids.len() + others)?;
    for id in ids {
        if store::reference(db, id)?.is_none() {
            return Err(err("not_found", "One of the reference pictures is not here anymore. Add it again."));
        }
    }
    Ok(())
}

/// Only for agents' calls: a request names one job, so it can only be about one.
fn title_of(db: &Connection, card_ids: &[String]) -> Result<(String, Option<String>)> {
    let first = store::card(db, card_ids.first().ok_or_else(|| err("no_cards", "Pick at least one picture."))?)?;
    for id in card_ids {
        if store::card(db, id)?.run_id != first.run_id {
            return Err(err("more_than_one_job", "These pictures are from more than one job. Make one call for each job."));
        }
    }
    let run = store::run(db, &first.run_id)?;
    Ok((if card_ids.len() == 1 { first.name } else { run.name }, Some(run.id)))
}

fn ready_for_batch(run: &RunRow, card: &CardRow) -> bool {
    card.state == CardState::Waiting && card.hold_until.is_none() && batch_step(run, card)
}

/// Trying again picks up where a card stopped, except when it stopped with a picture: then it makes another one.
fn starts_over(run: &RunRow, card: &CardRow) -> bool {
    card.step >= run.steps.len() || view::step_kind(run, card) == APPROVE || matches!(card.state, CardState::Done | CardState::Rejected | CardState::NeedsYou)
}

/// Google blocked what this card asks for. Only another prompt can help.
pub fn is_refused(card: &CardRow) -> bool {
    was(card, CardState::Failed) && card.error.as_deref() == Some(BLOCKED)
}

fn refused(card: &CardRow) -> super::EngineError {
    err("blocked", format!("Google blocked {}. Change the prompt to try again.", rules::quoted(&card.name)))
}

fn check_not_refused(card: &CardRow, prompt: Option<&str>) -> Result<()> {
    if is_refused(card) && prompt.is_none_or(|p| p.trim().is_empty() || Ask::prompt(p.trim()) == card.ask) {
        return Err(refused(card));
    }
    Ok(())
}

/// Single pictures agents asked for a moment ago, which the planner has not counted yet.
fn about_to_be_lined_up(db: &Connection) -> Result<i64> {
    let mut sum = 0;
    for run in store::open_runs(db)?.iter().filter(|r| r.cost_limit.is_none()) {
        let waits = |c: &&CardRow| c.state == CardState::Waiting && c.blocked.is_none() && is_agent(&c.cause);
        sum += store::cards(db, &run.id)?.iter().filter(waits).map(|c| retry_price(run, c)).sum::<i64>();
    }
    Ok(sum)
}

/// What another picture for this card costs before anyone is asked again: the picture, and what follows it by itself.
fn new_picture_price(run: &RunRow, card: &CardRow) -> i64 {
    view::generate_cost(card) + rules::cost_after_approval(&run.steps, rules::generate_step(&run.steps))
}

/// What trying this card again would cost before anyone is asked again, with the same prompt.
pub fn retry_price(run: &RunRow, card: &CardRow) -> i64 {
    if starts_over(run, card) {
        return new_picture_price(run, card);
    }
    price_ahead(run, card)
}

/// The step a card is on and what follows it by itself, up to the next approval.
fn price_ahead(run: &RunRow, card: &CardRow) -> i64 {
    let times = if view::step_kind(run, card) == rules::WRITE_PROMPTS { rules::per_idea(&run.steps) as i64 } else { 1 };
    step_price(run, card) + times * rules::cost_after_approval(&run.steps, card.step)
}

/// The highest price of the step a card is on.
pub fn step_price(run: &RunRow, card: &CardRow) -> i64 {
    match run.steps.get(card.step) {
        Some(step) if step.kind() != GENERATE => rules::step_cost(step).unwrap_or(0),
        _ => view::generate_cost(card),
    }
}

pub fn batch_step(run: &RunRow, card: &CardRow) -> bool {
    match run.steps.get(card.step) {
        Some(Step::Generate { .. }) => card.options.when == When::Batch,
        Some(Step::Upscale { when, .. }) => *when == When::Batch,
        _ => false,
    }
}

fn cancel_job(db: &Connection, actor: &Actor, job_id: &str) -> Result<Made> {
    let mut run = store::run(db, job_id)?;
    run.cancelled = true;
    run.send_now = false;
    if !run.begun {
        run.finished_at = Some(now_text());
    }
    store::save_run(db, &run)?;
    let attempts = store::attempts_of_run(db, job_id)?;
    for card in store::cards(db, job_id)? {
        let mut card = from_agent(card);
        if matches!(card.state, CardState::Done | CardState::Rejected | CardState::Cancelled) && card.hold_until.is_none() {
            continue;
        }
        let active = attempts.iter().find(|a| Some(&a.id) == card.active.as_ref() && card.state == CardState::Working);
        match active {
            // Google has it, or may have it: the card stays until Google answers.
            Some(a) if a.state.is_open() && !(a.state == AttemptState::Queued && a.batch_id.is_none()) => card.stopping = true,
            _ => {
                if let Some(a) = active.filter(|a| a.state == AttemptState::Queued) {
                    let mut a = a.clone();
                    a.state = AttemptState::Cancelled;
                    a.error = Some("Cancelled".into());
                    store::save_attempt(db, &a)?;
                }
                if card.state == CardState::Done || card.state == CardState::Rejected {
                    card.hold_until = None;
                    card.undo = None;
                } else {
                    card.put_aside_from = Some(card.state);
                    card.state = CardState::Cancelled;
                    card.hold_until = None;
                    card.undo = None;
                    card.blocked = None;
                }
            }
        }
        store::save_card(db, &card)?;
    }
    for mut batch in store::batches_of_run(db, job_id)? {
        if batch.state.is_open() {
            batch.cancel_wanted = true;
            batch.next_check = Some(now_ms());
            store::save_batch(db, &batch)?;
        }
    }
    store::event(db, job_id, None, actor, "Cancelled", None)?;
    Ok(Made::Job { id: job_id.into() })
}

fn save_workflow(db: &Connection, actor: &Actor, workflow: &Workflow) -> Result<Made> {
    let mut workflow = workflow.clone();
    workflow.name = rules::one_line(&workflow.name);
    if workflow.name.is_empty() {
        return Err(err("no_name", "Give the workflow a name."));
    }
    rules::check_steps(&workflow.steps)?;
    if let Some(Step::Generate { references, .. }) = workflow.steps.get(rules::generate_step(&workflow.steps)) {
        check_references(db, references, 0)?;
    }
    let before = if workflow.id.is_empty() { None } else { Some(store::workflow(db, &workflow.id)?) };
    if before.as_ref().is_some_and(|w| w.built_in) {
        return Err(err("built_in", "This workflow came with the app. Duplicate it to change it."));
    }
    if is_agent(actor) {
        let folder = |steps: &[Step]| steps.iter().find_map(|s| if let Step::Export { folder, .. } = s { folder.clone() } else { None });
        if folder(&workflow.steps).is_some() && folder(&workflow.steps) != before.as_ref().and_then(|w| folder(&w.steps)) {
            return Err(err("person_only", "Only a person can choose the export folder."));
        }
        if before.as_ref().is_some_and(|w| rules::loosens(&w.steps, &workflow.steps)) {
            return Err(err("person_only", "Only a person can change a step that waits for a person."));
        }
    }
    workflow.made_by = before.as_ref().map_or_else(|| actor.clone(), |w| w.made_by.clone());
    if before.is_none() {
        workflow.id = new_id();
    }
    workflow.built_in = false;
    workflow.updated_at = now_text();
    store::save_workflow(db, &workflow)?;
    Ok(Made::Workflow { id: workflow.id })
}
