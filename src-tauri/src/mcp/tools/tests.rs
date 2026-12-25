use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::extract::State;
use axum::http::Uri;
use axum::response::IntoResponse;
use axum::Json;

use super::*;

fn tool(name: &str) -> &'static Tool {
    TOOLS.iter().find(|t| t.name == name).unwrap()
}

fn args(name: &str, v: Value) -> Result<Args, String> {
    Args::check(tool(name), v)
}

fn why(name: &str, v: Value) -> String {
    args(name, v).err().expect("should be refused")
}

#[test]
fn every_tool_of_the_plan_is_there_once() {
    let names: Vec<&str> = list().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        [
            "get_status", "get_guide", "list_requests", "list_models", "generate_image", "list_workflows", "save_workflow", "estimate_job", "start_job",
            "list_jobs", "get_job", "get_card", "decide_cards", "retry_cards", "fix_card", "list_feedback", "add_note", "send_batch", "list_batches",
            "cancel_job"
        ]
    );
}

#[test]
fn inputs_are_flat_and_closed() {
    for t in list() {
        assert_eq!(t["inputSchema"]["additionalProperties"], false);
        for (_, p) in t["inputSchema"]["properties"].as_object().unwrap() {
            assert_ne!(p["type"], "object");
            assert!(p["description"].as_str().unwrap().len() > 3);
            if p["type"] == "array" {
                assert_eq!(p["items"]["type"], "string");
            }
        }
    }
}

#[test]
fn everything_that_spends_and_every_decision_needs_a_call_id() {
    for t in TOOLS.iter().filter(|t| t.kind == Kind::Spends) {
        assert!(t.fields.iter().any(|f| f.name == "call_id" && f.needed), "{}", t.name);
    }
    for name in ["generate_image", "start_job", "retry_cards", "fix_card", "send_batch", "decide_cards"] {
        assert!(tool(name).kind == Kind::Spends, "{name}");
    }
    assert!(why("save_workflow", json!({"name": "a"})).contains("needs call_id"));
}

#[test]
fn hints_are_honest() {
    for t in list() {
        let name = t["name"].as_str().unwrap();
        let reads = name.starts_with("get_") || name.starts_with("list_") || name == "estimate_job";
        assert_eq!(t["annotations"]["readOnlyHint"], reads, "{name}");
    }
    let hint = |n: &str| list().iter().find(|t| t["name"] == n).unwrap()["annotations"]["destructiveHint"].clone();
    assert_eq!(hint("cancel_job"), true);
    assert_eq!(hint("save_workflow"), true);
    assert_eq!(hint("get_card"), false);
}

#[test]
fn words_are_plain() {
    let all = format!("{}{}{}", serde_json::to_string(list()).unwrap(), INSTRUCTIONS, SKILL);
    for bad in ['\u{2014}', '\u{2013}', '!'] {
        assert!(!all.contains(bad), "{bad}");
    }
}

#[test]
fn the_first_part_of_the_instructions_stands_alone() {
    let first: String = INSTRUCTIONS.chars().take(512).collect();
    assert!(first.contains("get_status") && first.contains("call_id") && first.contains("estimate_job"), "{first}");
}

#[test]
fn the_guide_is_the_skill_without_its_header() {
    assert!(SKILL.starts_with("---\nname: nana-studio\ndescription: "));
    assert!(guide().starts_with("# Nana Studio"));
    let description = SKILL.lines().nth(2).unwrap();
    assert!(description.len() < 1024);
}

#[test]
fn wrong_arguments_are_explained_and_nothing_is_sent() {
    let ok = json!({"call_id": "a", "prompt": "a cat"});
    assert!(args("generate_image", ok).is_ok());
    assert!(why("generate_image", json!({"prompt": "a cat"})).contains("needs call_id"));
    assert!(why("generate_image", json!({"call_id": "a", "prompt": "  "})).contains("cannot be empty"));
    assert!(why("generate_image", json!({"call_id": "a", "prompt": "a", "size": "8K"})).contains("one of: 1K, 2K, 4K"));
    assert!(why("generate_image", json!({"call_id": "a", "prompt": "a", "references": "x"})).contains("a list of texts"));
    assert!(why("generate_image", json!({"call_id": "a", "prompt": "a", "colour": "x"})).contains("has no field called"));
    assert!(why("get_status", json!({"x": 1})).contains("takes no fields"));
    assert!(why("get_status", json!([])).contains("must be an object"));
}

#[test]
fn an_agent_cannot_choose_the_folder() {
    let said = why("save_workflow", json!({"name": "a", "export": true, "folder": "/tmp"}));
    assert!(said.contains("cannot choose where pictures are saved"), "{said}");
}

