//! What an agent wants to do to a workflow, in words a person can say yes or no to. Every field is covered: a change
//! that is not listed would get a yes nobody gave.

use super::rules::{clean_line, count, quoted, EXPORT, GENERATE, UPSCALE, WRITE_PROMPTS};
use super::types::*;
use super::catalog;

fn sent(when: When) -> &'static str {
    match when {
        When::Now => "right away",
        When::Batch => "in a batch",
    }
}

fn approver(person_only: bool) -> &'static str {
    if person_only {
        "only a person"
    } else {
        "a person or an agent"
    }
}

/// Someone else's words, on one line and in full: what is left out would get a yes nobody gave.
fn words(text: &str) -> String {
    quoted(&clean_line(text))
}

/// Two long texts, from shortly before the first difference to shortly after the last one.
fn differences(a: &str, b: &str) -> (String, String) {
    const LONG: usize = 300;
    const AROUND: usize = 40;
    let (a, b): (Vec<char>, Vec<char>) = (clean_line(a).chars().collect(), clean_line(b).chars().collect());
    if a.len().max(b.len()) <= LONG {
        return (quoted(&a.iter().collect::<String>()), quoted(&b.iter().collect::<String>()));
    }
    let same_start = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let most_end = a.len().min(b.len()) - same_start;
    let same_end = a.iter().rev().zip(b.iter().rev()).take(most_end).take_while(|(x, y)| x == y).count();
    let part = |t: &[char]| {
        let (from, to) = (same_start.saturating_sub(AROUND), (t.len() - same_end + AROUND).min(t.len()));
        let dots = |cut: bool| if cut { "..." } else { "" };
        quoted(&format!("{}{}{}", dots(from > 0), t[from..to].iter().collect::<String>(), dots(to < t.len())))
    };
    (part(&a), part(&b))
}

/// Who approves after the step of this kind, in order.
fn approvals(steps: &[Step], after: &str) -> Vec<&'static str> {
    let at = steps.iter().position(|s| s.kind() == after).map_or(steps.len(), |i| i + 1);
    steps[at..].iter().map_while(|s| if let Step::Approve { person_only } = s { Some(approver(*person_only)) } else { None }).collect()
}

/// The workflow's steps in one line.
pub fn steps(steps: &[Step]) -> String {
    let one = |s: &Step| match s {
        Step::WritePrompts { per_idea, .. } => format!("write {} for each idea", count(*per_idea as usize, "prompt")),
        Step::Generate { options: o, .. } => format!("make the picture ({}, {}, {})", catalog::model_name(&o.model), o.size, sent(o.when)),
        Step::Approve { person_only } => format!("wait for approval by {}", approver(*person_only)),
        Step::Upscale { size, when } => format!("enlarge to {size} ({})", sent(*when)),
        Step::Export { .. } => "export".into(),
    };
    steps.iter().map(one).collect::<Vec<_>>().join(", ")
}

