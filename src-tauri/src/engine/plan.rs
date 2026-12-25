//! Decides what can happen next: which cards move on, which requests are lined up, what waits for a person. It only
//! writes that down. Every reservation of money is made here, in the same transaction as the row that will be sent.

use std::collections::BTreeMap;

use rusqlite::Connection;

use super::rules::{self, count, money, APPROVE, EXPORT, UPSCALE};
use super::store::{self, Ask, AttemptRow, AttemptState, BatchRow, BatchRowState, CardRow, RunRow, Sending};
use super::types::*;
use super::{act, catalog, files, new_id, now_ms, now_text, today, view, Engine, Notice, Result};

struct Around {
    settings: Settings,
    has_key: bool,
    /// Google turned the key away. Nothing is sent until a key works.
    trouble: Option<String>,
    can_write: Option<bool>,
    notices: Vec<Notice>,
}

impl Engine {
    /// Moves everything that can move. True when something changed.
    pub(super) fn plan(&self) -> Result<bool> {
        let has_key = self.key().ok().flatten().is_some();
        let (changed, notices) = self.tx(|db| {
            let before = db.total_changes();
            let mut around = Around { settings: self.settings_in(db)?, has_key, trouble: trouble(db)?, can_write: None, notices: vec![] };
            db.execute("UPDATE requests SET state = 'expired' WHERE state = 'waiting' AND expires_ms <= ?1", [now_ms()])?;
            for mut run in store::open_runs(db)? {
                plan_run(db, &mut run, &mut around)?;
            }
            Ok((db.total_changes() != before, around.notices))
        })?;
        for notice in notices {
            self.tell(notice);
        }
        Ok(changed)
    }
}

pub(super) fn trouble(db: &Connection) -> Result<Option<String>> {
    Ok(store::config(db, super::KEY_TROUBLE)?.filter(|t| !t.is_empty()))
}

fn plan_run(db: &Connection, run: &mut RunRow, around: &mut Around) -> Result<()> {
    let now = now_ms();
    let paused = around.settings.paused;
    let mut cards = store::cards(db, &run.id)?;
    let mut gathered: BTreeMap<(usize, String), Vec<usize>> = BTreeMap::new();
    for (i, card) in cards.iter_mut().enumerate() {
        if let Some(until) = card.hold_until {
            if until > now {
                continue;
            }
            card.hold_until = None;
            card.undo = None;
            store::save_card(db, card)?;
        }
        if card.state != CardState::Waiting {
            continue;
        }
        match run.steps.get(card.step).map(Step::kind) {
            None => {
                card.state = CardState::Done;
                card.blocked = None;
                store::save_card(db, card)?;
            }
            Some(APPROVE) => {
                card.state = CardState::NeedsYou;
                card.blocked = None;
                store::save_card(db, card)?;
            }
            Some(EXPORT) => {
                card.state = CardState::Working;
                card.active = None;
                card.blocked = None;
                store::save_card(db, card)?;
            }
            Some(_) if paused => {}
            Some(_) if act::batch_step(run, card) => {
                let model = if view::step_kind(run, card) == UPSCALE { catalog::UPSCALE_MODEL.to_string() } else { card.options.model.clone() };
                gathered.entry((card.step, model)).or_default().push(i);
            }
            Some(_) => {
                line_up(db, run, card, None, around)?;
            }
        }
    }
    for ((step, model), ready) in gathered {
        // One batch for all: a card that can still get here is waited for, unless a person or agent said to send now.
        let coming = |c: &CardRow| {
            let alive = matches!(c.state, CardState::Waiting | CardState::Working | CardState::NeedsYou | CardState::NeedsAgent);
            c.step < step && alive || c.step <= step && c.hold_until.is_some()
        };
        if !run.send_now && cards.iter().any(coming) {
            continue;
        }
        let kind = if run.steps[step].kind() == UPSCALE { "upscale" } else { "image" };
        let mut batch = BatchRow {
            id: format!("nana-{}", new_id()),
            run_id: run.id.clone(),
            google_name: None,
            kind: kind.into(),
            model,
            state: BatchRowState::Sending,
            creating: false,
            google_state: None,
            cancel_wanted: false,
            key_print: None,
            needs_key: false,
            count: 0,
            cost: 0,
            tries: 0,
            checks: 0,
            sent: None,
            last_checked: None,
            next_check: None,
            created: now,
        };
        for i in ready {
            if let Some(cost) = line_up(db, run, &mut cards[i], Some(&batch.id), around)? {
                batch.count += 1;
                batch.cost += cost;
            }
        }
        if batch.count > 0 {
            store::save_batch(db, &batch)?;
        }
    }
    // One that is held was asked for too, and goes once it can.
    let held = cards.iter().any(|c| c.state == CardState::Waiting && c.blocked.is_some() && act::batch_step(run, c));
    if run.send_now && !paused && !held {
        run.send_now = false;
        store::save_run(db, run)?;
    }
    tell_about(db, run, &cards, around)
}