#[test]
fn empty_fields_an_agent_did_not_mean_are_ignored() {
    assert!(args("get_card", json!({"card_id": "c", "version_id": null})).unwrap().text("version_id").is_none());
}

fn options_1k() -> ImageOptions {
    ImageOptions { model: "m".into(), size: "1K".into(), shape: "1:1".into(), when: When::Batch }
}

fn first_steps() -> Vec<Step> {
    vec![Step::Generate { guardrails: vec!["No text".into()], options: options_1k(), references: vec!["r".into()] }]
}

#[test]
fn a_new_workflow_gets_its_steps_in_order() {
    let a = args(
        "save_workflow",
        json!({"call_id": "a", "name": "a", "prompt_instructions": "Moody", "prompts_per_idea": 2, "approve": "yes", "upscale": "4K", "export": true, "size": "2K"}),
    )
    .unwrap();
    let mut o = options_1k();
    o.size = "2K".into();
    assert_eq!(
        steps(&a, first_steps()).unwrap(),
        [
            Step::WritePrompts { instructions: "Moody".into(), per_idea: 2 },
            Step::Generate { guardrails: vec!["No text".into()], options: o, references: vec!["r".into()] },
            Step::Approve { person_only: false },
            Step::Upscale { size: "4K".into(), when: When::Batch },
            Step::Export { folder: None, name_pattern: "{number} {name}".into() },
        ]
    );
}

#[test]
fn a_change_leaves_the_rest_alone() {
    let mut old = first_steps();
    old.push(Step::Approve { person_only: true });
    old.push(Step::Export { folder: Some("/Users/me/Pictures/Mine".into()), name_pattern: "x".into() });
    let a = args("save_workflow", json!({"call_id": "a", "workflow_id": "w", "guardrails": []})).unwrap();
    let new = steps(&a, old.clone()).unwrap();
    assert_eq!(new[1..], old[1..]);
    assert!(matches!(&new[0], Step::Generate { guardrails, .. } if guardrails.is_empty()));
}

#[test]
fn an_approval_kept_for_people_cannot_be_loosened() {
    let mut old = first_steps();
    old.push(Step::Approve { person_only: true });
    for how in ["yes", "no"] {
        let a = args("save_workflow", json!({"call_id": "a", "workflow_id": "w", "approve": how})).unwrap();
        assert_eq!(steps(&a, old.clone()).unwrap_err().code, "person_only");
    }
}

#[test]
fn a_preview_is_small_enough_for_every_agent() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("big.png");
    // Noise is the hardest thing to make small.
    let mut seed = 7u32;
    let noisy = image::RgbImage::from_fn(2000, 1200, |_, _| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        image::Rgb([(seed >> 24) as u8, (seed >> 16) as u8, (seed >> 8) as u8])
    });
    noisy.save(&path).unwrap();
    let jpeg = preview(&[None, Some(path.to_string_lossy().into())]).unwrap();
    assert!(jpeg.len() <= PREVIEW_BYTES, "{}", jpeg.len());
    let back = image::load_from_memory_with_format(&jpeg, image::ImageFormat::Jpeg).unwrap();
    assert!(back.width().max(back.height()) <= PREVIEW_SIDE);
    assert!(preview(&[None, Some("/nowhere/x.png".into())]).is_none());
}

/// The real engine on a Google that never answers, so pictures stay on their way.
fn engine(dir: &std::path::Path) -> Engine {
    Engine::for_tests(dir, "http://127.0.0.1:9")
}

fn change(e: &Engine, f: impl FnOnce(&mut crate::engine::Settings)) {
    let mut s = e.settings().unwrap();
    f(&mut s);
    e.save_settings(s).unwrap();
}

async fn say(e: &Engine, name: &str, args: Value) -> (bool, String) {
    let r = call(e, super::super::agents::find("codex").unwrap(), name, args).await;
    (r.is_error, r.content[0]["text"].as_str().unwrap().to_string())
}

fn files_under(dir: &std::path::Path) -> usize {
    let mut n = 0;
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        n += if f.path().is_dir() { files_under(&f.path()) } else { 1 };
    }
    n
}

#[tokio::test]
async fn references_are_not_made_before_it_is_allowed() {
    let dir = tempfile::tempdir().unwrap();
    let e = engine(dir.path());
    let before = files_under(dir.path());
    let ask = |n: usize| json!({"call_id": "a", "prompt": "a cat", "reference_versions": vec!["nothing-like-this"; n]});
    // The engine is only asked for the version when nothing else is in the way.
    assert!(say(&e, "generate_image", ask(14)).await.1.contains("not"));
    let (error, many) = say(&e, "generate_image", ask(15)).await;
    assert!(error && many.contains("at most 14"), "{many}");
    change(&e, |s| s.permissions.make = Permission::Never);
    let (error, never) = say(&e, "generate_image", ask(1)).await;
    assert!(error && never.contains("does not let agents make pictures"), "{never}");
    assert_eq!(files_under(dir.path()), before);
}