/// One change on each line. Approvals first, then what changes the price, then guardrails, then the rest.
pub fn list(old: &Workflow, new: &Workflow) -> String {
    let find = |w: &Workflow, kind: &str| w.steps.iter().find(|s| s.kind() == kind).cloned();
    let (mut lines, mut rest) = (vec![], vec![]);
    let from_to = |what: &str, a: &str, b: &str| format!("{what}: from {a} to {b}");

    for (kind, place) in [(GENERATE, "after the picture is made"), (UPSCALE, "after enlarging")] {
        let (a, b) = (approvals(&old.steps, kind), approvals(&new.steps, kind));
        if a == b {
            continue;
        }
        lines.push(match (a.is_empty(), b.is_empty()) {
            (_, true) => format!("Removes the approval {place}"),
            (true, _) => format!("Adds an approval {place}, by {}", b.join(", then ")),
            _ => from_to(&format!("Who approves {place}"), &a.join(", then "), &b.join(", then ")),
        });
    }

    let (mut added, mut removed) = (vec![], vec![]);
    let mut reordered = false;
    if let (Some(Step::Generate { guardrails: g1, options: o1, references: r1 }), Some(Step::Generate { guardrails: g2, options: o2, references: r2 })) = (find(old, GENERATE), find(new, GENERATE)) {
        if o1.model != o2.model {
            lines.push(from_to("Model", &catalog::model_name(&o1.model), &catalog::model_name(&o2.model)));
        }
        if o1.size != o2.size {
            lines.push(from_to("Size", &o1.size, &o2.size));
        }
        if o1.when != o2.when {
            lines.push(from_to("Sent to Google", sent(o1.when), sent(o2.when)));
        }
        if r1.len() != r2.len() {
            lines.push(from_to("Reference pictures", &r1.len().to_string(), &r2.len().to_string()));
        } else if r1 != r2 {
            lines.push("Uses other reference pictures".into());
        }
        if o1.shape != o2.shape {
            rest.push(from_to("Shape", &o1.shape, &o2.shape));
        }
        added = g2.iter().filter(|g| !g1.contains(g)).map(|g| format!("Adds the guardrail {}", words(g))).collect();
        removed = g1.iter().filter(|g| !g2.contains(g)).map(|g| format!("Removes the guardrail {}", words(g))).collect();
        reordered = g1 != g2 && added.is_empty() && removed.is_empty();
    }
    match (find(old, WRITE_PROMPTS), find(new, WRITE_PROMPTS)) {
        (None, Some(Step::WritePrompts { instructions, per_idea })) => {
            let how = if instructions.trim().is_empty() { String::new() } else { format!(", told: {}", words(&instructions)) };
            lines.push(format!("Adds writing {} for each idea{how}", count(per_idea as usize, "prompt")));
        }
        (Some(_), None) => lines.push("Removes writing prompts".into()),
        (Some(Step::WritePrompts { instructions: i1, per_idea: n1 }), Some(Step::WritePrompts { instructions: i2, per_idea: n2 })) => {
            if n1 != n2 {
                lines.push(from_to("Prompts for each idea", &n1.to_string(), &n2.to_string()));
            }
            if i1 != i2 {
                let (a, b) = differences(&i1, &i2);
                rest.push(from_to("How prompts are written", &a, &b));
            }
        }
        _ => {}
    }
    match (find(old, UPSCALE), find(new, UPSCALE)) {
        (None, Some(Step::Upscale { size, when })) => lines.push(format!("Adds enlarging to {size}, {}", sent(when))),
        (Some(_), None) => lines.push("Removes enlarging".into()),
        (Some(Step::Upscale { size: s1, when: w1 }), Some(Step::Upscale { size: s2, when: w2 })) => {
            if s1 != s2 {
                lines.push(from_to("Enlarging", &s1, &s2));
            }
            if w1 != w2 {
                lines.push(from_to("Enlarging is sent to Google", sent(w1), sent(w2)));
            }
        }
        _ => {}
    }

    // Guardrails.
    lines.append(&mut removed);
    lines.append(&mut added);
    if reordered {
        lines.push("Changes the order of the guardrails".into());
    }

    if old.name != new.name {
        lines.push(from_to("Name", &words(&old.name), &words(&new.name)));
    }
    if old.description != new.description {
        let (a, b) = differences(&old.description, &new.description);
        lines.push(from_to("Description", &a, &b));
    }
    lines.append(&mut rest);
    let folder = |f: &Option<String>| f.as_deref().map_or("the usual folder".to_string(), words);
    match (find(old, EXPORT), find(new, EXPORT)) {
        (None, Some(Step::Export { folder: f, name_pattern })) => lines.push(format!("Adds exporting to {}, named {}", folder(&f), words(&name_pattern))),
        (Some(_), None) => lines.push("Removes exporting".into()),
        (Some(Step::Export { folder: f1, name_pattern: n1 }), Some(Step::Export { folder: f2, name_pattern: n2 })) => {
            if f1 != f2 {
                lines.push(from_to("Export folder", &folder(&f1), &folder(&f2)));
            }
            if n1 != n2 {
                lines.push(from_to("File name", &words(&n1), &words(&n2)));
            }
        }
        _ => {}
    }
    if lines.is_empty() {
        lines.push("Nothing changes".into());
    }
    lines.join("\n")
}
