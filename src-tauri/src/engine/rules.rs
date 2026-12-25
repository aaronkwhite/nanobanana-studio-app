//! What a workflow may look like, what it costs, and the names of things. Plain functions, no database.

use super::catalog;
use super::types::*;
use super::{err, Result};

pub const WRITE_PROMPTS: &str = "write_prompts";
pub const GENERATE: &str = "generate";
pub const APPROVE: &str = "approve";
pub const UPSCALE: &str = "upscale";
pub const EXPORT: &str = "export";

/// One job, one screen, one bill a person can still judge.
pub const MOST_PICTURES: usize = 500;

pub const IDEAS_TO_EXPORT: &str = "ideas-to-export";
pub const QUICK_DRAFTS: &str = "quick-drafts";

impl Step {
    pub fn kind(&self) -> &'static str {
        match self {
            Step::WritePrompts { .. } => WRITE_PROMPTS,
            Step::Generate { .. } => GENERATE,
            Step::Approve { .. } => APPROVE,
            Step::Upscale { .. } => UPSCALE,
            Step::Export { .. } => EXPORT,
        }
    }
}

pub fn generate_step(steps: &[Step]) -> usize {
    steps.iter().position(|s| s.kind() == GENERATE).unwrap_or(0)
}

pub fn per_idea(steps: &[Step]) -> u8 {
    steps.iter().find_map(|s| if let Step::WritePrompts { per_idea, .. } = s { Some(*per_idea) } else { None }).unwrap_or(1)
}

pub fn writes_prompts(steps: &[Step]) -> bool {
    steps.first().is_some_and(|s| s.kind() == WRITE_PROMPTS)
}

pub fn check_steps(steps: &[Step]) -> Result<()> {
    let bad = |m: &str| Err(err("bad_workflow", m));
    let count = |kind: &str| steps.iter().filter(|s| s.kind() == kind).count();
    if count(GENERATE) != 1 {
        return bad("A workflow needs exactly one step that makes the picture.");
    }
    if count(WRITE_PROMPTS) > 1 || steps.iter().skip(1).any(|s| s.kind() == WRITE_PROMPTS) {
        return bad("Writing prompts has to be the first step.");
    }
    let g = generate_step(steps);
    if steps[..g].iter().any(|s| s.kind() != WRITE_PROMPTS) {
        return bad("Approve, enlarge and export come after the picture is made.");
    }
    if count(UPSCALE) > 1 {
        return bad("A workflow can enlarge only once.");
    }
    if count(EXPORT) > 1 || steps.iter().rev().skip(1).any(|s| s.kind() == EXPORT) {
        return bad("Export has to be the last step.");
    }
    for step in steps {
        match step {
            Step::WritePrompts { per_idea, .. } if !(1..=8).contains(per_idea) => return bad("Ask for 1 to 8 prompts for each idea."),
            Step::Generate { options, references, .. } => {
                catalog::check_options(options)?;
                check_reference_count(references.len())?;
            }
            Step::Upscale { size, when } => {
                if size != "2K" && size != "4K" {
                    return bad("A picture can be enlarged to 2K or 4K.");
                }
                catalog::picture_cost(&catalog::upscale_options(size, "", *when), 1)?;
            }
            Step::Export { folder: Some(folder), .. } if !std::path::Path::new(folder).is_absolute() => return bad("Pick the export folder again."),
            _ => {}
        }
    }
    Ok(())
}

pub fn check_reference_count(n: usize) -> Result<()> {
    if n > catalog::MAX_REFERENCES {
        return Err(err("too_many_references", format!("Google takes at most {} pictures at a time.", catalog::MAX_REFERENCES)));
    }
    Ok(())
}

/// What this step costs for one card. Writing prompts is for one idea.
pub fn step_cost(step: &Step) -> Result<i64> {
    Ok(match step {
        Step::WritePrompts { per_idea, .. } => catalog::prompts_cost(*per_idea),
        Step::Generate { options, references, .. } => catalog::picture_cost(options, references.len())?,
        Step::Upscale { size, when } => catalog::picture_cost(&catalog::upscale_options(size, "", *when), 1)?,
        _ => 0,
    })
}

/// (pictures, highest cost until the first approval, highest cost if everything is approved)
pub fn estimate(steps: &[Step], ideas: usize) -> Result<(u32, i64, i64)> {
    let pictures = ideas as i64 * per_idea(steps) as i64;
    let (mut until, mut all, mut approved) = (0, 0, false);
    for step in steps {
        let times = if step.kind() == WRITE_PROMPTS { ideas as i64 } else { pictures };
        let cost = step_cost(step)? * times;
        approved |= step.kind() == APPROVE;
        if !approved {
            until += cost;
        }
        all += cost;
    }
    Ok((pictures as u32, until, all))
}

