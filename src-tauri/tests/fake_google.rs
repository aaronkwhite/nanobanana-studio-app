//! The whole engine against scripts/fake-google.mjs, which needs Node. Everything lives in a temporary folder.

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use app_lib::engine::*;

struct Fake {
    node: Child,
    url: String,
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = self.node.kill();
        let _ = self.node.wait();
    }
}

async fn fake_google(dir: &Path, batch_ms: u32) -> Fake {
    let samples = dir.join("samples");
    std::fs::create_dir_all(&samples).unwrap();
    image::RgbImage::from_pixel(1376, 768, image::Rgb([90, 120, 80])).save(samples.join("fly.jpg")).unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/../scripts/fake-google.mjs");
    let log = std::fs::File::create(dir.join("google.log")).unwrap();
    let node = Command::new("node")
        .args([script, &port.to_string()])
        .arg(&samples)
        .env("FAKE_BATCH_MS", batch_ms.to_string())
        .env("FAKE_LIVE_MS", "50")
        .stdout(log)
        .stderr(Stdio::inherit())
        .spawn()
        .expect("node starts");
    let fake = Fake { node, url: format!("http://127.0.0.1:{port}") };
    for _ in 0..200 {
        if tokio::net::TcpStream::connect(("127.0.0.1", port)).await.is_ok() {
            return fake;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the fake Google did not start");
}

/// How often Google was asked for something, from its own log.
fn asked(dir: &Path, what: &str) -> usize {
    std::fs::read_to_string(dir.join("google.log")).unwrap().lines().filter(|l| l.ends_with(what)).count()
}

async fn open(dir: &Path, fake: &Fake) -> Engine {
    let engine = Engine::for_tests(dir, &fake.url);
    let running = engine.clone();
    tokio::spawn(async move { running.run().await });
    engine
}

async fn until(what: &str, check: impl Fn() -> bool) {
    for _ in 0..1000 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("waited too long for {what}");
}

fn done<T: std::fmt::Debug>(outcome: Outcome<T>) -> T {
    match outcome {
        Outcome::Done { value } => value,
        other => panic!("{other:?}"),
    }
}

fn job(engine: &Engine, id: &str) -> Job {
    engine.snapshot().unwrap().jobs.into_iter().find(|j| j.id == id).unwrap()
}

fn all(engine: &Engine, id: &str, state: CardState) -> bool {
    job(engine, id).cards.iter().all(|c| c.state == state)
}

fn ids(engine: &Engine, id: &str) -> Vec<String> {
    job(engine, id).cards.into_iter().map(|c| c.id).collect()
}

fn flow(engine: &Engine, steps: Vec<Step>) -> String {
    let empty = Workflow { id: String::new(), name: "Test".into(), description: String::new(), steps, built_in: false, made_by: Actor::You, updated_at: String::new() };
    done(engine.save_workflow(&Actor::You, empty).unwrap()).id
}

fn start(engine: &Engine, workflow_id: String, ideas: &[&str]) -> String {
    let request = StartRequest { name: None, workflow_id, ideas: ideas.iter().map(|i| i.to_string()).collect(), when: None, model: None, start: true };
    done(engine.start_job(&Actor::You, None, request).unwrap()).id
}

fn generate(engine: &Engine, when: When) -> Step {
    let options = ImageOptions { when, ..engine.settings().unwrap().defaults };
    Step::Generate { guardrails: vec!["No text".into()], options, references: vec![] }
}

#[tokio::test(flavor = "multi_thread")]
async fn ideas_become_exported_files() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake_google(dir.path(), 300).await;
    let engine = open(dir.path(), &fake).await;
    let out = dir.path().join("Out");
    let steps = vec![
        Step::WritePrompts { instructions: "Plain background".into(), per_idea: 1 },
        generate(&engine, When::Now),
        Step::Approve { person_only: true },
        Step::Upscale { size: "4K".into(), when: When::Now },
        Step::Export { folder: Some(out.to_string_lossy().into()), name_pattern: "{name}".into() },
    ];
    let id = start(&engine, flow(&engine, steps), &["Zebra midge", "Bunny sculpin"]);
    until("two pictures to approve", || job(&engine, &id).cards.len() == 2 && all(&engine, &id, CardState::NeedsYou)).await;
    assert!(job(&engine, &id).cards.iter().all(|c| c.prompt.contains("wet river stones")), "Google wrote the prompts");
    done(engine.decide(&Actor::You, None, &ids(&engine, &id), Decision::Approve, None).unwrap());
    until("the job to end", || all(&engine, &id, CardState::Done)).await;
    let files: Vec<_> = std::fs::read_dir(&out).unwrap().flatten().map(|f| f.path()).collect();
    assert_eq!(files.len(), 2, "{files:?}");
    for file in files {
        assert_eq!(image::image_dimensions(&file).unwrap(), (1376, 768), "{file:?} is whole");
    }
    // Two prompts, two pictures, two enlargements.
    assert_eq!(asked(dir.path(), ":generateContent"), 6);
    engine.stop();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_picture_in_create_with_a_change() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake_google(dir.path(), 300).await;
    let engine = open(dir.path(), &fake).await;
    let ask = |card_id: Option<String>, mode, base_version, text: &str| MakeRequest { card_id, mode, base_version, text: text.into(), guardrails: vec![], references: vec![], options: engine.settings().unwrap().defaults };
    let card = done(engine.make_picture(&Actor::You, None, ask(None, MakeMode::New, None, "a fly")).unwrap()).id;
    let ready = |n: usize| engine.get_card(&card).unwrap().versions.iter().filter(|v| v.state == VersionState::Ready).count() == n;
    until("the picture", || ready(1)).await;
    let first = engine.get_card(&card).unwrap().versions[0].id.clone();
    done(engine.make_picture(&Actor::You, None, ask(Some(card.clone()), MakeMode::Change, Some(first.clone()), "make it red")).unwrap());
    until("the change", || ready(2)).await;
    let now = engine.get_card(&card).unwrap();
    assert_eq!((now.versions[1].base.as_ref(), now.versions[1].ask.as_str()), (Some(&first), "make it red"));
    assert_eq!(now.current.as_ref(), Some(&now.versions[1].id));

    for (text, end) in [("FAIL_SAFETY", CardState::Failed), ("FAIL_MISSING", CardState::Failed), ("FAIL_429", CardState::Failed), ("FAIL_DROP", CardState::Unclear)] {
        let bad = done(engine.make_picture(&Actor::You, None, ask(None, MakeMode::New, None, text)).unwrap()).id;
        until(text, || engine.get_card(&bad).unwrap().state == end).await;
        assert_eq!(engine.get_card(&bad).unwrap().next_cost.is_none(), text == "FAIL_SAFETY", "{text}");
    }
    engine.stop();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_batch_survives_a_restart_and_is_paid_once() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake_google(dir.path(), 1500).await;
    let engine = open(dir.path(), &fake).await;
    let steps = vec![generate(&engine, When::Batch), Step::Approve { person_only: false }];
    let id = start(&engine, flow(&engine, steps), &["one", "two", "FAIL_MISSING three"]);
    let state = |e: &Engine| e.snapshot().unwrap().batches.first().map(|b| b.state.clone());
    until("the batch at Google", || state(&engine).as_deref() == Some("at_google")).await;
    assert!(all(&engine, &id, CardState::Working));
    engine.stop();
    drop(engine);
    let lock = std::fs::File::open(dir.path().join("data/open.lock")).unwrap();
    until("the app to close", || lock.try_lock().is_ok()).await;
    drop(lock);

    let engine = open(dir.path(), &fake).await;
    until("the batch", || state(&engine).as_deref() == Some("done")).await;
    let cards = job(&engine, &id).cards;
    assert_eq!(cards.iter().map(|c| c.state).collect::<Vec<_>>(), [CardState::NeedsYou, CardState::NeedsYou, CardState::Failed]);
    assert!(cards[..2].iter().all(|c| Path::new(c.versions[0].path.as_ref().unwrap()).exists()));
    assert_eq!(asked(dir.path(), ":batchGenerateContent"), 1);
    engine.stop();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_batch_whose_answer_got_lost_is_found_again() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake_google(dir.path(), 300).await;
    let engine = open(dir.path(), &fake).await;
    let id = start(&engine, flow(&engine, vec![generate(&engine, When::Batch)]), &["one FAIL_DROP"]);
    until("the picture", || all(&engine, &id, CardState::Done)).await;
    assert_eq!(asked(dir.path(), ":batchGenerateContent"), 1);
    engine.stop();
}