/// A Google that draws a small square, or blocks the prompt when it says BLOCK. Batches stay on their way.
#[derive(Default)]
struct Google {
    url: String,
    /// Every picture asked for on its own: the text, and how many pictures came along.
    live: Mutex<Vec<(String, usize)>>,
    batches: AtomicUsize,
}

async fn google() -> Arc<Google> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let google = Arc::new(Google { url: format!("http://{}", listener.local_addr().unwrap()), ..Default::default() });
    let answer = |State(g): State<Arc<Google>>, uri: Uri, body: Bytes| async move {
        let path = uri.path();
        if path.starts_with("/upload/") {
            return ([("x-goog-upload-url", format!("{}/put", g.url))], Json(json!({}))).into_response();
        }
        Json(if path == "/put" {
            json!({"file": {"name": "files/u1"}})
        } else if path.ends_with(":batchGenerateContent") {
            g.batches.fetch_add(1, SeqCst);
            json!({"name": "batches/b1", "metadata": {"state": "BATCH_STATE_PENDING"}})
        } else if path.ends_with(":generateContent") {
            let body: Value = serde_json::from_slice(&body).unwrap();
            let parts = body["contents"][0]["parts"].as_array().unwrap().clone();
            let text: String = parts.iter().filter_map(|p| p["text"].as_str()).collect();
            let blocked = text.contains("BLOCK");
            g.live.lock().unwrap().push((text, parts.iter().filter(|p| p.get("text").is_none()).count()));
            if blocked {
                json!({"promptFeedback": {"blockReason": "SAFETY"}})
            } else {
                let data = base64::engine::general_purpose::STANDARD.encode(png(9));
                json!({"candidates": [{"content": {"parts": [{"inlineData": {"mimeType": "image/png", "data": data}}]}, "finishReason": "STOP"}]})
            }
        } else {
            json!({"name": "batches/b1", "metadata": {"state": "BATCH_STATE_RUNNING"}})
        })
        .into_response()
    };
    let app = axum::Router::new().fallback(answer).with_state(google.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    google
}