/// Reserves the cost and writes the request down. None when it has to wait, with the reason on the card.
fn line_up(db: &Connection, run: &RunRow, card: &mut CardRow, batch: Option<&str>, around: &mut Around) -> Result<Option<i64>> {
    let step = &run.steps[card.step];
    let (kind, ask, request, options, cost) = match step {
        Step::WritePrompts { instructions, per_idea } => {
            let request = Sending::Prompts { idea: card.idea.clone(), instructions: instructions.clone(), per_idea: *per_idea };
            ("prompts", card.idea.clone(), request, ImageOptions { model: catalog::PROMPT_MODEL.into(), when: When::Now, ..card.options.clone() }, catalog::prompts_cost(*per_idea))
        }
        Step::Generate { .. } => {
            let Ask { text, base, .. } = card.ask.clone();
            let request = Sending::Image { text: rules::with_guardrails(&text, &card.guardrails), base, refs: card.refs.clone() };
            let cost = catalog::picture_cost(&card.options, card.refs.len() + usize::from(card.ask.base.is_some()))?;
            ("image", text, request, card.options.clone(), cost)
        }
        Step::Upscale { size, when } => {
            let Some(base) = card.current.clone() else {
                card.state = CardState::Failed;
                card.error = Some("There is no picture to enlarge.".into());
                store::save_card(db, card)?;
                return Ok(None);
            };
            let options = catalog::upscale_options(size, &card.options.shape, *when);
            let cost = catalog::picture_cost(&options, 1)?;
            ("upscale", format!("Enlarged to {size}"), Sending::Upscale { base }, options, cost)
        }
        _ => return Ok(None),
    };
    if let Some((why, limit)) = why_not(db, run, card, cost, around)? {
        if card.blocked.as_ref() != Some(&why) {
            card.blocked = Some(why.clone());
            store::save_card(db, card)?;
        }
        if limit && store::config(db, "limit_told")?.as_deref() != Some(&today()) {
            store::set_config(db, "limit_told", &today())?;
            around.notices.push(Notice::LimitReached { title: run.name.clone(), text: why });
        }
        return Ok(None);
    }
    let number = 1 + store::attempts_of_card(db, &card.id)?.iter().filter(|a| a.kind != "prompts").count() as u32;
    let attempt = AttemptRow {
        id: new_id(),
        run_id: run.id.clone(),
        card_id: card.id.clone(),
        kind: kind.into(),
        number,
        ask,
        request,
        options,
        state: AttemptState::Queued,
        error: None,
        folder: around.settings.image_folder.clone(),
        path: None,
        thumb: None,
        width: None,
        height: None,
        cost,
        batch_id: batch.map(String::from),
        asked_by: card.cause.clone(),
        for_agent: matches!(card.cause, Actor::Agent { .. }),
        day: today(),
        tries: 0,
        not_before: 0,
        created_at: now_text(),
    };
    store::insert_attempt(db, &attempt)?;
    card.active = Some(attempt.id);
    card.state = CardState::Working;
    card.blocked = None;
    card.error = None;
    card.limit_ok = false;
    store::save_card(db, card)?;
    Ok(Some(cost))
}