/// What one card can still cost from this step on, when nothing goes wrong. `generate` is its own next picture.
pub fn cost_from(steps: &[Step], from: usize, generate: i64) -> i64 {
    steps.iter().skip(from).map(|s| if s.kind() == GENERATE { generate } else { step_cost(s).unwrap_or(0) }).sum()
}

/// What finishing `step` sets off before the next approval.
pub fn cost_after_approval(steps: &[Step], step: usize) -> i64 {
    steps.iter().skip(step + 1).take_while(|s| s.kind() != APPROVE).map(|s| step_cost(s).unwrap_or(0)).sum()
}

/// True when `new` lets an agent through to a paid step that `old` kept for a person.
pub fn loosens(old: &[Step], new: &[Step]) -> bool {
    let guarded = |steps: &[Step], kind: &str| steps.iter().position(|s| s.kind() == kind).is_some_and(|at| steps[..at].iter().any(|s| matches!(s, Step::Approve { person_only: true })));
    let count = |steps: &[Step]| steps.iter().filter(|s| matches!(s, Step::Approve { person_only: true })).count();
    count(new) < count(old) || [UPSCALE, EXPORT].iter().any(|k| guarded(old, k) && new.iter().any(|s| s.kind() == *k) && !guarded(new, k))
}

pub fn built_in() -> Vec<Workflow> {
    let options = |when| ImageOptions { model: catalog::DEFAULT_MODEL.into(), size: "1K".into(), shape: "16:9".into(), when };
    let workflow = |id: &str, name: &str, description: &str, steps| Workflow {
        id: id.into(),
        name: name.into(),
        description: description.into(),
        steps,
        built_in: true,
        made_by: Actor::You,
        updated_at: "2026-12-24T00:00:00Z".into(),
    };
    vec![
        workflow(
            IDEAS_TO_EXPORT,
            "Ideas to export",
            "Writes a prompt for each idea, makes the pictures, waits for your approval, then enlarges and saves them.",
            vec![
                Step::WritePrompts { instructions: String::new(), per_idea: 1 },
                Step::Generate { guardrails: vec![], options: options(When::Batch), references: vec![] },
                Step::Approve { person_only: false },
                Step::Upscale { size: "4K".into(), when: When::Batch },
                Step::Export { folder: None, name_pattern: DEFAULT_PATTERN.into() },
            ],
        ),
        workflow(
            QUICK_DRAFTS,
            "Quick drafts",
            "Makes a small picture for each idea right away, then waits for your approval.",
            vec![Step::Generate { guardrails: vec![], options: options(When::Now), references: vec![] }, Step::Approve { person_only: false }],
        ),
    ]
}

/// Names end up in titles and notifications: one line, no invisible characters, not too long.
pub fn one_line(text: &str) -> String {
    let clean = clean_line(text);
    if clean.chars().count() <= 80 {
        return clean;
    }
    format!("{}...", clean.chars().take(77).collect::<String>().trim_end())
}

/// The whole text on one line, without invisible characters.
pub fn clean_line(text: &str) -> String {
    let hidden = |c: char| matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}');
    let clean: String = text.chars().filter(|c| !hidden(*c)).map(|c| if c.is_control() { ' ' } else { c }).collect();
    clean.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A name inside a sentence of ours, so it cannot pass for part of the sentence.
pub fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "'"))
}

pub const DEFAULT_PATTERN: &str = "{number} {name}";

/// A short name from the start of a prompt or idea. "Zebra Midge: a small black fly" gives "Zebra Midge".
pub fn short_name(text: &str) -> String {
    let line = one_line(text.trim().lines().next().unwrap_or(""));
    let line = line.as_str();
    let head = line.split([':', '\u{2014}', '\u{2013}', ',']).next().unwrap_or("").split(". ").next().unwrap_or("").trim_end_matches('.').trim();
    let from = if head.is_empty() { line } else { head };
    let mut name = String::new();
    for word in from.split_whitespace().take(6) {
        if !name.is_empty() && name.chars().count() + word.chars().count() > 40 {
            break;
        }
        if !name.is_empty() {
            name.push(' ');
        }
        name.extend(word.chars().take(40));
    }
    if name.is_empty() {
        "Picture".into()
    } else {
        name
    }
}

/// "about $0.03" amounts. Limits that are whole dollars read "$5".
pub fn money(micros: i64) -> String {
    if micros > 0 && micros < 10_000 {
        return "less than $0.01".into();
    }
    if micros % 1_000_000 == 0 {
        return format!("${}", micros / 1_000_000);
    }
    format!("${:.2}", micros as f64 / 1_000_000.0)
}

pub fn count(n: usize, one: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {one}s")
    }
}

/// File names keep letters and digits of every language and lose what a disk or a person would trip over.
pub fn file_name(text: &str) -> String {
    let clean: String = text.chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { ' ' } else { c }).collect();
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let clean: String = clean.trim_matches(['.', ' ']).chars().take(80).collect();
    if clean.trim().is_empty() {
        "Picture".into()
    } else {
        clean.trim().into()
    }
}