fn png(shade: u8) -> Vec<u8> {
    let mut out = std::io::Cursor::new(vec![]);
    image::RgbImage::from_pixel(32, 32, image::Rgb([shade, 90, 90])).write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// The engine at work on that Google.
fn working(dir: &std::path::Path, google: &Google) -> Engine {
    let e = Engine::for_tests(dir, &google.url);
    let runs = e.clone();
    tokio::spawn(async move { runs.run().await });
    e
}

async fn until(what: &str, done: impl Fn() -> bool) {
    for _ in 0..500 {
        if done() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("waited too long for {what}");
}

/// The id after "Card ", "Job " and so on.
fn id_in(text: &str, what: &str) -> String {
    let at = text.find(&format!("{what} ")).unwrap_or_else(|| panic!("no {what} in: {text}")) + what.len() + 1;
    text[at..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect()
}

/// A call that has to work.
async fn ok(e: &Engine, name: &str, args: Value) -> String {
    let (error, text) = say(e, name, args).await;
    assert!(!error, "{name}: {text}");
    text
}

fn versions(e: &Engine, card: &str) -> usize {
    e.get_card(card).unwrap().versions.len()
}

async fn ready(e: &Engine, card: &str, n: usize) {
    until("the picture", || {
        let c = e.get_card(card).unwrap();
        c.versions.len() == n && c.versions.iter().all(|v| v.path.is_some()) && c.state != CardState::Working
    })
    .await;
}

/// A workflow that makes a picture and waits for a decision.
fn approving(e: &Engine, when: When) -> Workflow {
    let s = e.settings().unwrap();
    let generate = Step::Generate { guardrails: vec![], options: ImageOptions { when, size: "1K".into(), ..s.defaults }, references: vec![] };
    let w = Workflow { id: String::new(), name: "Secret".into(), description: "Secret".into(), steps: vec![generate, Step::Approve { person_only: false }], built_in: false, made_by: Actor::You, updated_at: String::new() };
    let Outcome::Done { value } = e.save_workflow(&Actor::You, w).unwrap() else { panic!() };
    value
}

fn job(e: &Engine, w: &Workflow, ideas: &[&str], start: bool) -> Job {
    let request = StartRequest { name: Some("Secret".into()), workflow_id: w.id.clone(), ideas: ideas.iter().map(|i| i.to_string()).collect(), when: None, model: None, start };
    let Outcome::Done { value } = e.start_job(&Actor::You, None, request).unwrap() else { panic!() };
    value
}

#[tokio::test]
async fn an_agent_that_may_not_look_gets_ids_and_states_only() {
    let (dir, g) = (tempfile::tempdir().unwrap(), google().await);
    let e = working(dir.path(), &g);
    // Everything the person has is called Secret.
    let (now, batch) = (approving(&e, When::Now), approving(&e, When::Batch));
    let made = job(&e, &now, &["Secret 1", "Secret 2", "Secret 3", "Secret 4", "Secret 5", "Secret 6"], true);
    let cards: Vec<String> = made.cards.iter().map(|c| c.id.clone()).collect();
    for c in &cards {
        ready(&e, c, 1).await;
    }
    // From here on nothing moves by itself.
    e.set_paused(true).unwrap();
    change(&e, |s| s.permissions.look = Permission::Never);

    for t in TOOLS.iter().filter(|t| t.kind == Kind::Reads && !matches!(t.name, "get_status" | "get_guide")) {
        let args: Map<String, Value> = t.fields.iter().filter(|f| f.needed).map(|f| (f.name.into(), if matches!(f.shape, Shape::Texts) { json!([cards[0]]) } else { json!(cards[0]) })).collect();
        let (error, text) = say(&e, t.name, Value::Object(args)).await;
        assert!(error && text.contains("has not let agents look"), "{}: {text}", t.name);
    }
    for (n, allow) in [Permission::Ask, Permission::Allow].into_iter().enumerate() {
        change(&e, |s| (s.permissions.approve, s.permissions.edit_workflow, s.permissions.start, s.permissions.make) = (allow, allow, allow, allow));
        let (todo, waiting) = (job(&e, &now, &["Secret 7"], false), job(&e, &batch, &["Secret 8"], true));
        let id = |n: &str| format!("{n}-{allow:?}");
        for (name, args) in [
            ("get_status", json!({})),
            ("decide_cards", json!({"call_id": id("a"), "card_ids": [cards[n * 3]], "decision": "approve", "reason": "x"})),
            ("retry_cards", json!({"call_id": id("b"), "card_ids": [cards[n * 3 + 1]]})),
            ("fix_card", json!({"call_id": id("c"), "card_id": cards[n * 3 + 2], "change": "darker"})),
            ("send_batch", json!({"call_id": id("d"), "job_id": waiting.id})),
            ("save_workflow", json!({"call_id": id("e"), "workflow_id": now.id, "description": id("x")})),
            ("start_job", json!({"call_id": id("f"), "job_id": todo.id})),
            ("cancel_job", json!({"job_id": waiting.id})),
            ("generate_image", json!({"call_id": id("g"), "prompt": "a loud cat"})),
        ] {
            let text = ok(&e, name, args).await;
            assert!(!text.contains("Secret") && !text.contains("loud cat"), "{name}: {text}");
            // Stopping someone else's job always needs a person.
            let asks = allow == Permission::Ask || name == "cancel_job";
            assert!(name == "get_status" || text.contains("Waiting for a person") == asks, "{name}, {allow:?}: {text}");
        }
        // Refused, and still without a name.
        for (name, args) in [
            ("add_note", json!({"card_id": cards[0], "text": "hello"})),
            ("decide_cards", json!({"call_id": id("h"), "card_ids": [todo.cards[0].id], "decision": "restore", "reason": "x"})),
        ] {
            let (error, text) = say(&e, name, args).await;
            assert!(error && !text.contains("Secret"), "{name}: {text}");
        }
    }
}

#[tokio::test]
async fn a_blocked_picture_is_not_named_to_an_agent_that_may_not_look() {
    let (dir, g) = (tempfile::tempdir().unwrap(), google().await);
    let e = working(dir.path(), &g);
    let j = job(&e, &approving(&e, When::Now), &["Secret BLOCK"], true);
    let card = j.cards[0].id.clone();
    until("the block", || e.get_card(&card).unwrap().state == CardState::Failed).await;
    let again = |id: &str| json!({"call_id": id, "card_ids": [card]});
    let (error, named) = say(&e, "retry_cards", again("a")).await;
    assert!(error && named.contains("Secret"), "{named}");
    change(&e, |s| s.permissions.look = Permission::Never);
    let (error, text) = say(&e, "retry_cards", again("b")).await;
    assert!(error && !text.contains("Secret") && text.contains("changed prompt"), "{text}");
}

/// Every place in the engine and the tools that makes an error: its code, and the source that writes the sentence.
fn every_error() -> Vec<(String, String)> {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files: Vec<_> = std::fs::read_dir(src.join("engine")).unwrap().map(|f| f.unwrap().path()).filter(|f| !f.ends_with("tests.rs")).collect();
    files.push(src.join("mcp/tools.rs"));
    let mut all = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(&file).unwrap();
        for start in ["err(\"", "plain(\"", "code: \""] {
            for rest in text.split(start).skip(1) {
                let (code, rest) = rest.split_once('"').unwrap();
                all.push((code.to_string(), rest.split(';').next().unwrap().split("\n}").next().unwrap().to_string()));
            }
        }
    }
    all
}

#[test]
fn sentences_that_name_a_picture_lose_the_name() {
    let all = every_error();
    assert!(all.len() > 60 && all.iter().any(|(c, _)| c == "blocked") && all.iter().any(|(c, _)| c == "not_done"), "the source is written differently now: {}", all.len());
    for (code, sentence) in &all {
        let code: &'static str = code.clone().leak();
        if SAFE.contains(&code) {
            for from_the_app in ["quoted(", ".name", ".error", ".prompt", ".idea"] {
                assert!(!sentence.contains(from_the_app), "{code} is on the safe list and holds {from_the_app}: {sentence}");
            }
        } else {
            let said = without_names(&plain(code, "Secret bird is not waiting."));
            assert!(!said.contains("Secret") && !said.is_empty(), "{code}");
        }
    }
    for code in SAFE {
        assert!(all.iter().any(|(c, _)| c == code), "{code} is on the safe list and nothing uses it");
    }
    assert!(!without_names(&plain("a_code_from_next_year", "Secret bird")).contains("Secret"));
}

#[tokio::test]
async fn a_change_keeps_the_cards_own_references() {
    let (dir, g) = (tempfile::tempdir().unwrap(), google().await);
    let e = working(dir.path(), &g);
    let paths: Vec<String> = (0..13)
        .map(|n| {
            let p = dir.path().join(format!("{n}.png"));
            std::fs::write(&p, png(n)).unwrap();
            p.to_string_lossy().into()
        })
        .collect();
    let own: Vec<String> = e.add_references(&paths).unwrap().into_iter().map(|r| r.id).collect();
    let kept = |card: &str| e.get_card(card).unwrap().references.into_iter().map(|r| r.id).collect::<Vec<_>>();
    let came_along = || g.live.lock().unwrap().last().unwrap().1;

    let card = id_in(&ok(&e, "generate_image", json!({"call_id": "a", "prompt": "a cat", "references": own[..2]})).await, "Card");
    ready(&e, &card, 1).await;
    ok(&e, "fix_card", json!({"call_id": "b", "card_id": card, "change": "darker"})).await;
    ready(&e, &card, 2).await;
    assert_eq!((kept(&card), came_along()), (own[..2].to_vec(), 3), "both, and the picture itself");
    ok(&e, "retry_cards", json!({"call_id": "c", "card_ids": [card]})).await;
    ready(&e, &card, 3).await;
    assert_eq!((kept(&card), came_along()), (own[..2].to_vec(), 3), "still there when it is tried again");
    // A picture from the app is added to them.
    let version = e.get_card(&card).unwrap().versions[0].id.clone();
    ok(&e, "fix_card", json!({"call_id": "d", "card_id": card, "change": "darker", "reference_versions": [version]})).await;
    ready(&e, &card, 4).await;
    assert_eq!((kept(&card).len(), came_along()), (3, 4));
    ok(&e, "fix_card", json!({"call_id": "e", "card_id": card, "change": "darker", "references": []})).await;
    ready(&e, &card, 5).await;
    assert_eq!((kept(&card).len(), came_along()), (0, 1), "an empty list means none");

    // 13 and the picture itself are 14. One more is too many.
    let card = id_in(&ok(&e, "generate_image", json!({"call_id": "f", "prompt": "a cat", "references": own})).await, "Card");
    ready(&e, &card, 1).await;
    let version = e.get_card(&card).unwrap().current.unwrap();
    let (error, text) = say(&e, "fix_card", json!({"call_id": "g", "card_id": card, "change": "darker", "reference_versions": [version]})).await;
    assert!(error && text.contains("at most 14"), "{text}");
    ok(&e, "fix_card", json!({"call_id": "h", "card_id": card, "change": "darker"})).await;
    ready(&e, &card, 2).await;
    assert_eq!(came_along(), 14);
}

#[tokio::test]
async fn an_honest_repeat_gets_the_first_answer_after_a_default_changed() {
    let (dir, g) = (tempfile::tempdir().unwrap(), google().await);
    let e = working(dir.path(), &g);
    let picture = json!({"call_id": "a", "prompt": "a cat"});
    let workflow = json!({"call_id": "b", "name": "Mine", "approve": "yes"});
    let card = id_in(&ok(&e, "generate_image", picture.clone()).await, "Card");
    let saved = id_in(&ok(&e, "save_workflow", workflow.clone()).await, "Workflow");
    ready(&e, &card, 1).await;
    let fix = json!({"call_id": "c", "card_id": card, "change": "darker"});
    ok(&e, "fix_card", fix.clone()).await;
    ready(&e, &card, 2).await;

    change(&e, |s| {
        s.defaults.size = "2K".into();
        s.default_guardrails = vec!["No text".into()];
    });
    // The card's own settings are what a change is filled in from.
    ok(&e, "fix_card", json!({"call_id": "d", "card_id": card, "change": "lighter", "size": "2K"})).await;
    ready(&e, &card, 3).await;
    let (workflows, live) = (e.snapshot().unwrap().workflows.len(), g.live.lock().unwrap().len());

    assert_eq!(id_in(&ok(&e, "generate_image", picture).await, "Card"), card);
    assert_eq!(id_in(&ok(&e, "save_workflow", workflow).await, "Workflow"), saved);
    assert_eq!(id_in(&ok(&e, "fix_card", fix).await, "Card"), card);
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    let s = e.snapshot().unwrap();
    assert_eq!((s.jobs.len(), s.workflows.len(), versions(&e, &card), g.live.lock().unwrap().len()), (1, workflows, 3, live), "nothing was bought twice");

    // Something else under the same id is refused.
    for (name, args) in [
        ("generate_image", json!({"call_id": "a", "prompt": "a dog"})),
        ("save_workflow", json!({"call_id": "b", "name": "Other", "approve": "yes"})),
        ("fix_card", json!({"call_id": "c", "card_id": card, "change": "lighter"})),
    ] {
        let (error, text) = say(&e, name, args).await;
        assert!(error && text.contains("already used"), "{name}: {text}");
    }
}

#[tokio::test]
async fn a_built_in_workflow_is_not_changed_and_the_way_on_is_said() {
    let dir = tempfile::tempdir().unwrap();
    let e = engine(dir.path());
    let built_in = e.snapshot().unwrap().workflows.iter().find(|w| w.built_in).unwrap().id.clone();
    let (error, text) = say(&e, "save_workflow", json!({"call_id": "a", "workflow_id": built_in, "name": "x"})).await;
    assert!(error && text.contains("Leave out workflow_id") && !text.to_lowercase().contains("duplicate"), "{text}");
    assert!(!SKILL.to_lowercase().contains("duplicate"));
}

#[tokio::test]
async fn status_is_honest_about_looking() {
    let dir = tempfile::tempdir().unwrap();
    let e = engine(dir.path());
    for (look, says) in [(Permission::Allow, "allowed"), (Permission::Ask, "not allowed"), (Permission::Never, "not allowed")] {
        change(&e, |s| s.permissions.look = look);
        let text = ok(&e, "get_status", json!({})).await;
        assert!(text.contains(&format!("Look at pictures and jobs: {says}.")), "{look:?}: {text}");
    }
}

#[tokio::test]
async fn what_is_left_today_is_without_what_running_jobs_may_still_cost() {
    let dir = tempfile::tempdir().unwrap();
    let e = engine(dir.path());
    change(&e, |s| (s.limits.agents_day, s.limits.everyone_day, s.limits.agent_start, s.permissions.start) = (5.0, 100.0, 5.0, Permission::Allow));
    assert!(ok(&e, "get_status", json!({})).await.contains("Left for agents today: about $5.00."));
    let w = approving(&e, When::Now);
    e.set_paused(true).unwrap();
    ok(&e, "start_job", json!({"call_id": "a", "workflow_id": w.id, "ideas": vec!["a cat"; 30]})).await;
    // Nothing has been spent, because everything is paused.
    let s = e.snapshot().unwrap();
    assert_eq!(s.spend.agents_today, 0.0);
    let promised = s.jobs[0].cost_max;
    assert!(promised > 0.5);
    let text = ok(&e, "get_status", json!({})).await;
    assert!(text.contains(&format!("Left for agents today: about ${:.2}.", 5.0 - promised)), "{text}");
}

#[tokio::test]
async fn a_cancelled_job_is_not_said_to_be_started() {
    let dir = tempfile::tempdir().unwrap();
    let e = engine(dir.path());
    change(&e, |s| s.permissions.start = Permission::Allow);
    let todo = job(&e, &approving(&e, When::Now), &["a cat"], false);
    let begin = json!({"call_id": "a", "job_id": todo.id});
    let text = ok(&e, "start_job", begin.clone()).await;
    assert!(text.contains("The job is started.") && text.contains(&todo.id), "{text}");
    e.cancel_job(&Actor::You, &todo.id).unwrap();
    let text = ok(&e, "start_job", begin).await;
    assert!(text.contains("This job was cancelled") && !text.contains("is started"), "{text}");
}

#[tokio::test]
async fn a_batch_is_never_sent_as_now() {
    let (dir, g) = (tempfile::tempdir().unwrap(), google().await);
    let e = working(dir.path(), &g);
    change(&e, |s| s.permissions.start = Permission::Allow);
    let text = ok(&e, "generate_image", json!({"call_id": "a", "prompt": "a cat", "when": "batch"})).await;
    assert!(text.contains("up to 24 hours"), "{text}");
    until("the first batch", || g.batches.load(SeqCst) == 1).await;
    let w = approving(&e, When::Now);
    let text = ok(&e, "start_job", json!({"call_id": "b", "workflow_id": w.id, "ideas": ["a dog"], "when": "batch"})).await;
    assert!(text.contains("up to 24 hours"), "{text}");
    until("the second batch", || g.batches.load(SeqCst) == 2).await;
    // A picture that exists, changed in a batch.
    let card = id_in(&ok(&e, "generate_image", json!({"call_id": "c", "prompt": "a bird", "when": "now"})).await, "Card");
    ready(&e, &card, 1).await;
    ok(&e, "fix_card", json!({"call_id": "d", "card_id": card, "change": "darker", "when": "batch"})).await;
    until("the third batch", || g.batches.load(SeqCst) == 3).await;
    assert_eq!(g.live.lock().unwrap().len(), 1, "only the one that was asked for now");
}

#[tokio::test]
async fn an_agent_cannot_read_the_request_of_another() {
    let dir = tempfile::tempdir().unwrap();
    let e = engine(dir.path());
    change(&e, |s| s.permissions.make = Permission::Ask);
    let request = id_in(&ok(&e, "generate_image", json!({"call_id": "a", "prompt": "a quiet cat"})).await, "Request:");
    let ask = json!({"request_id": request});
    let mine = ok(&e, "list_requests", ask.clone()).await;
    assert!(mine.contains("Codex wants to make this picture"), "{mine}");
    let cursor = super::super::agents::find("cursor").unwrap();
    for args in [ask, json!({})] {
        let r = call(&e, cursor, "list_requests", args.clone()).await;
        let text = r.content[0]["text"].as_str().unwrap();
        assert!(!text.contains("wants to make") && !text.contains(&request), "{text}");
        assert_eq!(r.is_error, args.get("request_id").is_some());
    }
}

#[tokio::test]
async fn pictures_are_changed_tried_again_and_answered() {
    let (dir, g) = (tempfile::tempdir().unwrap(), google().await);
    let e = working(dir.path(), &g);
    let card = id_in(&ok(&e, "generate_image", json!({"call_id": "a", "prompt": "a cat"})).await, "Card");
    ready(&e, &card, 1).await;

    let text = ok(&e, "fix_card", json!({"call_id": "b", "card_id": card, "change": "make the sky darker"})).await;
    assert!(text.contains("is making a new version") && text.contains(&card), "{text}");
    ready(&e, &card, 2).await;
    let (sent, pictures) = g.live.lock().unwrap().last().unwrap().clone();
    assert!(sent.contains("make the sky darker") && pictures == 1, "{sent}");

    let text = ok(&e, "retry_cards", json!({"call_id": "c", "card_ids": [card], "prompt": "a loud cat"})).await;
    assert!(text.contains("is trying again") && text.contains(&card), "{text}");
    ready(&e, &card, 3).await;
    let (sent, pictures) = g.live.lock().unwrap().last().unwrap().clone();
    assert!(sent.contains("a loud cat") && pictures == 0, "{sent}");

    assert!(ok(&e, "list_feedback", json!({})).await.contains("Nothing has been sent to you"));
    e.add_note(&Actor::You, &card, "Give it a hat", true).unwrap();
    let text = ok(&e, "list_feedback", json!({})).await;
    assert!(text.contains(&card) && text.contains("Note from the person: \"Give it a hat\""), "{text}");
    assert!(ok(&e, "get_status", json!({})).await.contains("1 picture sent to you with a note"));
    ok(&e, "fix_card", json!({"call_id": "d", "card_id": card, "change": "add a hat"})).await;
    ready(&e, &card, 4).await;
    assert!(ok(&e, "list_feedback", json!({})).await.contains("Nothing has been sent to you"));
}

#[tokio::test]
async fn a_waiting_job_is_begun_and_its_batch_is_sent() {
    let dir = tempfile::tempdir().unwrap();
    let e = engine(dir.path());
    change(&e, |s| s.permissions.start = Permission::Allow);
    e.set_paused(true).unwrap();
    let todo = job(&e, &approving(&e, When::Batch), &["a cat", "a dog"], false);
    let text = ok(&e, "start_job", json!({"call_id": "a", "job_id": todo.id})).await;
    assert!(text.contains("The job is started. It uses batches") && text.contains(&todo.id), "{text}");
    let text = ok(&e, "send_batch", json!({"call_id": "b", "job_id": todo.id})).await;
    assert!(text.contains("What is ready was sent.") && text.contains(&todo.id), "{text}");
}

#[tokio::test]
async fn cards_of_two_jobs_need_two_calls() {
    let (dir, g) = (tempfile::tempdir().unwrap(), google().await);
    let e = working(dir.path(), &g);
    change(&e, |s| s.permissions.approve = Permission::Allow);
    let w = approving(&e, When::Now);
    let cards: Vec<String> = ["a cat", "a dog"].iter().map(|i| job(&e, &w, &[i], true).cards[0].id.clone()).collect();
    for c in &cards {
        ready(&e, c, 1).await;
    }
    for (name, args) in [("decide_cards", json!({"call_id": "a", "card_ids": cards, "decision": "approve", "reason": "x"})), ("retry_cards", json!({"call_id": "b", "card_ids": cards}))] {
        let (error, text) = say(&e, name, args).await;
        assert!(error && text.contains("one call for each job"), "{name}: {text}");
        assert!(tool(name).about.contains("one call for each job"));
    }
    assert!(SKILL.contains("one call for each job"));
    ok(&e, "decide_cards", json!({"call_id": "c", "card_ids": [cards[0]], "decision": "approve", "reason": "x"})).await;
}

#[test]
fn a_price_says_what_it_is_for() {
    let dir = tempfile::tempdir().unwrap();
    let e = engine(dir.path());
    let workflow_id = e.snapshot().unwrap().workflows[0].id.clone();
    let request = StartRequest { name: None, workflow_id, ideas: vec!["a cat".into()], when: None, model: None, start: false };
    let Outcome::Done { value: job } = e.start_job(&Actor::You, None, request).unwrap() else { panic!() };
    for (state, step, cost, says) in [
        (CardState::NeedsYou, "approve", Some(0.113), "Approving costs about $0.11."),
        (CardState::NeedsYou, "upscale", Some(0.113), "It stopped at a limit. Only a person can let it go ahead, for about $0.11."),
        (CardState::Failed, "generate", Some(0.0336), "It can be tried again as it is, for about $0.03."),
        (CardState::Failed, "generate", None, "Use retry_cards with a changed prompt."),
        (CardState::Unclear, "generate", Some(0.0336), "Only a person can try it again, for about $0.03."),
        (CardState::Waiting, "generate", None, "Step: generate."),
    ] {
        let card = Card { state, step: step.into(), next_cost: cost, ..job.cards[0].clone() };
        let line = words::card_line(&card);
        assert!(line.ends_with(says), "{line}");
    }
}

#[tokio::test]
async fn an_agent_hears_when_its_picture_waits_at_a_limit() {
    let (dir, g) = (tempfile::tempdir().unwrap(), google().await);
    let e = working(dir.path(), &g);
    let mut s = e.settings().unwrap();
    s.permissions.start = Permission::Allow;
    e.save_settings(s).unwrap();
    let text = ok(&e, "start_job", json!({"call_id": "a", "workflow_id": rules_quick(&e), "ideas": ["a cat"]})).await;
    let job = id_in(&text, "Job");
    let card = || e.snapshot().unwrap().jobs.into_iter().find(|j| j.id == job).unwrap().cards[0].id.clone();
    ready(&e, &card(), 1).await;
    let before = g.live.lock().unwrap().len();
    // The job was started with the cost of one picture.
    let text = ok(&e, "fix_card", json!({"call_id": "b", "card_id": card(), "change": "darker"})).await;
    assert!(text.contains("Nothing has been sent yet. This would go over the") && !text.contains("is making a new version"), "{text}");
    assert_eq!(g.live.lock().unwrap().len(), before);
}

fn rules_quick(e: &Engine) -> String {
    e.snapshot().unwrap().workflows.into_iter().find(|w| w.name == "Quick drafts").unwrap().id
}