/// Whether a card's reason for waiting, from `why_not`, is a spending limit.
pub(super) fn is_limit(why: &str) -> bool {
    why.starts_with("Today's limit") || why.starts_with("This would go over")
}

/// Why this cannot be sent now, and whether a spending limit is the reason.
fn why_not(db: &Connection, run: &RunRow, card: &CardRow, cost: i64, around: &mut Around) -> Result<Option<(String, bool)>> {
    if !around.has_key {
        return Ok(Some(("Add your Google key in Settings.".into(), false)));
    }
    if let Some(trouble) = &around.trouble {
        return Ok(Some((trouble.clone(), false)));
    }
    let folder = &around.settings.image_folder;
    if !*around.can_write.get_or_insert_with(|| files::can_write(folder)) {
        return Ok(Some(("The image folder cannot be opened. Check it in Settings.".into(), false)));
    }
    if card.cause != Actor::You && !around.settings.agents_enabled {
        return Ok(Some(("Agents are turned off. This goes on when you turn them on again, unless you press Go ahead.".into(), false)));
    }
    let agreed = run.allowed && run.cost_limit.is_some_and(|limit| store::spent_by_run(db, &run.id).is_ok_and(|spent| spent + cost <= limit));
    if card.limit_ok || agreed {
        return Ok(None);
    }
    let limits = &around.settings.limits;
    let (everyone, agents) = store::spent_on(db, &today())?;
    let day = catalog::micros(limits.everyone_day);
    if everyone + cost > day {
        return Ok(Some((format!("Today's limit of {} is reached. This goes on tomorrow, unless you press Go ahead.", money(day)), true)));
    }
    if matches!(card.cause, Actor::Agent { .. }) {
        let day = catalog::micros(limits.agents_day);
        if agents + cost > day {
            return Ok(Some((format!("Today's limit of {} for agents is reached. This goes on tomorrow, unless you press Go ahead.", money(day)), true)));
        }
        if let Some(limit) = run.cost_limit {
            if store::spent_by_run(db, &run.id)? + cost > limit {
                return Ok(Some((format!("This would go over the {} this job was started with.", money(limit)), true)));
            }
        }
    }
    Ok(None)
}

/// Marks a finished job and tells the person once when a job starts waiting for them or is done.
fn tell_about(db: &Connection, run: &mut RunRow, cards: &[CardRow], around: &mut Around) -> Result<()> {
    let column = view::column(run, cards, false);
    let still = cards.iter().any(|c| c.hold_until.is_some());
    if column == Column::Done && !still {
        run.finished_at = Some(now_text());
    }
    let news = match column {
        Column::NeedsYou => Some(column),
        Column::Done if !still => Some(column),
        Column::Done => run.told,
        _ => None,
    };
    if run.told == news && run.finished_at.is_none() {
        return Ok(());
    }
    // In Create the person is looking at the picture, except when it went off in a batch.
    let watched = run.kind == JobKind::Create && cards.iter().all(|c| c.options.when == When::Now);
    if run.told != news && !watched {
        let title = run.name.clone();
        let job_id = run.id.clone();
        let of = |state: CardState| cards.iter().filter(|c| c.state == state && c.blocked.is_none()).count();
        if column == Column::NeedsYou {
            let (failed, ready) = (of(CardState::Failed) + of(CardState::Unclear), of(CardState::NeedsYou));
            // A limit has its own notification.
            if failed + ready > 0 {
                let text = if ready > 0 { format!("{} to approve.", count(ready, "picture")) } else { format!("{} did not work.", count(failed, "picture")) };
                around.notices.push(Notice::NeedsYou { job_id, title, text });
            }
        } else if column == Column::Done && !run.cancelled && of(CardState::Done) > 0 {
            let n = of(CardState::Done);
            around.notices.push(Notice::Finished { job_id, title, text: format!("{} ready.", count(n, "picture")) });
        }
    }
    run.told = news;
    store::save_run(db, run)
}