/// `{number}`, `{name}`, `{job}` and `{date}` are filled in. The rest is kept as written.
pub fn export_name(pattern: &str, number: usize, name: &str, job: &str, date: &str) -> String {
    let pattern = if pattern.trim().is_empty() { DEFAULT_PATTERN } else { pattern };
    file_name(&pattern.replace("{number}", &format!("{number:02}")).replace("{date}", date).replace("{job}", job).replace("{name}", name))
}

/// Google has no separate field for guardrails, so they go at the end of the prompt.
pub fn with_guardrails(text: &str, guardrails: &[String]) -> String {
    let rules: Vec<&str> = guardrails.iter().map(|g| g.trim()).filter(|g| !g.is_empty()).collect();
    if rules.is_empty() {
        return text.trim().to_string();
    }
    format!("{}\n\nFollow these rules:\n- {}", text.trim(), rules.join("\n- "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn generate(when: When) -> Step {
        Step::Generate { guardrails: vec![], options: ImageOptions { model: catalog::DEFAULT_MODEL.into(), size: "1K".into(), shape: "1:1".into(), when }, references: vec![] }
    }
    fn write() -> Step {
        Step::WritePrompts { instructions: String::new(), per_idea: 2 }
    }
    fn approve(person_only: bool) -> Step {
        Step::Approve { person_only }
    }
    fn upscale() -> Step {
        Step::Upscale { size: "4K".into(), when: When::Batch }
    }
    fn export() -> Step {
        Step::Export { folder: None, name_pattern: String::new() }
    }

    #[test]
    fn the_built_in_workflows_follow_the_rules() {
        for w in built_in() {
            check_steps(&w.steps).unwrap();
        }
    }

    #[test]
    fn steps_in_the_wrong_order_are_refused() {
        let now = || generate(When::Now);
        check_steps(&[write(), now(), approve(false), upscale(), approve(true), export()]).unwrap();
        for bad in [
            vec![],
            vec![now(), now()],
            vec![now(), write()],
            vec![approve(false), now()],
            vec![now(), upscale(), upscale()],
            vec![now(), export(), approve(false)],
            vec![Step::WritePrompts { instructions: String::new(), per_idea: 9 }, now()],
            vec![now(), Step::Upscale { size: "8K".into(), when: When::Now }],
        ] {
            assert_eq!(check_steps(&bad).unwrap_err().code, "bad_workflow", "{bad:?}");
        }
    }

    #[test]
    fn an_estimate_counts_ideas_times_prompts_and_stops_at_the_first_approval() {
        let steps = [write(), generate(When::Batch), approve(false), upscale(), export()];
        let (pictures, until, all) = estimate(&steps, 12).unwrap();
        assert_eq!(pictures, 24);
        assert_eq!(until, 12 * catalog::prompts_cost(2) + 24 * 16_800);
        assert_eq!(all, until + 24 * 57_540);
    }

    #[test]
    fn a_change_that_lets_agents_past_a_person_is_noticed() {
        let old = [generate(When::Now), approve(true), upscale()];
        assert!(!loosens(&old, &old));
        assert!(loosens(&old, &[generate(When::Now), approve(false), upscale()]));
        assert!(loosens(&old, &[generate(When::Now), upscale(), approve(true)]));
        assert!(!loosens(&[generate(When::Now), approve(false)], &[generate(When::Now)]));
    }

    #[test]
    fn names_are_short_and_safe() {
        assert_eq!(short_name("Zebra Midge: a small black fly on a hook"), "Zebra Midge");
        assert_eq!(short_name("a very long prompt that goes on and on"), "a very long prompt that goes");
        assert_eq!(short_name("  "), "Picture");
        assert_eq!(file_name("../a/b: c?"), "a b c");
        assert_eq!(export_name("{number} {name}", 3, "Zebra Midge", "Flies", "2026-12-24"), "03 Zebra Midge");
        assert_eq!(money(1_780_000), "$1.78");
        assert_eq!(money(5_000_000), "$5");
    }

    #[test]
    fn guardrails_go_after_the_prompt() {
        assert_eq!(with_guardrails("A fly ", &["no text".into(), " ".into()]), "A fly\n\nFollow these rules:\n- no text");
        assert_eq!(with_guardrails("A fly", &[]), "A fly");
    }

    #[test]
    fn names_are_one_short_line_of_visible_text() {
        assert_eq!(one_line(" Zebra\n\nMidge\t\u{202e}fly "), "Zebra Midge fly");
        assert_eq!(one_line(&"a".repeat(500)).chars().count(), 80);
        assert_eq!(quoted("a \" b"), "\"a ' b\"");
    }
}
