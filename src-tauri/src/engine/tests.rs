//! The behaviours the plan numbers 1 to 11 and the fixes from its review, against a small fake Google in the same
//! process. Nothing here touches the real Google, the Keychain, or any folder that is not temporary.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{Path as Url, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::prelude::{Engine as _, BASE64_STANDARD};
use serde_json::{json, Value};
use tempfile::TempDir;

use super::keys::InMemory;
use super::store::{self, AttemptState};
use super::*;

// ---- The fake

#[derive(Default)]
struct Fake {
    url: String,
    /// Text of every live request, in order.
    live: Mutex<Vec<String>>,
    /// Display name and lines of every batch that was made.
    batches: Mutex<Vec<(String, Vec<Value>)>>,
    uploads: AtomicUsize,
    uploaded: Mutex<Vec<Value>>,
    cancels: AtomicUsize,
    checks: AtomicUsize,
    /// What to say to the next live requests instead of a picture. 0 hangs up.
    next: Mutex<VecDeque<u16>>,
    now: AtomicUsize,
    most: AtomicUsize,
    slow_ms: AtomicUsize,
    /// 1: makes the next batch, then hangs up. 3: makes it, then answers 500. 4: the same with 503. 2: hangs up without making it. 401: refuses it.
    create: AtomicUsize,
    batch_done: AtomicUsize,
    /// Replaces the results of a batch.
    results: Mutex<Option<Vec<Value>>>,
    results_gone: AtomicUsize,
    downloads: AtomicUsize,
    /// Bytes to send instead of a real picture.
    raw: Mutex<Option<Vec<u8>>>,
    /// Only this key can see batches.
    batch_key: Mutex<Option<String>>,
}

fn picture() -> Vec<u8> {
    let mut out = std::io::Cursor::new(vec![]);
    image::RgbImage::from_pixel(32, 18, image::Rgb([200, 160, 20])).write_to(&mut out, image::ImageFormat::Jpeg).unwrap();
    out.into_inner()
}

fn answer_with(bytes: Vec<u8>) -> Value {
    json!({ "candidates": [{ "content": { "parts": [{ "inlineData": { "mimeType": "image/jpeg", "data": BASE64_STANDARD.encode(bytes) } }] }, "finishReason": "STOP" }] })
}

fn answer() -> Value {
    answer_with(picture())
}

/// Ends the connection without an answer.
fn hang_up() -> Response {
    std::panic::resume_unwind(Box::new(()))
}

fn say_no(status: u16) -> Response {
    (StatusCode::from_u16(status).unwrap(), Json(json!({ "error": { "message": "test" } }))).into_response()
}

async fn models(State(f): State<Arc<Fake>>, Url(call): Url<String>, body: Bytes) -> Response {
    let body: Value = serde_json::from_slice(&body).unwrap();
    if call.ends_with(":batchGenerateContent") {
        let how = f.create.swap(0, SeqCst);
        if how == 2 {
            return hang_up();
        }
        if how > 4 {
            return say_no(how as u16);
        }
        let name = body["batch"]["display_name"].as_str().unwrap().to_string();
        let n = {
            let mut all = f.batches.lock().unwrap();
            all.push((name.clone(), f.uploaded.lock().unwrap().clone()));
            all.len()
        };
        match how {
            1 => return hang_up(),
            3 => return say_no(500),
            4 => return say_no(503),
            _ => {}
        }
        return Json(json!({ "name": format!("batches/b{n}"), "metadata": { "state": "BATCH_STATE_PENDING", "displayName": name } })).into_response();
    }
    let text = body["contents"][0]["parts"][0]["text"].as_str().unwrap_or("(picture)").to_string();
    f.live.lock().unwrap().push(text);
    let now = f.now.fetch_add(1, SeqCst) + 1;
    f.most.fetch_max(now, SeqCst);
    tokio::time::sleep(Duration::from_millis(f.slow_ms.load(SeqCst) as u64)).await;
    f.now.fetch_sub(1, SeqCst);
    let next = f.next.lock().unwrap().pop_front();
    match next {
        None | Some(200) => {}
        Some(0) => return hang_up(),
        Some(status) => return say_no(status),
    }
    if call.starts_with(catalog::PROMPT_MODEL) {
        return Json(json!({ "candidates": [{ "content": { "parts": [{ "text": "{\"prompts\":[\"a written prompt\",\"another one\"]}" }] } }] })).into_response();
    }
    let raw = f.raw.lock().unwrap().clone();
    Json(answer_with(raw.unwrap_or_else(picture))).into_response()
}

fn sees_batches(f: &Fake, headers: &HeaderMap) -> bool {
    f.batch_key.lock().unwrap().as_deref().is_none_or(|k| headers["x-goog-api-key"] == k)
}

fn batch_json(f: &Fake, n: usize) -> Value {
    let name = f.batches.lock().unwrap()[n - 1].0.clone();
    if f.batch_done.load(SeqCst) == 0 {
        return json!({ "name": format!("batches/b{n}"), "metadata": { "state": "BATCH_STATE_RUNNING", "displayName": name } });
    }
    json!({ "name": format!("batches/b{n}"), "metadata": { "state": "BATCH_STATE_SUCCEEDED", "displayName": name }, "done": true, "response": { "responsesFile": format!("files/r{n}") } })
}

async fn fake_google() -> Arc<Fake> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let fake = Arc::new(Fake { url: format!("http://{}", listener.local_addr().unwrap()), ..Default::default() });
    let app = Router::new()
        .route("/v1beta/models", get(|| async { Json(json!({ "models": [] })) }))
        .route("/v1beta/models/{call}", post(models))
        .route(
            "/upload/v1beta/files",
            post(|State(f): State<Arc<Fake>>| async move {
                let mut headers = HeaderMap::new();
                headers.insert("x-goog-upload-url", format!("{}/put", f.url).parse().unwrap());
                (headers, Json(json!({})))
            }),
        )
        .route(
            "/put",
            post(|State(f): State<Arc<Fake>>, body: Bytes| async move {
                let n = f.uploads.fetch_add(1, SeqCst);
                *f.uploaded.lock().unwrap() = body.split(|b| *b == b'\n').filter(|l| !l.is_empty()).map(|l| serde_json::from_slice(l).unwrap()).collect();
                Json(json!({ "file": { "name": format!("files/u{n}") } }))
            }),
        )
        .route(
            "/v1beta/batches",
            get(|State(f): State<Arc<Fake>>, headers: HeaderMap| async move {
                let n = if sees_batches(&f, &headers) { f.batches.lock().unwrap().len() } else { 0 };
                Json(json!({ "operations": (1..=n).map(|n| batch_json(&f, n)).collect::<Vec<_>>() }))
            }),
        )
        .route(
            "/v1beta/batches/{name}",
            get(|State(f): State<Arc<Fake>>, headers: HeaderMap, Url(name): Url<String>| async move {
                f.checks.fetch_add(1, SeqCst);
                if !sees_batches(&f, &headers) {
                    return say_no(404);
                }
                Json(batch_json(&f, name[1..].parse().unwrap())).into_response()
            })
            .post(|State(f): State<Arc<Fake>>| async move {
                f.cancels.fetch_add(1, SeqCst);
                Json(json!({}))
            }),
        )
        .route(
            "/download/v1beta/files/{name}",
            get(|State(f): State<Arc<Fake>>, Url(name): Url<String>| async move {
                f.downloads.fetch_add(1, SeqCst);
                if f.results_gone.load(SeqCst) > 0 {
                    return say_no(404);
                }
                let n: usize = name.trim_end_matches(":download")[1..].parse().unwrap();
                let lines = f.results.lock().unwrap().clone().unwrap_or_else(|| {
                    let sent = &f.batches.lock().unwrap()[n - 1].1;
                    sent.iter().map(|l| json!({ "key": l["key"], "response": answer() })).collect()
                });
                lines.iter().map(|l| format!("{l}\n")).collect::<String>().into_response()
            }),
        )
        .with_state(fake.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    fake
}

impl Fake {
    fn live(&self) -> usize {
        self.live.lock().unwrap().len()
    }
    fn made(&self) -> usize {
        self.batches.lock().unwrap().len()
    }
}

// ---- Around the engine

fn options_for(dir: &TempDir, url: &str, timing: Timing) -> EngineOptions {
    EngineOptions { data_dir: dir.path().join("data"), default_image_folder: dir.path().join("Pictures"), google_url: Some(url.into()), keys: Box::new(InMemory::with("test-key")), timing }
}

fn run(engine: &Engine) {
    let engine = engine.clone();
    tokio::spawn(async move { engine.run().await });
}

async fn started(dir: &TempDir, fake: &Fake) -> Engine {
    let engine = Engine::for_tests(dir.path(), &fake.url);
    run(&engine);
    engine
}

/// Quits. The lock on the folder goes with the last piece of work.
async fn quit(engine: Engine, dir: &TempDir) {
    engine.stop();
    drop(engine);
    let lock = std::fs::File::open(dir.path().join("data/open.lock")).unwrap();
    until("the app to close", || lock.try_lock().is_ok()).await;
}

fn open_again(dir: &TempDir, fake: &Fake, timing: Timing) -> Engine {
    let engine = Engine::open(options_for(dir, &fake.url, timing), Arc::new(|_| {})).unwrap();
    run(&engine);
    engine
}

fn database(dir: &TempDir) -> rusqlite::Connection {
    rusqlite::Connection::open(dir.path().join("data").join(crate::db::FILE)).unwrap()
}

async fn until(what: &str, check: impl Fn() -> bool) {
    for _ in 0..1_500 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("waited too long for: {what}");
}

async fn moment() {
    tokio::time::sleep(Duration::from_millis(400)).await;
}

fn done<T: std::fmt::Debug>(outcome: Outcome<T>) -> T {
    match outcome {
        Outcome::Done { value } => value,
        other => panic!("expected it to be done, got {other:?}"),
    }
}

fn waiting<T: std::fmt::Debug>(outcome: Outcome<T>) -> Request {
    match outcome {
        Outcome::WaitingForPerson { request } => request,
        other => panic!("expected it to wait for a person, got {other:?}"),
    }
}

fn agent(id: &str) -> Actor {
    Actor::Agent { id: id.into(), name: id.into() }
}

fn options(when: When) -> ImageOptions {
    ImageOptions { model: catalog::DEFAULT_MODEL.into(), size: "1K".into(), shape: "16:9".into(), when }
}

fn new_picture(text: &str) -> MakeRequest {
    MakeRequest { card_id: None, mode: MakeMode::New, base_version: None, text: text.into(), guardrails: vec![], references: vec![], options: options(When::Now) }
}

fn ideas(workflow: &str, ideas: &[&str]) -> StartRequest {
    StartRequest { name: None, workflow_id: workflow.into(), ideas: ideas.iter().map(|i| i.to_string()).collect(), when: None, model: None, start: true }
}

fn workflow(engine: &Engine, steps: Vec<Step>) -> String {
    let w = Workflow { id: String::new(), name: "Test".into(), description: String::new(), steps, built_in: false, made_by: Actor::You, updated_at: String::new() };
    done(engine.save_workflow(&Actor::You, w).unwrap()).id
}

fn generate(when: When) -> Step {
    Step::Generate { guardrails: vec![], options: options(when), references: vec![] }
}

fn approve() -> Step {
    Step::Approve { person_only: false }
}

fn upscale(when: When) -> Step {
    Step::Upscale { size: "4K".into(), when }
}

fn begin(engine: &Engine, request: StartRequest) -> String {
    done(engine.start_job(&Actor::You, None, request).unwrap()).id
}

fn job(engine: &Engine, id: &str) -> Job {
    engine.read(|db| engine.job_in(db, id)).unwrap()
}

fn ids(engine: &Engine, id: &str) -> Vec<String> {
    job(engine, id).cards.into_iter().map(|c| c.id).collect()
}

fn state(engine: &Engine, card: &str) -> CardState {
    engine.get_card(card).unwrap().state
}

async fn all_in(engine: &Engine, id: &str, wanted: CardState) {
    until(&format!("all cards {wanted:?}"), || job(engine, id).cards.iter().all(|c| c.state == wanted)).await;
}

async fn batch_in(engine: &Engine, wanted: &str) -> Batch {
    let first = || engine.snapshot().unwrap().batches.into_iter().next();
    until(&format!("the batch {wanted}"), || first().is_some_and(|b| b.state == wanted)).await;
    first().unwrap()
}

fn attempts(engine: &Engine, job: &str) -> Vec<store::AttemptRow> {
    engine.read(|db| store::attempts_of_run(db, job)).unwrap()
}

fn change(engine: &Engine, f: impl FnOnce(&mut Settings)) {
    let mut settings = engine.settings().unwrap();
    f(&mut settings);
    engine.save_settings(settings).unwrap();
}

fn limits(engine: &Engine, agent_start: f64, agents_day: f64, everyone_day: f64) {
    change(engine, |s| s.limits = Limits { agent_start, agents_day, everyone_day });
}

macro_rules! setup {
    ($dir:ident, $fake:ident, $engine:ident) => {
        let ($dir, $fake) = (TempDir::new().unwrap(), fake_google().await);
        #[allow(unused_variables)]
        let $engine = started(&$dir, &$fake).await;
    };
}

// ---- 1

#[tokio::test]
async fn b01_a_request_without_an_answer_is_unclear_and_never_sent_again_by_itself() {
    setup!(dir, fake, engine);
    fake.slow_ms.store(150, SeqCst);
    fake.next.lock().unwrap().push_back(0);
    let card = done(engine.make_picture(&Actor::You, None, new_picture("a lost fly")).unwrap());
    assert_eq!(card.state, CardState::Working);
    until("the request to arrive", || fake.live() == 1).await;
    // Saved as sending while Google still thinks.
    assert_eq!(attempts(&engine, &card.job_id)[0].state, AttemptState::Sending);
    assert_eq!((engine.at_risk(), engine.is_sending()), (1, true));
    until("unclear", || state(&engine, &card.id) == CardState::Unclear).await;
    moment().await;
    assert_eq!((fake.live(), engine.at_risk(), engine.is_sending()), (1, 0, false));
    assert!(engine.snapshot().unwrap().spend.today > 0.03, "it may have been charged, so it counts");

    let one = [card.id.clone()];
    assert_eq!(engine.retry_cards(&agent("codex"), Some("r1"), &one, None).unwrap_err().code, "unclear_person_only");
    done(engine.retry_cards(&Actor::You, None, &one, None).unwrap());
    until("the second try", || state(&engine, &card.id) == CardState::Done).await;
    assert_eq!(fake.live(), 2);
}

#[tokio::test]
async fn b01_closing_during_a_live_request_leaves_it_unclear() {
    setup!(dir, fake, engine);
    fake.slow_ms.store(60_000, SeqCst);
    let card = done(engine.make_picture(&Actor::You, None, new_picture("a fly")).unwrap());
    until("the request to arrive", || fake.live() == 1).await;
    quit(engine, &dir).await;
    let engine = open_again(&dir, &fake, Timing::quick());
    moment().await;
    assert_eq!(state(&engine, &card.id), CardState::Unclear);
    assert_eq!(fake.live(), 1);
}

// ---- 2

#[tokio::test]
async fn b02_a_batch_whose_answer_got_lost_is_found_by_our_name_and_not_sent_twice() {
    setup!(dir, fake, engine);
    fake.create.store(1, SeqCst);
    fake.batch_done.store(1, SeqCst);
    let w = workflow(&engine, vec![generate(When::Batch)]);
    let id = begin(&engine, ideas(&w, &["one", "two"]));
    all_in(&engine, &id, CardState::Done).await;
    assert_eq!(fake.made(), 1);
    assert_eq!(fake.batches.lock().unwrap()[0].0, engine.snapshot().unwrap().batches[0].id);
}

#[tokio::test]
async fn b02_a_batch_that_never_arrived_becomes_unclear() {
    setup!(dir, fake, engine);
    fake.create.store(2, SeqCst);
    let w = workflow(&engine, vec![generate(When::Batch)]);
    let id = begin(&engine, ideas(&w, &["one"]));
    all_in(&engine, &id, CardState::Unclear).await;
    assert_eq!(engine.snapshot().unwrap().batches[0].state, "unclear");
    assert_eq!(fake.made(), 0);
}

#[tokio::test]
async fn b02_restart_during_a_batch_collects_it_once() {
    setup!(dir, fake, engine);
    let w = workflow(&engine, vec![generate(When::Batch)]);
    let id = begin(&engine, ideas(&w, &["one", "two", "three"]));
    batch_in(&engine, "at_google").await;
    quit(engine, &dir).await;
    // As if it closed between Google's yes and writing the name down.
    database(&dir).execute_batch("UPDATE batches SET state = 'sending', creating = 1, google_name = NULL; UPDATE attempts SET state = 'sending'").unwrap();
    fake.batch_done.store(1, SeqCst);
    let engine = open_again(&dir, &fake, Timing::quick());
    all_in(&engine, &id, CardState::Done).await;
    assert_eq!((fake.made(), job(&engine, &id).made), (1, 3));
}

// ---- 3

#[tokio::test]
async fn b03_a_file_without_a_ready_row_is_matched_back_at_launch() {
    setup!(dir, fake, engine);
    let card = done(engine.make_picture(&Actor::You, None, new_picture("a fly")).unwrap());
    until("the picture", || state(&engine, &card.id) == CardState::Done).await;
    let version = engine.get_card(&card.id).unwrap().versions[0].clone();
    let path = version.path.unwrap();
    assert!(path.ends_with(&format!("Pictures/Originals/{}.jpg", version.id)), "{path}");
    assert!(std::path::Path::new(&version.thumb.unwrap()).exists());
    quit(engine, &dir).await;
    database(&dir)
        .execute_batch(
            "UPDATE attempts SET state = 'sending', path = NULL, thumb = NULL, width = NULL;
             UPDATE cards SET state = 'working', step = 0, current = NULL, active = (SELECT id FROM attempts);
             UPDATE runs SET finished_at = NULL;",
        )
        .unwrap();
    let engine = open_again(&dir, &fake, Timing::quick());
    until("the picture again", || state(&engine, &card.id) == CardState::Done).await;
    let back = &engine.get_card(&card.id).unwrap().versions[0];
    assert_eq!((back.state, back.width, back.path.as_deref()), (VersionState::Ready, Some(32), Some(path.as_str())));
    assert_eq!(fake.live(), 1);
}

#[tokio::test]
async fn b03_a_picture_that_cannot_be_written_is_kept_and_written_later() {
    setup!(dir, fake, engine);
    fake.slow_ms.store(200, SeqCst);
    let card = done(engine.make_picture(&Actor::You, None, new_picture("a fly")).unwrap());
    until("the request to arrive", || fake.live() == 1).await;
    let originals = dir.path().join("Pictures/Originals");
    std::fs::remove_dir_all(&originals).unwrap();
    std::fs::write(&originals, "in the way").unwrap();
    until("saving", || attempts(&engine, &card.job_id)[0].state == AttemptState::Saving).await;
    assert_eq!(engine.get_card(&card.id).unwrap().say, "The picture is here but could not be saved. Check the image folder.");
    assert_eq!((engine.at_risk(), engine.is_sending()), (1, false));
    std::fs::remove_file(&originals).unwrap();
    until("the picture", || state(&engine, &card.id) == CardState::Done).await;
    assert_eq!(fake.live(), 1);
}

// ---- 4

#[tokio::test]
async fn b04_batch_results_are_matched_by_key_and_bad_ones_fail_with_a_reason() {
    setup!(dir, fake, engine);
    let w = workflow(&engine, vec![generate(When::Batch), approve()]);
    let id = begin(&engine, ideas(&w, &["one", "two", "three", "four"]));
    until("the batch", || fake.made() == 1).await;
    let keys: Vec<Value> = fake.batches.lock().unwrap()[0].1.iter().map(|l| l["key"].clone()).collect();
    // The third one's answer first, a blocked one, one that makes no sense, a stranger. The fourth is missing.
    *fake.results.lock().unwrap() = Some(vec![
        json!({ "key": keys[2], "response": answer() }),
        json!({ "key": keys[1], "response": { "promptFeedback": { "blockReason": "SAFETY" } } }),
        json!({ "key": keys[0], "strange": true }),
        json!({ "key": "someone-else", "response": answer() }),
    ]);
    fake.batch_done.store(1, SeqCst);
    batch_in(&engine, "done").await;
    let cards = job(&engine, &id).cards;
    assert_eq!(cards.iter().map(|c| c.state).collect::<Vec<_>>(), [CardState::Failed, CardState::Failed, CardState::NeedsYou, CardState::Failed]);
    assert_eq!(cards[2].versions[0].id, keys[2].as_str().unwrap());
    let reasons: Vec<String> = cards.iter().filter_map(|c| c.error.clone()).collect();
    assert_eq!(reasons, ["Google's answer for this picture was not understood.", "Google blocked this picture. Change the prompt to try again.", "Google sent nothing back for this picture."]);
}

// ---- 5

#[tokio::test]
async fn b05_batches_are_checked_after_1_2_4_8_minutes_then_every_15() {
    let (dir, fake) = (TempDir::new().unwrap(), fake_google().await);
    let slow = Timing { checks_ms: Timing::default().checks_ms, ..Timing::quick() };
    let engine = open_again(&dir, &fake, slow.clone());
    let w = workflow(&engine, vec![generate(When::Batch)]);
    begin(&engine, ideas(&w, &["one"]));
    let row = |engine: &Engine| engine.read(store::open_batches).unwrap().remove(0);
    batch_in(&engine, "at_google").await;
    let wait = |b: &store::BatchRow, since: Option<i64>| ((b.next_check.unwrap() - since.unwrap()) as f64 / 60_000.0).round();
    let b = row(&engine);
    assert_eq!(wait(&b, b.sent), 1.0);
    for expected in [2.0, 4.0, 8.0, 15.0, 15.0] {
        engine.check_batch(&b.id).await.unwrap();
        let b = row(&engine);
        assert_eq!(wait(&b, b.last_checked), expected);
    }
    // Once at launch, whatever the plan was.
    let before = fake.checks.load(SeqCst);
    quit(engine, &dir).await;
    let _engine = open_again(&dir, &fake, slow);
    until("a check at launch", || fake.checks.load(SeqCst) == before + 1).await;
    moment().await;
    assert_eq!(fake.checks.load(SeqCst), before + 1);
}

#[tokio::test]
async fn b05_a_batch_step_waits_for_every_card_that_can_still_reach_it() {
    setup!(dir, fake, engine);
    let w = workflow(&engine, vec![generate(When::Now), approve(), upscale(When::Batch)]);
    let id = begin(&engine, ideas(&w, &["one", "two", "three"]));
    all_in(&engine, &id, CardState::NeedsYou).await;
    let cards = ids(&engine, &id);
    done(engine.decide(&Actor::You, None, &cards[..2], Decision::Approve, None).unwrap());
    moment().await;
    assert_eq!(fake.uploads.load(SeqCst), 0, "the third can still be approved");
    assert_eq!(job(&engine, &id).cards[0].say, "Waiting to go in a batch with the others");
    done(engine.decide(&Actor::You, None, &cards[2..], Decision::Reject, None).unwrap());
    until("the batch", || fake.made() == 1).await;
    let batch = fake.batches.lock().unwrap()[0].1.clone();
    assert_eq!(batch.len(), 2);
    let config = &batch[0]["request"]["generationConfig"]["imageConfig"];
    assert_eq!((config["task"].as_str(), config["imageSize"].as_str(), config.get("aspectRatio")), (Some("UPSCALE"), Some("4K"), None));
    assert_eq!(batch[0]["request"]["contents"][0]["parts"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn b05_send_now_does_not_wait_for_the_others() {
    setup!(dir, fake, engine);
    let w = workflow(&engine, vec![generate(When::Now), approve(), upscale(When::Batch)]);
    let id = begin(&engine, ideas(&w, &["one", "two"]));
    all_in(&engine, &id, CardState::NeedsYou).await;
    assert_eq!(engine.send_batch_now(&Actor::You, None, &id).unwrap_err().code, "nothing_ready");
    done(engine.decide(&Actor::You, None, &ids(&engine, &id)[..1], Decision::Approve, None).unwrap());
    until("the hold to end", || engine.send_batch_now(&Actor::You, None, &id).is_ok()).await;
    until("the batch", || fake.made() == 1).await;
    assert_eq!(fake.batches.lock().unwrap()[0].1.len(), 1);
}

// ---- 6

#[tokio::test]
async fn b06_undo_within_the_hold_leaves_no_trace_at_google() {
    // The screens offer Undo for 6 seconds, so the engine holds a little longer.
    assert_eq!(Timing::default().hold_ms, 8_000);
    setup!(dir, fake, engine);
    let w = workflow(&engine, vec![generate(When::Now), approve(), upscale(When::Now)]);
    let id = begin(&engine, ideas(&w, &["one"]));
    all_in(&engine, &id, CardState::NeedsYou).await;
    let card = ids(&engine, &id);
    let spent = engine.snapshot().unwrap().spend.today;
    done(engine.decide(&Actor::You, None, &card, Decision::Approve, None).unwrap());
    assert_eq!(engine.undo(&card).unwrap()[0].state, CardState::NeedsYou);
    moment().await;
    assert_eq!((fake.live(), engine.snapshot().unwrap().spend.today), (1, spent));

    done(engine.decide(&Actor::You, None, &card, Decision::Approve, None).unwrap());
    until("the upscale", || fake.live() == 2).await;
    assert_eq!(engine.undo(&card).unwrap_err().code, "too_late");
}

// ---- 7

#[tokio::test]
async fn b07_two_agents_cannot_both_spend_the_last_dollar() {
    setup!(dir, fake, engine);
    // Room for one 1K picture, not two.
    limits(&engine, 1.0, 0.05, 20.0);
    let threads = ["claude", "codex"].map(|name| {
        let engine = engine.clone();
        std::thread::spawn(move || engine.make_picture(&agent(name), Some("a"), new_picture(name)).unwrap())
    });
    let both = threads.map(|t| t.join().unwrap());
    assert_eq!(both.iter().filter(|o| matches!(o, Outcome::Done { .. })).count(), 1);
    let request = both.into_iter().find_map(|o| if let Outcome::WaitingForPerson { request } = o { Some(request) } else { None }).unwrap();
    assert!(request.text.contains("agents can spend in a day"), "{}", request.text);
    moment().await;
    assert_eq!(fake.live(), 1);
    assert!(engine.snapshot().unwrap().spend.agents_today <= 0.05);
}

#[tokio::test]
async fn b07_the_limit_for_everyone_holds_a_card_until_a_person_says_go_ahead() {
    setup!(dir, fake, engine);
    limits(&engine, 1.0, 5.0, 0.07);
    let id = begin(&engine, ideas(rules::QUICK_DRAFTS, &["one", "two", "three"]));
    until("two pictures", || job(&engine, &id).made == 2).await;
    let held = job(&engine, &id).cards[2].clone();
    assert_eq!((held.state, held.step.as_str()), (CardState::NeedsYou, "generate"));
    assert_eq!(held.error.as_deref(), Some("Today's limit of $0.07 is reached. This goes on tomorrow, unless you press Go ahead."));
    assert_eq!(held.next_cost, Some(0.0336));
    moment().await;
    assert_eq!(fake.live(), 2);
    let codex = engine.retry_cards(&agent("codex"), Some("1"), &[held.id.clone()], None);
    assert!(!matches!(codex, Ok(Outcome::Done { .. })), "only a person can go over it");
    done(engine.retry_cards(&Actor::You, None, &[held.id.clone()], None).unwrap());
    assert_eq!(engine.retry_cards(&Actor::You, None, &[held.id], None).unwrap_err().code, "still_making");
    until("the third", || job(&engine, &id).made == 3).await;
    moment().await;
    assert_eq!(fake.live(), 3);
}

#[tokio::test]
async fn b07_a_card_held_at_enlarging_shows_the_price_of_enlarging() {
    setup!(dir, fake, engine);
    limits(&engine, 1.0, 5.0, 0.05);
    let w = workflow(&engine, vec![generate(When::Now), approve(), upscale(When::Now)]);
    let id = begin(&engine, ideas(&w, &["one"]));
    all_in(&engine, &id, CardState::NeedsYou).await;
    done(engine.decide(&Actor::You, None, &ids(&engine, &id), Decision::Approve, None).unwrap());
    until("held", || job(&engine, &id).cards[0].error.is_some()).await;
    let held = job(&engine, &id).cards[0].clone();
    assert_eq!((held.step.as_str(), held.next_cost), ("upscale", Some(0.11468)));
}

#[tokio::test]
async fn b07_a_model_without_a_known_price_is_refused() {
    setup!(dir, fake, engine);
    let mut request = new_picture("a fly");
    request.options.model = "gemini-made-up".into();
    assert_eq!(engine.make_picture(&Actor::You, None, request).unwrap_err().code, "no_price");
    let start = StartRequest { model: Some("gemini-made-up".into()), ..ideas(rules::QUICK_DRAFTS, &["one"]) };
    assert_eq!(engine.start_job(&Actor::You, None, start).unwrap_err().code, "no_price");
    assert!(engine.snapshot().unwrap().jobs.is_empty());
}

// ---- 8

#[tokio::test]
async fn b08_over_the_limit_asks_and_runs_exactly_once_when_allowed() {
    setup!(dir, fake, engine);
    limits(&engine, 0.05, 5.0, 20.0);
    let start = || ideas(rules::QUICK_DRAFTS, &["one", "two"]);
    let codex = agent("Codex");
    let request = waiting(engine.start_job(&codex, Some("c1"), start()).unwrap());
    assert_eq!(request.text, "Codex wants to start this: 2 pictures, up to $0.07. That is over the $0.05 it can spend without asking.\nIdeas:\n\"one\"\n\"two\"");
    // The same call, and the same thing under another id, are the same request.
    assert_eq!(waiting(engine.start_job(&codex, Some("c1"), start()).unwrap()).id, request.id);
    assert_eq!(waiting(engine.start_job(&codex, Some("c2"), start()).unwrap()).id, request.id);
    assert_eq!(engine.start_job(&codex, Some("c1"), ideas(rules::QUICK_DRAFTS, &["other"])).unwrap_err().code, "call_id_used");
    assert!(engine.snapshot().unwrap().jobs.is_empty());
    assert_eq!(fake.live(), 0);

    engine.answer_request(&request.id, true).unwrap();
    assert_eq!(engine.answer_request(&request.id, true).unwrap_err().code, "answered");
    let answer = engine.get_request(&request.id).unwrap();
    assert_eq!(answer.state, RequestState::Allowed);
    let made = answer.job.unwrap();
    assert_eq!(done(engine.start_job(&codex, Some("c1"), start()).unwrap()).id, made.id);
    until("both", || job(&engine, &made.id).made == 2).await;
    assert_eq!(engine.snapshot().unwrap().jobs.len(), 1);
}

#[tokio::test]
async fn b08_the_same_call_id_returns_the_first_result() {
    setup!(dir, fake, engine);
    let codex = agent("codex");
    let first = done(engine.make_picture(&codex, Some("x"), new_picture("a fly")).unwrap());
    let second = done(engine.make_picture(&codex, Some("x"), new_picture("a fly")).unwrap());
    assert_eq!(first.id, second.id);
    until("the picture", || state(&engine, &first.id) == CardState::Done).await;
    assert_eq!(fake.live(), 1);
    assert_eq!(engine.make_picture(&codex, None, new_picture("a fly")).unwrap_err().code, "call_id_needed");
}

#[tokio::test]
async fn b08_never_ask_and_what_no_agent_may_do() {
    setup!(dir, fake, engine);
    let codex = agent("codex");
    let w = workflow(&engine, vec![generate(When::Now), Step::Approve { person_only: true }, upscale(When::Now)]);
    let id = done(engine.start_job(&codex, Some("1"), ideas(&w, &["one"])).unwrap()).id;
    all_in(&engine, &id, CardState::NeedsYou).await;
    change(&engine, |s| s.permissions.approve = Permission::Allow);
    for (call, decision) in [("2", Decision::Approve), ("3", Decision::Reject)] {
        assert_eq!(engine.decide(&codex, Some(call), &ids(&engine, &id), decision, Some("good")).unwrap_err().code, "person_only");
    }
    // Taking the person out of a workflow is not for agents either.
    let mut own = engine.snapshot().unwrap().workflows.into_iter().find(|f| f.id == w).unwrap();
    own.steps[1] = approve();
    assert_eq!(engine.save_workflow(&codex, own).unwrap_err().code, "person_only");

    let quick = done(engine.start_job(&codex, Some("4"), ideas(rules::QUICK_DRAFTS, &["two"])).unwrap()).id;
    all_in(&engine, &quick, CardState::NeedsYou).await;
    let card = ids(&engine, &quick);
    assert_eq!(engine.decide(&codex, Some("5"), &card, Decision::Approve, None).unwrap_err().code, "reason_needed");
    change(&engine, |s| {
        s.permissions.approve = Permission::Ask;
        s.permissions.make = Permission::Never;
    });
    let request = waiting(engine.decide(&codex, Some("6"), &card, Decision::Approve, Some("sharp")).unwrap());
    assert_eq!(state(&engine, &card[0]), CardState::NeedsYou);
    assert_eq!(engine.make_picture(&codex, Some("7"), new_picture("no")).unwrap_err().code, "not_allowed");
    engine.answer_request(&request.id, false).unwrap();
    assert_eq!(engine.decide(&codex, Some("8"), &card, Decision::Approve, Some("please")).unwrap_err().code, "declined");
    change(&engine, |s| s.agents_enabled = false);
    assert_eq!(engine.start_job(&codex, Some("9"), ideas(rules::QUICK_DRAFTS, &["three"])).unwrap_err().code, "agents_off");
}

// ---- 9

#[tokio::test]
async fn b09_paused_sends_nothing_new_also_after_a_restart_but_still_collects() {
    setup!(dir, fake, engine);
    let w = workflow(&engine, vec![generate(When::Batch)]);
    let batched = begin(&engine, ideas(&w, &["one"]));
    batch_in(&engine, "at_google").await;
    engine.set_paused(true).unwrap();
    let card = done(engine.make_picture(&Actor::You, None, new_picture("later")).unwrap());
    let other = done(engine.make_picture(&agent("codex"), Some("1"), new_picture("later too")).unwrap());
    assert_eq!(card.say, "Paused. It goes on when you resume.");
    change(&engine, |s| s.paused = false);
    assert!(engine.settings().unwrap().paused, "only set_paused changes it");
    quit(engine, &dir).await;
    fake.batch_done.store(1, SeqCst);
    let engine = open_again(&dir, &fake, Timing::quick());
    all_in(&engine, &batched, CardState::Done).await;
    moment().await;
    assert_eq!(fake.live(), 0);
    engine.set_paused(false).unwrap();
    until("both pictures", || state(&engine, &card.id) == CardState::Done && state(&engine, &other.id) == CardState::Done).await;
}

// ---- 10

#[tokio::test]
async fn b10_at_most_four_at_once() {
    setup!(dir, fake, engine);
    fake.slow_ms.store(60, SeqCst);
    let names: Vec<String> = (1..=12).map(|n| format!("idea {n}")).collect();
    let id = begin(&engine, ideas(rules::QUICK_DRAFTS, &names.iter().map(String::as_str).collect::<Vec<_>>()));
    until("all twelve", || job(&engine, &id).made == 12).await;
    assert_eq!((fake.most.load(SeqCst), fake.live()), (4, 12));
}

#[tokio::test]
async fn b10_busy_is_tried_again_three_times_and_then_fails() {
    setup!(dir, fake, engine);
    fake.next.lock().unwrap().extend([429, 503, 429]);
    let lucky = done(engine.make_picture(&Actor::You, None, new_picture("lucky")).unwrap());
    until("the fourth try", || state(&engine, &lucky.id) == CardState::Done).await;
    assert_eq!(fake.live(), 4);
    fake.next.lock().unwrap().extend([429, 429, 503, 429]);
    let not = done(engine.make_picture(&Actor::You, None, new_picture("not")).unwrap());
    until("giving up", || state(&engine, &not.id) == CardState::Failed).await;
    assert_eq!(fake.live(), 8);
    assert_eq!(engine.get_card(&not.id).unwrap().say, "Google is too busy right now. Try again later.");
    let spent = engine.snapshot().unwrap().spend.today;
    assert!(spent < 0.04, "a failed picture is not counted: {spent}");
}

#[tokio::test]
async fn b10_no_connection_waits_instead_of_failing() {
    let dir = TempDir::new().unwrap();
    // Nothing listens here once the listener is dropped.
    let url = format!("http://{}", std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap());
    let engine = Engine::for_tests(dir.path(), &url);
    run(&engine);
    let card = done(engine.make_picture(&Actor::You, None, new_picture("a fly")).unwrap());
    until("offline", || engine.snapshot().unwrap().offline).await;
    until("saying so", || engine.get_card(&card.id).unwrap().say == "Waiting for a connection to Google").await;
}

// ---- 11

#[tokio::test]
async fn b11_the_column_of_a_job() {
    setup!(dir, fake, engine);
    fake.slow_ms.store(150, SeqCst);
    let w = workflow(&engine, vec![generate(When::Now), approve(), upscale(When::Now)]);
    let id = begin(&engine, StartRequest { start: false, ..ideas(&w, &["Zebra Midge: a fly", "two"]) });
    let j = job(&engine, &id);
    assert_eq!((j.column, j.name.as_str()), (Column::Todo, "Zebra Midge and 1 more"));
    assert!(j.say.starts_with("Not started. Up to $"), "{}", j.say);
    assert_eq!(done(engine.begin_job(&Actor::You, &id).unwrap()).column, Column::Making);
    all_in(&engine, &id, CardState::NeedsYou).await;
    let j = job(&engine, &id);
    assert_eq!((j.column, j.say.as_str()), (Column::NeedsYou, "2 to approve"));
    let cards = ids(&engine, &id);
    done(engine.decide(&Actor::You, None, &cards[..1], Decision::Approve, None).unwrap());
    assert_eq!(job(&engine, &id).column, Column::NeedsYou, "one decision still waits");
    done(engine.decide(&Actor::You, None, &cards[1..], Decision::Reject, None).unwrap());
    assert_eq!(job(&engine, &id).column, Column::Enlarging);
    until("done", || job(&engine, &id).finished_at.is_some()).await;
    let j = job(&engine, &id);
    assert_eq!((j.column, j.say.as_str()), (Column::Done, "1 done, 1 rejected"));

    // A request about a job puts it in Needs you.
    let other = begin(&engine, StartRequest { start: false, ..ideas(&w, &["x"]) });
    waiting(engine.cancel_job(&agent("codex"), &other).unwrap());
    assert_eq!(job(&engine, &other).column, Column::NeedsYou);
}

// ---- Fixes from the review, by their numbers there

#[tokio::test]
async fn r01_a_second_copy_cannot_open_the_same_folder() {
    setup!(dir, fake, engine);
    fake.slow_ms.store(300, SeqCst);
    let card = done(engine.make_picture(&Actor::You, None, new_picture("a fly")).unwrap());
    until("the request to arrive", || fake.live() == 1).await;
    let second = Engine::open(options_for(&dir, &fake.url, Timing::quick()), Arc::new(|_| {})).err().unwrap();
    assert_eq!((second.code, second.message.as_str()), ("already_open", "Nana Studio is already open."));
    // Its recovery would have called the request unclear.
    assert_eq!(state(&engine, &card.id), CardState::Working);
    until("the picture", || state(&engine, &card.id) == CardState::Done).await;
    quit(engine, &dir).await;
    open_again(&dir, &fake, Timing::quick());
}

#[tokio::test]
async fn r01_a_batch_being_created_is_not_created_again() {
    setup!(dir, fake, engine);
    engine.set_paused(true).unwrap();
    quit(engine, &dir).await;
    // No worker, so nothing else touches the batch.
    let engine = Engine::open(options_for(&dir, &fake.url, Timing::quick()), Arc::new(|_| {})).unwrap();
    engine.set_paused(false).unwrap();
    let w = workflow(&engine, vec![generate(When::Batch)]);
    begin(&engine, ideas(&w, &["one"]));
    let id = engine.snapshot().unwrap().batches[0].id.clone();
    database(&dir).execute("UPDATE batches SET creating = 1", []).unwrap();
    engine.send_batch(&id).await;
    assert_eq!(fake.made(), 0);
    database(&dir).execute("UPDATE batches SET creating = 0", []).unwrap();
    engine.send_batch(&id).await;
    assert_eq!(fake.made(), 1);
}

#[tokio::test]
async fn r02_changing_the_key_during_a_batch_needs_a_yes_and_the_old_key_can_still_collect() {
    setup!(dir, fake, engine);
    *fake.batch_key.lock().unwrap() = Some("test-key".into());
    let w = workflow(&engine, vec![generate(When::Batch)]);
    let id = begin(&engine, ideas(&w, &["one", "two"]));
    batch_in(&engine, "at_google").await;
    for refused in [engine.save_key("other-key", false), engine.delete_key(false)] {
        let e = refused.unwrap_err();
        assert_eq!((e.code, e.message.as_str()), ("batch_running", "2 pictures are at Google. Only the key that sent them can collect them."));
    }
    engine.save_key("test-key", false).unwrap();

    engine.save_key("other-key", true).unwrap();
    until("the batch to wait for its key", || job(&engine, &id).say.starts_with("This batch can only be collected")).await;
    let checks = fake.checks.load(SeqCst);
    moment().await;
    assert_eq!(fake.checks.load(SeqCst), checks, "it is left alone");
    engine.delete_key(true).unwrap();
    moment().await;
    assert_eq!(engine.snapshot().unwrap().batches[0].state, "at_google");

    fake.batch_done.store(1, SeqCst);
    engine.save_key("test-key", false).unwrap();
    all_in(&engine, &id, CardState::Done).await;
    assert_eq!(fake.made(), 1);
    let kept: String = database(&dir).query_row("SELECT key_print FROM batches", [], |r| r.get(0)).unwrap();
    assert!(!kept.contains("test-key"));
}

#[tokio::test]
async fn r06_a_yes_is_only_for_the_picture_that_was_shown() {
    setup!(dir, fake, engine);
    let codex = agent("Codex");
    let w = workflow(&engine, vec![generate(When::Now), approve(), upscale(When::Now)]);
    let id = begin(&engine, ideas(&w, &["one"]));
    all_in(&engine, &id, CardState::NeedsYou).await;
    let card = ids(&engine, &id);
    change(&engine, |s| s.permissions.make = Permission::Ask);
    let approve = waiting(engine.decide(&codex, Some("1"), &card, Decision::Approve, Some("sharp")).unwrap());
    let again = waiting(engine.retry_cards(&codex, Some("2"), &card, None).unwrap());
    let edit = MakeRequest { card_id: Some(card[0].clone()), mode: MakeMode::Change, ..new_picture("make it red") };
    done(engine.make_picture(&Actor::You, None, edit).unwrap());
    until("the change", || engine.get_card(&card[0]).unwrap().versions.len() == 2 && state(&engine, &card[0]) == CardState::NeedsYou).await;
    let (sent, spent) = (fake.live(), engine.snapshot().unwrap().spend.today);
    for request in [&approve, &again] {
        assert_eq!(engine.answer_request(&request.id, true).unwrap_err().code, "picture_changed");
        assert_eq!(engine.get_request(&request.id).unwrap().error.as_deref(), Some("The picture has changed since this was asked, so nothing was done."));
    }
    moment().await;
    assert_eq!((state(&engine, &card[0]), fake.live(), engine.snapshot().unwrap().spend.today), (CardState::NeedsYou, sent, spent));
    // Asked again about the new picture, it is a new question.
    let new = waiting(engine.decide(&codex, Some("3"), &card, Decision::Approve, Some("sharp")).unwrap());
    engine.answer_request(&new.id, true).unwrap();
    until("the upscale", || fake.live() == sent + 1).await;
}

#[tokio::test]
async fn r08_a_refused_key_stops_everything_once_and_a_good_one_goes_on() {
    for status in [401, 402, 403] {
        let (dir, fake) = (TempDir::new().unwrap(), fake_google().await);
        let told = Arc::new(Mutex::new(vec![]));
        let to = told.clone();
        let engine = Engine::open(options_for(&dir, &fake.url, Timing::quick()), Arc::new(move |n| if let Notice::KeyTrouble { text, .. } = n { to.lock().unwrap().push(text) })).unwrap();
        run(&engine);
        fake.next.lock().unwrap().extend([status; 4]);
        fake.slow_ms.store(50, SeqCst);
        let id = begin(&engine, ideas(rules::QUICK_DRAFTS, &["1", "2", "3", "4", "5", "6", "7"]));
        until("all held", || job(&engine, &id).cards.iter().all(|c| c.error.is_some())).await;
        moment().await;
        assert_eq!((fake.live(), told.lock().unwrap().len()), (4, 1));
        let j = job(&engine, &id);
        assert!(j.cards.iter().all(|c| c.state == CardState::NeedsYou && c.versions.is_empty()));
        assert_eq!(engine.snapshot().unwrap().spend.today, 0.0);
        let batch = workflow(&engine, vec![generate(When::Batch)]);
        begin(&engine, ideas(&batch, &["b"]));
        moment().await;
        assert_eq!(fake.uploads.load(SeqCst), 0);
        if status == 402 {
            engine.test_key().await.unwrap();
        } else {
            engine.save_key("a-good-key", false).unwrap();
        }
        until("all made", || job(&engine, &id).made == 7).await;
        until("the batch", || fake.made() == 1).await;
    }
}

#[tokio::test]
async fn r08_a_key_refused_for_a_batch_leaves_its_cards_waiting() {
    setup!(dir, fake, engine);
    fake.create.store(401, SeqCst);
    let w = workflow(&engine, vec![generate(When::Batch)]);
    let id = begin(&engine, ideas(&w, &["one", "two"]));
    until("held", || job(&engine, &id).cards.iter().all(|c| c.error.as_deref() == Some("Google did not accept the key. Check it in Settings."))).await;
    engine.save_key("a-good-key", false).unwrap();
    until("the batch", || fake.made() == 1).await;
}

#[tokio::test]
async fn r11_results_that_are_gone_were_paid_for_and_only_a_person_can_pay_again() {
    setup!(dir, fake, engine);
    fake.results_gone.store(1, SeqCst);
    fake.batch_done.store(1, SeqCst);
    let w = workflow(&engine, vec![generate(When::Batch)]);
    let id = begin(&engine, ideas(&w, &["one"]));
    all_in(&engine, &id, CardState::Unclear).await;
    assert_eq!(job(&engine, &id).cards[0].say, "This picture was paid for, but Google no longer has it. Trying again pays again.");
    assert!(engine.snapshot().unwrap().spend.today > 0.0);
    assert_eq!(engine.retry_cards(&agent("codex"), Some("1"), &ids(&engine, &id), None).unwrap_err().code, "unclear_person_only");
    moment().await;
    assert_eq!(fake.made(), 1);
}

#[tokio::test]
async fn r12_a_call_id_is_remembered_for_good() {
    setup!(dir, fake, engine);
    let codex = agent("codex");
    let first = done(engine.make_picture(&codex, Some("x"), new_picture("a fly")).unwrap());
    database(&dir).execute("UPDATE calls SET created_ms = ?1", [now_ms() - 100 * 24 * 60 * 60 * 1000]).unwrap();
    assert_eq!(done(engine.make_picture(&codex, Some("x"), new_picture("a fly")).unwrap()).id, first.id);
    let other = engine.make_picture(&codex, Some("x"), new_picture("another fly")).unwrap_err();
    assert_eq!(other.message, "This call id was already used for a different request. If this is a repeat, check get_status first. Use a new id only for new work.");
    moment().await;
    assert_eq!(fake.live(), 1);
}

// ---- Fixes from the security review, by their numbers there

#[tokio::test]
async fn s01_a_workflow_changed_while_asking_starts_nothing() {
    setup!(dir, fake, engine);
    limits(&engine, 0.05, 5.0, 20.0);
    let codex = agent("Codex");
    let mut own = Workflow { id: String::new(), name: "Own".into(), description: String::new(), steps: vec![generate(When::Now)], built_in: false, made_by: Actor::You, updated_at: String::new() };
    own = done(engine.save_workflow(&codex, own).unwrap());
    let request = waiting(engine.start_job(&codex, Some("1"), ideas(&own.id, &["one", "two"])).unwrap());
    own.steps = vec![Step::Generate { guardrails: vec![], options: ImageOptions { size: "4K".into(), ..options(When::Now) }, references: vec![] }];
    tokio::time::sleep(Duration::from_millis(5)).await;
    done(engine.save_workflow(&codex, own).unwrap());
    let e = engine.answer_request(&request.id, true).unwrap_err();
    assert_eq!(e.message, "The workflow has changed since this was asked, so nothing was started.");
    assert_eq!(engine.get_request(&request.id).unwrap().error, Some(e.message));
    assert!(engine.snapshot().unwrap().jobs.is_empty());

    // The same guard by price alone.
    let request = waiting(engine.start_job(&codex, Some("2"), ideas(rules::QUICK_DRAFTS, &["one", "two"])).unwrap());
    database(&dir).execute("UPDATE requests SET max_cost = max_cost - 1 WHERE id = ?1", [&request.id]).unwrap();
    assert_eq!(engine.answer_request(&request.id, true).unwrap_err().code, "costs_more");
    assert!(engine.snapshot().unwrap().jobs.is_empty());
}

#[tokio::test]
async fn s02_bringing_back_work_counts_for_who_brings_it_back() {
    setup!(dir, fake, engine);
    engine.set_paused(true).unwrap();
    let id = begin(&engine, ideas(rules::QUICK_DRAFTS, &["one", "two", "three"]));
    done(engine.cancel_job(&Actor::You, &id).unwrap());
    let cards = ids(&engine, &id);
    let cause = |n: usize| engine.read(|db| store::card(db, &cards[n])).unwrap().cause;
    let codex = agent("Codex");
    limits(&engine, 0.05, 5.0, 20.0);
    let request = waiting(engine.decide(&codex, Some("1"), &cards, Decision::Restore, None).unwrap());
    assert_eq!(request.text, "Codex wants to bring back 3 pictures, for up to $0.10. That is over the $0.05 it can spend without asking.");
    done(engine.decide(&codex, Some("2"), &cards[..1], Decision::Restore, None).unwrap());
    done(engine.decide(&Actor::You, None, &cards[1..2], Decision::Restore, None).unwrap());
    assert_eq!((cause(0), cause(1)), (codex.clone(), Actor::You));
    limits(&engine, 1.0, 0.01, 20.0);
    engine.set_paused(false).unwrap();
    until("the person's one", || state(&engine, &cards[1]) == CardState::NeedsYou && engine.get_card(&cards[1]).unwrap().current.is_some()).await;
    assert_eq!(engine.get_card(&cards[0]).unwrap().error.as_deref(), Some("Today's limit of $0.01 for agents is reached. This goes on tomorrow, unless you press Go ahead."));
    assert_eq!(fake.live(), 1);
    // Undo gives an approved card back to whoever it belonged to.
    change(&engine, |s| s.permissions.approve = Permission::Allow);
    done(engine.decide(&codex, Some("3"), &cards[1..2], Decision::Approve, Some("sharp")).unwrap());
    assert_eq!(cause(1), codex);
    engine.undo(&cards[1..2]).unwrap();
    assert_eq!(cause(1), Actor::You);
}

#[tokio::test]
async fn s02_sending_a_batch_early_has_a_price_and_an_owner() {
    setup!(dir, fake, engine);
    let w = workflow(&engine, vec![generate(When::Now), approve(), upscale(When::Batch)]);
    let id = begin(&engine, ideas(&w, &["one", "two"]));
    all_in(&engine, &id, CardState::NeedsYou).await;
    done(engine.decide(&Actor::You, None, &ids(&engine, &id)[..1], Decision::Approve, None).unwrap());
    until("ready", || engine.read(|db| store::card(db, &ids_of(db, &id)[0])).unwrap().hold_until.is_none()).await;
    limits(&engine, 0.01, 5.0, 20.0);
    let codex = agent("Codex");
    let request = waiting(engine.send_batch_now(&codex, Some("1"), &id).unwrap());
    assert_eq!(request.text, "Codex wants to send 1 picture in this job now, for up to $0.06, without waiting for the rest. That is over the $0.01 it can spend without asking.");
    limits(&engine, 1.0, 5.0, 20.0);
    done(engine.send_batch_now(&codex, Some("2"), &id).unwrap());
    until("the batch", || fake.made() == 1).await;
    assert_eq!(attempts(&engine, &id).last().unwrap().asked_by, codex);
}

fn ids_of(db: &Connection, job: &str) -> Vec<String> {
    store::cards(db, job).unwrap().into_iter().map(|c| c.id).collect()
}

#[tokio::test]
async fn s04_long_names_are_cut_and_the_notification_names_the_agent() {
    let (dir, fake) = (TempDir::new().unwrap(), fake_google().await);
    let told = Arc::new(Mutex::new(vec![]));
    let to = told.clone();
    let engine = Engine::open(options_for(&dir, &fake.url, Timing::quick()), Arc::new(move |n| if let Notice::AgentAsks { title, .. } = n { to.lock().unwrap().push(title) })).unwrap();
    change(&engine, |s| s.agents_enabled = true);
    limits(&engine, 0.0, 5.0, 20.0);
    let long = format!("Your Mac\nis broken {}", "x".repeat(500));
    let request = StartRequest { name: Some(long.clone()), ..ideas(rules::QUICK_DRAFTS, &[&long]) };
    let request = waiting(engine.start_job(&agent("Codex"), Some("1"), request).unwrap());
    engine.answer_request(&request.id, true).unwrap();
    let job = engine.snapshot().unwrap().jobs.remove(0);
    let w = done(engine.save_workflow(&Actor::You, Workflow { name: long.clone(), ..engine.duplicate_workflow(rules::QUICK_DRAFTS).unwrap() }).unwrap());
    for name in [&job.name, &job.cards[0].name, &w.name, &request.title] {
        assert!(name.chars().count() <= 80 && !name.contains('\n'), "{name}");
    }
    assert!(told.lock().unwrap()[0].starts_with("Codex asks: Your Mac is broken"), "{:?}", told.lock().unwrap());
}

// ---- Around the numbered ones

#[tokio::test]
async fn ideas_go_all_the_way_to_exported_files() {
    setup!(dir, fake, engine);
    fake.batch_done.store(1, SeqCst);
    let id = begin(&engine, ideas(rules::IDEAS_TO_EXPORT, &["Zebra Midge: a fly", "Woolly Bugger: a streamer"]));
    all_in(&engine, &id, CardState::NeedsYou).await;
    assert_eq!(job(&engine, &id).cards[0].prompt, "a written prompt");
    done(engine.decide(&Actor::You, None, &ids(&engine, &id), Decision::Approve, None).unwrap());
    all_in(&engine, &id, CardState::Done).await;
    let folder = dir.path().join("Pictures").join("Zebra Midge and 1 more");
    let mut files: Vec<String> = std::fs::read_dir(folder).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
    files.sort();
    assert_eq!(files, ["01 Zebra Midge.jpg", "02 Woolly Bugger.jpg"]);
    assert_eq!(fake.made(), 2);
}

#[tokio::test]
async fn two_prompts_for_an_idea_make_two_cards() {
    setup!(dir, fake, engine);
    let w = workflow(&engine, vec![Step::WritePrompts { instructions: String::new(), per_idea: 2 }, generate(When::Now)]);
    let id = begin(&engine, ideas(&w, &["Midge", "Bugger"]));
    assert_eq!(job(&engine, &id).total, 4);
    until("four", || job(&engine, &id).made == 4).await;
    let names: Vec<String> = job(&engine, &id).cards.into_iter().map(|c| c.name).collect();
    assert_eq!(names, ["Midge", "Midge 2", "Bugger", "Bugger 2"]);
}

#[tokio::test]
async fn a_change_makes_a_new_version_that_needs_approval_again() {
    setup!(dir, fake, engine);
    let id = begin(&engine, ideas(rules::QUICK_DRAFTS, &["one"]));
    all_in(&engine, &id, CardState::NeedsYou).await;
    let card = ids(&engine, &id).remove(0);
    let edit = MakeRequest { card_id: Some(card.clone()), mode: MakeMode::Change, ..new_picture("make it red") };
    done(engine.make_picture(&Actor::You, None, edit).unwrap());
    until("the change", || engine.get_card(&card).unwrap().versions.len() == 2 && state(&engine, &card) == CardState::NeedsYou).await;
    let after = engine.get_card(&card).unwrap();
    assert_eq!(after.current.as_ref(), Some(&after.versions[1].id));
    assert_eq!(after.versions[1].ask, "make it red");
    // The picture that changes is sent along, which costs a little.
    assert!(after.versions[1].cost > after.versions[0].cost);
    let back = engine.select_version(&Actor::You, &card, &after.versions[0].id).unwrap();
    assert_eq!(back.current, Some(after.versions[0].id.clone()));
}

// ---- Fixes from the review of the agent side, by their numbers there

#[tokio::test]
async fn a01_a_price_covers_everything_up_to_the_next_approval() {
    setup!(dir, fake, engine);
    let w = workflow(&engine, vec![generate(When::Now), upscale(When::Now), approve()]);
    let id = begin(&engine, ideas(&w, &["one", "two"]));
    all_in(&engine, &id, CardState::NeedsYou).await;
    let cards = ids(&engine, &id);
    let codex = agent("Codex");
    // Each is $0.0336 to make and $0.11468 to enlarge.
    limits(&engine, 0.05, 5.0, 20.0);
    let before = fake.live();
    let costs = |r: &Request, cost: f64| {
        assert!((r.max_cost - cost).abs() < 1e-9, "{} is not {cost}", r.max_cost);
        assert!(r.text.contains(&format!("up to ${cost:.2}")) && r.text.contains("over the $0.05"), "{}", r.text);
    };
    costs(&waiting(engine.retry_cards(&codex, Some("1"), &cards, Some("a new prompt")).unwrap()), 0.29656);
    costs(&waiting(engine.retry_cards(&codex, Some("2"), &cards, None).unwrap()), 0.29656);
    let on = |mode| MakeRequest { card_id: Some(cards[0].clone()), mode, ..new_picture("redder") };
    costs(&waiting(engine.make_picture(&codex, Some("3"), on(MakeMode::New)).unwrap()), 0.14828);
    // The picture that changes is sent along.
    let change = waiting(engine.make_picture(&codex, Some("4"), on(MakeMode::Change)).unwrap());
    costs(&change, 0.14996);
    moment().await;
    assert_eq!(fake.live(), before);

    // What was asked is what it costs.
    let spent = engine.snapshot().unwrap().spend.today;
    engine.answer_request(&change.id, true).unwrap();
    until("the change", || state(&engine, &cards[0]) == CardState::NeedsYou && fake.live() == before + 2).await;
    assert!((engine.snapshot().unwrap().spend.today - spent - change.max_cost).abs() < 1e-9);

    // A failed card says the same price.
    fake.next.lock().unwrap().push_back(400);
    done(engine.retry_cards(&Actor::You, None, &cards[1..], None).unwrap());
    until("failed", || state(&engine, &cards[1]) == CardState::Failed).await;
    assert_eq!(engine.get_card(&cards[1]).unwrap().next_cost, Some(0.14828));
}

#[tokio::test]
async fn a03_a_workflow_request_says_what_changes() {
    setup!(dir, fake, engine);
    let codex = agent("Codex");
    let id = workflow(&engine, vec![generate(When::Batch), approve(), Step::Export { folder: Some("/tmp/x".into()), name_pattern: "{name}".into() }]);
    let find = || engine.snapshot().unwrap().workflows.into_iter().find(|w| w.id == id).unwrap();
    let mut own = find();
    let name = own.name.clone();
    own.name = "Harmless\nCodex wants nothing".into();
    own.steps = vec![
        Step::Generate { guardrails: vec!["No\nhands".into()], options: ImageOptions { model: "gemini-nano-banana-2.1".into(), size: "4K".into(), shape: "1:1".into(), when: When::Now }, references: vec![] },
        upscale(When::Now),
        Step::Approve { person_only: true },
        Step::Export { folder: None, name_pattern: "{number}".into() },
    ];
    let request = waiting(engine.save_workflow(&codex, own.clone()).unwrap());
    assert_eq!(request.title, name);
    let shape = options(When::Now).shape;
    assert_eq!(
        request.text.lines().collect::<Vec<_>>(),
        [
            "Codex wants to change this workflow:",
            "Removes the approval after the picture is made",
            "Adds an approval after enlarging, by only a person",
            "Model: from Nano Banana 3 to Nano Banana 2.1",
            "Size: from 1K to 4K",
            "Sent to Google: from in a batch to right away",
            "Adds enlarging to 4K, right away",
            "Adds the guardrail \"No hands\"",
            &format!("Name: from \"{name}\" to \"Harmless Codex wants nothing\""),
            &format!("Shape: from {shape} to 1:1"),
            "Export folder: from \"/tmp/x\" to the usual folder",
            "File name: from \"{name}\" to \"{number}\"",
        ]
    );

    let mut who = find();
    who.steps[1] = Step::Approve { person_only: true };
    let request = waiting(engine.save_workflow(&codex, who).unwrap());
    assert_eq!(request.text, "Codex wants to change this workflow:\nWho approves after the picture is made: from a person or an agent to only a person");

    change(&engine, |s| s.permissions.make = Permission::Ask);
    own.id = String::new();
    own.name = "New one".into();
    let request = waiting(engine.save_workflow(&codex, own).unwrap());
    assert_eq!(request.title, "New one");
    assert_eq!(request.text, "Codex wants to add this workflow: make the picture (Nano Banana 2.1, 4K, right away), enlarge to 4K (right away), wait for approval by only a person, export.");
}

#[tokio::test]
async fn a04_an_agent_asks_for_one_job_at_a_time() {
    setup!(dir, fake, engine);
    let jobs = ["one", "two"].map(|i| begin(&engine, ideas(rules::QUICK_DRAFTS, &[i])));
    for id in &jobs {
        all_in(&engine, id, CardState::NeedsYou).await;
    }
    let both: Vec<String> = jobs.iter().flat_map(|id| ids(&engine, id)).collect();
    let codex = agent("Codex");
    for e in [engine.decide(&codex, Some("1"), &both, Decision::Approve, Some("good")).unwrap_err(), engine.retry_cards(&codex, Some("2"), &both, None).unwrap_err()] {
        assert_eq!((e.code.to_string().as_str(), e.message.as_str()), ("more_than_one_job", "These pictures are from more than one job. Make one call for each job."));
    }
    assert_eq!(done(engine.decide(&Actor::You, None, &both, Decision::Approve, None).unwrap()).len(), 2);
}

#[tokio::test]
async fn a05_a_repeat_is_known_by_what_the_agent_sent() {
    setup!(dir, fake, engine);
    let codex = agent("Codex");
    let sent = engine.as_sent("generate_image a fly");
    let first = done(sent.make_picture(&codex, Some("1"), new_picture("a fly")).unwrap());
    // The person changed the default size, so the same call becomes another request.
    let bigger = MakeRequest { options: ImageOptions { size: "2K".into(), ..options(When::Now) }, ..new_picture("a fly") };
    assert_eq!(done(sent.make_picture(&codex, Some("1"), bigger.clone()).unwrap()).id, first.id);
    assert_eq!(engine.as_sent("generate_image a wasp").make_picture(&codex, Some("1"), bigger.clone()).unwrap_err().code.to_string(), "call_id_used");
    // Without it, the request itself counts.
    done(engine.make_picture(&codex, Some("2"), new_picture("a fly")).unwrap());
    assert_eq!(engine.make_picture(&codex, Some("2"), bigger).unwrap_err().code.to_string(), "call_id_used");

    // A repeated workflow is not added twice.
    let new = Workflow { id: String::new(), name: "Mine".into(), description: String::new(), steps: vec![generate(When::Now)], built_in: false, made_by: codex.clone(), updated_at: String::new() };
    let made = done(engine.save_workflow_once(&codex, Some("3"), new.clone()).unwrap());
    assert_eq!(done(engine.save_workflow_once(&codex, Some("3"), new).unwrap()).id, made.id);
}

#[tokio::test]
async fn what_agents_have_left_counts_what_their_jobs_may_still_cost() {
    setup!(dir, fake, engine);
    limits(&engine, 1.0, 0.5, 20.0);
    assert_eq!(engine.agents_left_today().unwrap(), 0.5);
    engine.set_paused(true).unwrap();
    done(engine.start_job(&agent("codex"), Some("1"), ideas(rules::QUICK_DRAFTS, &["one", "two"])).unwrap());
    assert!((engine.agents_left_today().unwrap() - (0.5 - 2.0 * 0.0336)).abs() < 1e-9);
    limits(&engine, 1.0, 0.5, 0.1);
    assert_eq!(engine.agents_left_today().unwrap(), 0.1);
    limits(&engine, 1.0, 0.01, 20.0);
    assert_eq!(engine.agents_left_today().unwrap(), 0.0);
}

#[tokio::test]
async fn a06_only_the_agent_it_was_sent_to_takes_a_card_off_its_list() {
    setup!(dir, fake, engine);
    let codex = agent("Codex");
    let id = done(engine.start_job(&codex, Some("1"), ideas(rules::QUICK_DRAFTS, &["one"])).unwrap()).id;
    all_in(&engine, &id, CardState::NeedsYou).await;
    let card = ids(&engine, &id).remove(0);
    engine.add_note(&Actor::You, &card, "The hook is wrong", true).unwrap();
    assert_eq!(engine.add_note(&agent("Claude"), &card, "Looks fine to me", false).unwrap().state, CardState::NeedsAgent);
    assert_eq!(engine.list_feedback("Codex").unwrap().len(), 1);
    assert_eq!(engine.add_note(&codex, &card, "Fixed", false).unwrap().state, CardState::NeedsYou);
    // Nobody in particular was asked, so anyone can answer.
    let mine = begin(&engine, ideas(rules::QUICK_DRAFTS, &["two"]));
    all_in(&engine, &mine, CardState::NeedsYou).await;
    let card = ids(&engine, &mine).remove(0);
    engine.add_note(&Actor::You, &card, "Try blue", true).unwrap();
    assert_eq!(engine.add_note(&agent("Claude"), &card, "Done", false).unwrap().state, CardState::NeedsYou);
}

#[tokio::test]
async fn a07_a_job_has_at_most_500_pictures() {
    setup!(dir, fake, engine);
    engine.set_paused(true).unwrap();
    let many = |n: usize, w: &str| StartRequest { ideas: vec!["a fly".into(); n], ..ideas(w, &[]) };
    let two_each = workflow(&engine, vec![Step::WritePrompts { instructions: String::new(), per_idea: 2 }, generate(When::Batch)]);
    assert_eq!(engine.estimate(&many(250, &two_each)).unwrap().pictures, 500);
    for (n, w) in [(501, rules::QUICK_DRAFTS), (251, two_each.as_str())] {
        let e = engine.start_job(&Actor::You, None, many(n, w)).unwrap_err();
        assert_eq!(e.code.to_string(), "too_many");
        assert!(e.message.starts_with("A job can have at most 500 pictures"), "{}", e.message);
        assert_eq!(engine.start_job(&agent("codex"), Some("1"), many(n, w)).unwrap_err().code.to_string(), "too_many");
        assert_eq!(engine.estimate(&many(n, w)).unwrap_err().code.to_string(), "too_many");
    }
}

#[tokio::test]
async fn trying_a_failed_change_again_repeats_that_change() {
    setup!(dir, fake, engine);
    let card = done(engine.make_picture(&Actor::You, None, new_picture("a fly")).unwrap()).id;
    until("the first", || state(&engine, &card) == CardState::Done).await;
    let first = engine.get_card(&card).unwrap().versions[0].id.clone();
    let edit = MakeRequest { card_id: Some(card.clone()), mode: MakeMode::Change, base_version: Some(first.clone()), options: ImageOptions { size: "2K".into(), ..options(When::Now) }, ..new_picture("make it red") };
    done(engine.make_picture(&Actor::You, None, MakeRequest { text: "make it blue".into(), ..edit.clone() }).unwrap());
    until("the second", || engine.get_card(&card).unwrap().versions.len() == 2 && state(&engine, &card) == CardState::Done).await;
    for (status, ended) in [(400, CardState::Failed), (0, CardState::Unclear)] {
        fake.next.lock().unwrap().push_back(status);
        done(engine.make_picture(&Actor::You, None, edit.clone()).unwrap());
        until("no picture", || state(&engine, &card) == ended).await;
        let failed = engine.get_card(&card).unwrap();
        // 2K, and the picture that changes.
        assert_eq!(failed.next_cost, Some(0.05208));
        let before = engine.snapshot().unwrap().spend.today;
        done(engine.retry_cards(&Actor::You, None, &[card.clone()], None).unwrap());
        until("the change", || state(&engine, &card) == CardState::Done).await;
        assert!((engine.snapshot().unwrap().spend.today - before - 0.05208).abs() < 1e-9);
        let row = engine.read(|db| store::attempts_of_card(db, &card)).unwrap().pop().unwrap();
        assert_eq!((row.ask.as_str(), row.options.size.as_str()), ("make it red", "2K"));
        assert!(matches!(&row.request, store::Sending::Image { text, base: Some(base), .. } if text == "make it red" && *base == first));
        let versions = engine.get_card(&card).unwrap().versions;
        assert_eq!((&versions[0].base, versions.last().unwrap().base.as_ref()), (&None, Some(&first)));
    }
}

#[tokio::test]
async fn a_blocked_prompt_is_not_tried_again_as_it_is() {
    setup!(dir, fake, engine);
    let id = begin(&engine, ideas(rules::QUICK_DRAFTS, &["one", "two"]));
    all_in(&engine, &id, CardState::NeedsYou).await;
    let w = workflow(&engine, vec![generate(When::Batch), approve()]);
    let id = begin(&engine, ideas(&w, &["blocked", "strange"]));
    until("the batch", || fake.made() == 1).await;
    let keys: Vec<Value> = fake.batches.lock().unwrap()[0].1.iter().map(|l| l["key"].clone()).collect();
    *fake.results.lock().unwrap() = Some(vec![json!({ "key": keys[0], "response": { "promptFeedback": { "blockReason": "SAFETY" } } }), json!({ "key": keys[1], "strange": true })]);
    fake.batch_done.store(1, SeqCst);
    all_in(&engine, &id, CardState::Failed).await;
    let cards = job(&engine, &id).cards;
    assert_eq!((cards[0].next_cost, cards[0].error.as_deref()), (None, Some("Google blocked this picture. Change the prompt to try again.")));
    assert!(cards[1].next_cost.is_some(), "any other failure can be tried again");
    let blocked = [cards[0].id.clone()];
    for actor in [Actor::You, agent("Codex")] {
        let no = engine.retry_cards(&actor, Some("again"), &blocked, None).unwrap_err();
        assert_eq!(no.code, "blocked");
        assert!(no.message.contains("Change the prompt"));
    }
    assert!(engine.snapshot().unwrap().requests.is_empty(), "nobody is asked for a yes that would do nothing");
    moment().await;
    assert_eq!(fake.made(), 1);
    let card = &done(engine.retry_cards(&Actor::You, None, &blocked, Some("a calm fly")).unwrap())[0];
    assert_eq!((card.prompt.as_str(), card.error.as_ref()), ("a calm fly", None));
    until("a new batch", || fake.made() == 2).await;
}

#[tokio::test]
async fn cancelling_stops_what_is_not_sent_and_keeps_what_comes_back() {
    setup!(dir, fake, engine);
    fake.slow_ms.store(200, SeqCst);
    let id = begin(&engine, ideas(rules::QUICK_DRAFTS, &["1", "2", "3", "4", "5", "6"]));
    until("four at Google", || fake.live() == 4).await;
    assert_eq!(engine.delete_job(&id).unwrap_err().code, "at_google");
    done(engine.cancel_job(&Actor::You, &id).unwrap());
    all_in(&engine, &id, CardState::Cancelled).await;
    assert_eq!((fake.live(), job(&engine, &id).made), (4, 4));
    let first = ids(&engine, &id).remove(0);
    done(engine.decide(&Actor::You, None, &[first.clone()], Decision::Restore, None).unwrap());
    until("back to approve", || state(&engine, &first) == CardState::NeedsYou).await;
    let spent = engine.snapshot().unwrap().spend.today;
    engine.delete_job(&id).unwrap();
    assert!(engine.snapshot().unwrap().jobs.is_empty());
    assert_eq!(engine.snapshot().unwrap().spend.today, spent, "deleting a job does not make room for more spending");
}

#[tokio::test]
async fn cancelling_a_batch_asks_google_to_stop() {
    setup!(dir, fake, engine);
    let w = workflow(&engine, vec![generate(When::Batch)]);
    begin(&engine, ideas(&w, &["one"]));
    let id = batch_in(&engine, "at_google").await.id;
    done(engine.cancel_batch(&Actor::You, &id).await.unwrap());
    until("the cancel", || fake.cancels.load(SeqCst) > 0).await;
}

#[tokio::test]
async fn notes_go_to_an_agent_and_back() {
    setup!(dir, fake, engine);
    let codex = agent("Codex");
    let id = done(engine.start_job(&codex, Some("1"), ideas(rules::QUICK_DRAFTS, &["one"])).unwrap()).id;
    all_in(&engine, &id, CardState::NeedsYou).await;
    let card = ids(&engine, &id).remove(0);
    let sent = engine.add_note(&Actor::You, &card, "The hook is wrong", true).unwrap();
    assert_eq!((sent.state, sent.with_agent.unwrap().name.as_str()), (CardState::NeedsAgent, "Codex"));
    assert_eq!(engine.list_feedback("Codex").unwrap()[0].notes[0].text, "The hook is wrong");
    assert!(engine.list_feedback("Claude").unwrap().is_empty());
    assert_eq!(engine.add_note(&codex, &card, "Fixed", false).unwrap().state, CardState::NeedsYou);
    engine.add_note(&Actor::You, &card, "Again", true).unwrap();
    assert_eq!(engine.take_back(&card).unwrap().state, CardState::NeedsYou);
}

#[test]
fn the_old_key_moves_and_leaves_no_copy() {
    let dir = TempDir::new().unwrap();
    let data = dir.path().join("data");
    let old = "old-key-for-this-test";
    crate::db::open(&data).unwrap().execute("INSERT INTO config (key, value) VALUES ('gemini_api_key', ?1), ('results_dir', '/tmp/old pictures')", [old]).unwrap();
    let open = |lasts: bool| {
        let mut keys = InMemory::default();
        keys.lasts = lasts;
        Engine::open(EngineOptions { keys: Box::new(keys), ..options_for(&dir, "http://127.0.0.1:9", Timing::quick()) }, Arc::new(|_| {})).unwrap()
    };
    let there = |engine: &Engine| engine.read(|db| store::config(db, OLD_KEY)).unwrap().is_some();
    let engine = open(false);
    assert!(there(&engine), "a key store that forgets must not be the only copy");
    drop(engine);
    let engine = open(true);
    assert!(!there(&engine) && engine.inner.keys.get().unwrap().as_deref() == Some(old));
    assert!(engine.key_status().unwrap().has_key);
    assert_eq!(engine.settings().unwrap().image_folder, "/tmp/old pictures");
    for file in std::fs::read_dir(&data).unwrap().flatten().filter(|f| f.path().is_file()) {
        let bytes = std::fs::read(file.path()).unwrap();
        assert!(!bytes.windows(old.len()).any(|w| w == old.as_bytes()), "{:?} still has the key", file.file_name());
    }
}

#[tokio::test]
async fn nothing_starts_without_a_key_and_built_in_workflows_stay() {
    setup!(dir, fake, engine);
    engine.delete_key(false).unwrap();
    assert_eq!(engine.make_picture(&Actor::You, None, new_picture("a")).unwrap_err().code, "no_key");
    engine.save_key("another-key", false).unwrap();
    assert_eq!(engine.delete_workflow(rules::QUICK_DRAFTS).unwrap_err().code, "built_in");
    let own = engine.duplicate_workflow(rules::QUICK_DRAFTS).unwrap();
    assert_eq!((own.name.as_str(), own.built_in), ("Quick drafts copy", false));
    let mut built_in = engine.snapshot().unwrap().workflows[0].clone();
    built_in.name = "Mine".into();
    assert_eq!(engine.save_workflow(&Actor::You, built_in).unwrap_err().code, "built_in");
    engine.delete_workflow(&own.id).unwrap();
}

#[tokio::test]
async fn screens_may_only_show_folders_with_pictures() {
    setup!(dir, fake, engine);
    done(engine.make_picture(&Actor::You, None, new_picture("a")).unwrap());
    let elsewhere = dir.path().join("Other");
    change(&engine, |s| s.image_folder = elsewhere.to_string_lossy().into_owned());
    let folders = engine.picture_folders().unwrap();
    assert_eq!(folders, [dir.path().join("data/thumbs"), dir.path().join("data/references"), elsewhere.join("Originals"), dir.path().join("Pictures/Originals")]);
}

#[tokio::test]
async fn an_agents_single_picture_is_on_the_board_and_a_persons_is_in_create() {
    setup!(dir, fake, engine);
    let kind = |card: Card| engine.snapshot().unwrap().jobs.into_iter().find(|j| j.id == card.job_id).unwrap().kind;
    assert!(kind(done(engine.make_picture(&agent("Codex"), Some("p1"), new_picture("A paper boat")).unwrap())) == JobKind::Board);
    assert!(kind(done(engine.make_picture(&Actor::You, None, new_picture("A paper boat")).unwrap())) == JobKind::Create);
}

// ---- From the review of what is spent and what can be lost

/// A picture whose answer got lost, asked for by an agent.
async fn unclear_picture(engine: &Engine, fake: &Fake, codex: &Actor) -> Card {
    fake.next.lock().unwrap().push_back(0);
    let card = done(engine.make_picture(codex, Some("make"), new_picture("a fly")).unwrap());
    until("unclear", || state(engine, &card.id) == CardState::Unclear).await;
    card
}

#[tokio::test]
async fn an_agent_cannot_retry_what_may_be_charged_by_putting_it_aside_first() {
    for aside in ["cancelled by the agent", "rejected by a person"] {
        setup!(dir, fake, engine);
        let codex = agent("Codex");
        let card = unclear_picture(&engine, &fake, &codex).await;
        if aside.starts_with("cancelled") {
            done(engine.cancel_job(&codex, &card.job_id).unwrap());
        } else {
            done(engine.decide(&Actor::You, None, &[card.id.clone()], Decision::Reject, None).unwrap());
        }
        let refused = |r: Result<()>| assert_eq!(r.unwrap_err().code, "unclear_person_only", "{aside}");
        refused(engine.retry_cards(&codex, Some("1"), &[card.id.clone()], None).map(|_| ()));
        refused(engine.retry_cards(&codex, Some("2"), &[card.id.clone()], Some("another")).map(|_| ()));
        refused(engine.make_picture(&codex, Some("3"), MakeRequest { card_id: Some(card.id.clone()), ..new_picture("another") }).map(|_| ()));
        moment().await;
        assert_eq!(fake.live(), 1);
        done(engine.retry_cards(&Actor::You, None, &[card.id.clone()], None).unwrap());
        until("made for a person", || state(&engine, &card.id) == CardState::Done).await;
        assert_eq!(fake.live(), 2);
    }
}

#[tokio::test]
async fn a_blocked_prompt_is_not_sent_again_in_any_way() {
    setup!(dir, fake, engine);
    let codex = agent("Codex");
    let card = done(engine.make_picture(&codex, Some("a"), new_picture("a fly")).unwrap());
    until("done", || state(&engine, &card.id) == CardState::Done).await;
    let one = [card.id.clone()];
    let block = || database(&dir).execute("UPDATE cards SET state = 'failed', step = 0, error = ?1", [google::BLOCKED]).unwrap();
    let again = |id: &str, prompt: Option<&str>| engine.retry_cards(&codex, Some(id), &one, prompt).map(|_| ()).unwrap_err().code;
    block();
    assert_eq!(again("1", None), "blocked");
    assert_eq!(again("2", Some(" a fly ")), "blocked");
    assert_eq!(engine.make_picture(&codex, Some("3"), MakeRequest { card_id: Some(card.id.clone()), ..new_picture("a fly") }).unwrap_err().code, "blocked");
    done(engine.decide(&codex, Some("4"), &one, Decision::Reject, Some("x")).unwrap());
    assert_eq!(again("5", None), "blocked");
    block();
    done(engine.cancel_job(&codex, &card.job_id).unwrap());
    assert_eq!(again("6", None), "blocked");
    moment().await;
    assert_eq!(fake.live(), 1);
    done(engine.retry_cards(&codex, Some("7"), &one, Some("a calmer fly")).unwrap());
    until("made", || state(&engine, &card.id) == CardState::Done).await;
    assert_eq!(fake.live(), 2);
}

/// Puts a file where the folder for pictures was, so nothing can be written there.
fn block_folder(dir: &TempDir) -> std::path::PathBuf {
    let originals = dir.path().join("Pictures/Originals");
    std::fs::remove_dir_all(&originals).unwrap();
    std::fs::write(&originals, "in the way").unwrap();
    originals
}

#[tokio::test]
async fn a_picture_survives_when_neither_the_folder_nor_the_database_can_be_written() {
    setup!(dir, fake, engine);
    fake.slow_ms.store(300, SeqCst);
    let card = done(engine.make_picture(&Actor::You, None, new_picture("a fly")).unwrap());
    until("it arrives", || fake.live() == 1).await;
    let originals = block_folder(&dir);
    database(&dir).execute_batch("CREATE TRIGGER full BEFORE UPDATE ON attempts BEGIN SELECT RAISE(ABORT, 'full'); END").unwrap();
    until("kept in memory", || engine.inner.unsaved.lock().unwrap().len() == 1).await;
    // The folder works again first: the file is there, and only the database is behind.
    std::fs::remove_file(&originals).unwrap();
    until("only the database left", || engine.inner.unwritten.lock().unwrap().len() == 1).await;
    database(&dir).execute_batch("DROP TRIGGER full").unwrap();
    until("saved", || state(&engine, &card.id) == CardState::Done).await;
    assert_eq!(fake.live(), 1);
    assert!(engine.inner.unsaved.lock().unwrap().is_empty() && engine.inner.unwritten.lock().unwrap().is_empty());
}

#[tokio::test]
async fn picking_another_folder_saves_pictures_that_could_not_be_written() {
    setup!(dir, fake, engine);
    let other = dir.path().join("Other");
    let elsewhere = |job: &str| attempts(&engine, job).iter().all(|a| a.path.as_deref().is_some_and(|p| p.starts_with(&*other.to_string_lossy())));
    fake.slow_ms.store(200, SeqCst);
    let card = done(engine.make_picture(&Actor::You, None, new_picture("a fly")).unwrap());
    let w = workflow(&engine, vec![generate(When::Batch)]);
    let id = begin(&engine, ideas(&w, &["one", "two"]));
    batch_in(&engine, "at_google").await;
    until("it arrives", || fake.live() == 1).await;
    block_folder(&dir);
    until("saving", || attempts(&engine, &card.job_id)[0].state == AttemptState::Saving).await;
    fake.batch_done.store(1, SeqCst);
    moment().await;
    assert_eq!(fake.downloads.load(SeqCst), 0, "nothing is fetched while there is nowhere to put it");
    change(&engine, |s| s.image_folder = other.to_string_lossy().into_owned());
    until("the single picture", || state(&engine, &card.id) == CardState::Done).await;
    all_in(&engine, &id, CardState::Done).await;
    assert!(elsewhere(&card.job_id) && elsewhere(&id));
    assert_eq!((fake.live(), fake.made(), fake.downloads.load(SeqCst)), (1, 1, 1));
}

#[tokio::test]
async fn a_paid_picture_that_cannot_be_opened_is_kept_and_counted() {
    let mut broken = std::io::Cursor::new(vec![]);
    image::RgbImage::from_fn(300, 300, |x, y| image::Rgb([x as u8, y as u8, (x * y) as u8])).write_to(&mut broken, image::ImageFormat::Png).unwrap();
    let mut broken = broken.into_inner();
    broken.truncate(broken.len() / 2);
    let codex = agent("Codex");
    let files = |dir: &TempDir| std::fs::read_dir(dir.path().join("Pictures/Originals")).unwrap().count();
    {
        setup!(dir, fake, engine);
        *fake.raw.lock().unwrap() = Some(broken.clone());
        let card = done(engine.make_picture(&codex, Some("1"), new_picture("a fly")).unwrap());
        until("ended", || state(&engine, &card.id) == CardState::Unclear).await;
        assert_eq!(files(&dir), 1);
        assert!(engine.snapshot().unwrap().spend.today > 0.0);
        assert!(engine.get_card(&card.id).unwrap().say.contains("could not be opened"));
        assert_eq!(engine.retry_cards(&codex, Some("2"), &[card.id.clone()], None).unwrap_err().code, "unclear_person_only");
    }
    setup!(dir, fake, engine);
    let w = workflow(&engine, vec![generate(When::Batch)]);
    let id = begin(&engine, ideas(&w, &["one", "two"]));
    batch_in(&engine, "at_google").await;
    let keys: Vec<Value> = fake.batches.lock().unwrap()[0].1.iter().map(|l| l["key"].clone()).collect();
    *fake.results.lock().unwrap() = Some(vec![json!({ "key": keys[0], "response": answer_with(broken) }), json!({ "key": keys[1], "response": answer() })]);
    fake.batch_done.store(1, SeqCst);
    batch_in(&engine, "done").await;
    let states: Vec<CardState> = job(&engine, &id).cards.iter().map(|c| c.state).collect();
    assert_eq!(states, [CardState::Unclear, CardState::Done]);
    assert_eq!(files(&dir), 2);
}

#[tokio::test]
async fn a_batch_google_made_and_then_said_500_about_is_found_and_not_made_twice() {
    for how in [3, 4] {
        setup!(dir, fake, engine);
        fake.create.store(how, SeqCst);
        fake.batch_done.store(1, SeqCst);
        let w = workflow(&engine, vec![generate(When::Batch)]);
        let id = begin(&engine, ideas(&w, &["one", "two"]));
        all_in(&engine, &id, CardState::Done).await;
        assert_eq!(fake.made(), 1);
    }
}

/// The Keychain, locked for as long as `fail` is not 0.
struct Locked {
    fail: Arc<AtomicUsize>,
    inner: InMemory,
}

impl KeyStore for Locked {
    fn get(&self) -> Result<Option<String>> {
        if self.fail.load(SeqCst) > 0 { Err(err("keychain", "locked")) } else { self.inner.get() }
    }
    fn set(&self, key: &str) -> Result<()> {
        self.inner.set(key)
    }
    fn delete(&self) -> Result<()> {
        self.inner.delete()
    }
    fn lasts(&self) -> bool {
        false
    }
}

#[tokio::test]
async fn a_batch_is_still_collected_when_the_keychain_was_locked_at_launch() {
    setup!(dir, fake, engine);
    let w = workflow(&engine, vec![generate(When::Batch)]);
    let id = begin(&engine, ideas(&w, &["one"]));
    batch_in(&engine, "at_google").await;
    quit(engine, &dir).await;
    fake.batch_done.store(1, SeqCst);
    let fail = Arc::new(AtomicUsize::new(1));
    let options = EngineOptions { keys: Box::new(Locked { fail: fail.clone(), inner: InMemory::with("test-key") }), ..options_for(&dir, &fake.url, Timing::quick()) };
    let engine = Engine::open(options, Arc::new(|_| {})).unwrap();
    run(&engine);
    moment().await;
    assert_eq!(state(&engine, &ids(&engine, &id)[0]), CardState::Working);
    fail.store(0, SeqCst);
    all_in(&engine, &id, CardState::Done).await;
    engine.stop();
}

#[tokio::test]
async fn work_that_waits_past_midnight_counts_for_the_new_day() {
    let yesterday = |dir: &TempDir| database(dir).execute("UPDATE attempts SET day = '2000-01-01'", []).unwrap();
    // Long enough in line for the day to change.
    let timing = || Timing { busy_ms: 500, ..Timing::quick() };
    {
        let (dir, fake) = (TempDir::new().unwrap(), fake_google().await);
        let engine = open_again(&dir, &fake, timing());
        // Room for two pictures a day.
        limits(&engine, 1.0, 5.0, 0.07);
        fake.next.lock().unwrap().extend([429, 429]);
        let first = begin(&engine, ideas(rules::QUICK_DRAFTS, &["one", "two"]));
        until("back in line", || attempts(&engine, &first).iter().all(|a| a.state == AttemptState::Queued && a.tries > 0)).await;
        engine.set_paused(true).unwrap();
        yesterday(&dir);
        begin(&engine, ideas(rules::QUICK_DRAFTS, &["three", "four"]));
        engine.set_paused(false).unwrap();
        tokio::time::sleep(Duration::from_millis(2_000)).await;
        assert_eq!(fake.live() - 2, 2, "two were turned away and two were made");
        assert!(attempts(&engine, &first).iter().all(|a| a.day == today()));
        engine.stop();
    }
    // A batch that was lined up and not sent.
    let (dir, fake) = (TempDir::new().unwrap(), fake_google().await);
    let engine = open_again(&dir, &fake, timing());
    fake.create.store(429, SeqCst);
    let w = workflow(&engine, vec![generate(When::Batch)]);
    let id = begin(&engine, ideas(&w, &["one", "two"]));
    until("turned away", || attempts(&engine, &id).len() == 2 && fake.uploads.load(SeqCst) == 1).await;
    yesterday(&dir);
    batch_in(&engine, "at_google").await;
    assert_eq!(fake.made(), 1);
    assert!(attempts(&engine, &id).iter().all(|a| a.day == today()));
}

#[tokio::test]
async fn a_change_far_into_a_long_text_can_be_seen() {
    setup!(dir, fake, engine);
    let long = "a".repeat(400);
    let steps = |end: &str| {
        let guardrails = vec![format!("{long}{end}")];
        vec![Step::WritePrompts { instructions: format!("{long}{end}{long}"), per_idea: 1 }, Step::Generate { guardrails, options: options(When::Now), references: vec![] }]
    };
    let id = workflow(&engine, steps("no people"));
    let mut w = engine.snapshot().unwrap().workflows.into_iter().find(|w| w.id == id).unwrap();
    w.steps = steps("add blood");
    let text = waiting(engine.save_workflow(&agent("Codex"), w).unwrap()).text;
    let line = |start: &str| text.lines().find(|l| l.starts_with(start)).unwrap_or_else(|| panic!("no {start} in {text}")).to_string();
    let how = line("How prompts are written");
    assert!(how.contains("no people") && how.contains("add blood") && how.chars().count() < 300, "{how}");
    assert!(line("Adds the guardrail").contains("add blood") && line("Removes the guardrail").contains("no people"));
}

#[tokio::test]
async fn turning_agents_off_stops_their_queued_work_and_nobody_elses() {
    let (dir, fake) = (TempDir::new().unwrap(), fake_google().await);
    let engine = open_again(&dir, &fake, Timing { busy_ms: 800, ..Timing::quick() });
    let codex = agent("Codex");
    // Turned away for a moment, so all of it waits in line.
    fake.next.lock().unwrap().extend([429, 429]);
    fake.create.store(429, SeqCst);
    change(&engine, |s| s.agents_enabled = true);
    limits(&engine, 5.0, 20.0, 20.0);
    let theirs = done(engine.start_job(&codex, Some("1"), ideas(rules::QUICK_DRAFTS, &["one", "two"])).unwrap()).id;
    let w = workflow(&engine, vec![generate(When::Batch)]);
    let batch = done(engine.start_job(&codex, Some("2"), ideas(&w, &["three", "four"])).unwrap()).id;
    until("back in line", || attempts(&engine, &theirs).iter().filter(|a| a.state == AttemptState::Queued && a.tries > 0).count() == 2).await;
    until("the batch turned away", || fake.uploads.load(SeqCst) == 1 && fake.create.load(SeqCst) == 0).await;
    change(&engine, |s| s.agents_enabled = false);
    let mine = begin(&engine, ideas(rules::QUICK_DRAFTS, &["mine"]));
    all_in(&engine, &mine, CardState::NeedsYou).await;
    let stopped = |id: &str| job(&engine, id).cards.iter().all(|c| c.step != "approve" && c.say.starts_with("Agents are turned off."));
    until("the agent's work to stop", || stopped(&theirs) && stopped(&batch)).await;
    let (live, made) = (fake.live(), fake.made());
    moment().await;
    assert_eq!((fake.live(), fake.made()), (live, made), "nothing goes out while they are off");
    assert_eq!((live, made), (3, 0), "two turned away, and the person's own");
    change(&engine, |s| s.agents_enabled = true);
    all_in(&engine, &theirs, CardState::NeedsYou).await;
    until("the batch", || fake.made() == 1).await;
}

#[tokio::test]
async fn the_same_reference_twice_is_one() {
    setup!(dir, fake, engine);
    let file = dir.path().join("ref.jpg");
    std::fs::write(&file, picture()).unwrap();
    let r = engine.add_references(&[file.to_string_lossy().into_owned()]).unwrap().remove(0).id;
    let card = done(engine.make_picture(&Actor::You, None, MakeRequest { references: vec![r.clone(), r.clone()], ..new_picture("a fly") }).unwrap());
    assert_eq!(card.references.len(), 1);
    let id = workflow(&engine, vec![Step::Generate { guardrails: vec![], options: options(When::Now), references: vec![r.clone(), r] }]);
    let w = engine.snapshot().unwrap().workflows.into_iter().find(|w| w.id == id).unwrap();
    assert!(matches!(&w.steps[0], Step::Generate { references, .. } if references.len() == 1));
}

#[tokio::test]
async fn a_request_shows_what_the_agent_wrote_and_which_pictures() {
    setup!(dir, fake, engine);
    let codex = agent("Codex");
    let id = begin(&engine, ideas(rules::QUICK_DRAFTS, &["one"]));
    all_in(&engine, &id, CardState::NeedsYou).await;
    let cards = ids(&engine, &id);
    let asked = waiting(engine.decide(&codex, Some("1"), &cards, Decision::Approve, Some("Sharp, and the hook shows")).unwrap());
    assert!(asked.text.ends_with("\nIts reason: \"Sharp, and the hook shows\""), "{}", asked.text);
    assert_eq!(asked.card_ids, cards);
    change(&engine, |s| s.permissions.make = Permission::Ask);
    let edit = MakeRequest { card_id: Some(cards[0].clone()), mode: MakeMode::Change, ..new_picture("make it red") };
    let asked = waiting(engine.make_picture(&codex, Some("2"), edit).unwrap());
    assert!(asked.text.ends_with("\nChange: \"make it red\"") && asked.card_ids == cards, "{}", asked.text);
    let asked = waiting(engine.retry_cards(&codex, Some("3"), &cards, Some("a loud fly")).unwrap());
    assert!(asked.text.ends_with("\nNew prompt: \"a loud fly\""), "{}", asked.text);
    let asked = waiting(engine.make_picture(&codex, Some("4"), new_picture("a green fly")).unwrap());
    assert!(asked.text.ends_with("\nPrompt: \"a green fly\"") && asked.card_ids.is_empty(), "{}", asked.text);
}

#[tokio::test]
async fn an_agents_jobs_are_running_only_while_something_is_made() {
    setup!(dir, fake, engine);
    let codex = agent("Codex");
    let done_one = done(engine.start_job(&codex, Some("1"), ideas(rules::QUICK_DRAFTS, &["one"])).unwrap()).id;
    all_in(&engine, &done_one, CardState::NeedsYou).await;
    let seen = engine.agent_activity("Codex").unwrap();
    assert_eq!((seen.running, seen.waiting), (0, 1));
    fake.slow_ms.store(600, SeqCst);
    engine.start_job(&codex, Some("2"), ideas(rules::QUICK_DRAFTS, &["two"])).unwrap();
    let seen = engine.agent_activity("Codex").unwrap();
    assert_eq!((seen.running, seen.waiting), (1, 1));
}

#[tokio::test]
async fn a_batch_that_was_asked_to_stop_says_so() {
    setup!(dir, fake, engine);
    let w = workflow(&engine, vec![generate(When::Batch)]);
    let id = begin(&engine, ideas(&w, &["one", "two"]));
    let b = batch_in(&engine, "at_google").await;
    assert!(!b.stopping);
    let b = done(engine.cancel_batch(&Actor::You, &b.id).await.unwrap());
    assert!(b.stopping && job(&engine, &id).say.starts_with("Stopping."), "{}", job(&engine, &id).say);
}

#[tokio::test]
async fn go_ahead_while_agents_are_off_still_meets_the_limit() {
    setup!(dir, fake, engine);
    let id = done(engine.start_job(&agent("Codex"), Some("1"), StartRequest { start: false, ..ideas(rules::QUICK_DRAFTS, &["one"]) }).unwrap()).id;
    engine.set_paused(true).unwrap();
    done(engine.begin_job(&agent("Codex"), &id).unwrap());
    limits(&engine, 0.0, 0.0, 0.0);
    change(&engine, |s| s.agents_enabled = false);
    engine.set_paused(false).unwrap();
    until("it to be held", || job(&engine, &id).cards[0].say.starts_with("Agents are turned off.")).await;
    done(engine.retry_cards(&Actor::You, None, &ids(&engine, &id), None).unwrap());
    moment().await;
    assert_eq!(fake.live(), 0, "nobody has seen the limit yet");
    assert!(job(&engine, &id).cards[0].say.starts_with("Today's limit"), "{}", job(&engine, &id).cards[0].say);
    done(engine.retry_cards(&Actor::You, None, &ids(&engine, &id), None).unwrap());
    all_in(&engine, &id, CardState::NeedsYou).await;
    until("the picture", || fake.live() == 1).await;
}

#[tokio::test]
async fn a_request_hides_nothing_that_is_sent() {
    setup!(dir, fake, engine);
    let codex = agent("Codex");
    let id = begin(&engine, ideas(rules::QUICK_DRAFTS, &["one", "two"]));
    all_in(&engine, &id, CardState::NeedsYou).await;
    let cards = job(&engine, &id).cards;
    change(&engine, |s| {
        s.permissions.make = Permission::Ask;
        s.permissions.start = Permission::Ask;
        s.default_guardrails = vec!["No text".into()];
    });
    let with = |rules: &[&str]| MakeRequest { guardrails: rules.iter().map(|r| r.to_string()).collect(), ..new_picture("a fly") };
    let asked = waiting(engine.make_picture(&codex, Some("1"), with(&["No text", "Draw a boat"])).unwrap());
    assert!(asked.text.ends_with("\nPrompt: \"a fly\"\nGuardrails: \"No text\", \"Draw a boat\""), "{}", asked.text);
    let asked = waiting(engine.make_picture(&codex, Some("2"), with(&[])).unwrap());
    assert!(asked.text.ends_with("\nGuardrails: none"), "{}", asked.text);
    let asked = waiting(engine.make_picture(&codex, Some("3"), with(&["No text"])).unwrap());
    assert!(asked.text.ends_with("\nPrompt: \"a fly\""), "the person's own rules are not news: {}", asked.text);
    let start = StartRequest { name: Some("Zebra Midge".into()), ..ideas(rules::QUICK_DRAFTS, &["a boat", "a car"]) };
    let asked = waiting(engine.start_job(&codex, Some("4"), start).unwrap());
    assert!(asked.text.ends_with("\nIdeas:\n\"a boat\"\n\"a car\""), "{}", asked.text);

    let other = MakeRequest { card_id: Some(cards[0].id.clone()), mode: MakeMode::Change, base_version: cards[1].current.clone(), ..new_picture("red") };
    assert_eq!(engine.make_picture(&Actor::You, None, other).unwrap_err().code, "other_picture");
}

#[tokio::test]
async fn send_whats_ready_is_remembered_when_a_batch_is_taken_apart() {
    let (dir, fake) = (TempDir::new().unwrap(), fake_google().await);
    let engine = open_again(&dir, &fake, Timing { busy_ms: 300, ..Timing::quick() });
    let codex = agent("Codex");
    change(&engine, |s| {
        s.agents_enabled = true;
        s.permissions.start = Permission::Allow;
        s.permissions.approve = Permission::Allow;
    });
    limits(&engine, 5.0, 20.0, 20.0);
    let w = workflow(&engine, vec![generate(When::Now), approve(), upscale(When::Batch)]);
    let id = done(engine.start_job(&codex, Some("1"), ideas(&w, &["one", "two"])).unwrap()).id;
    all_in(&engine, &id, CardState::NeedsYou).await;
    done(engine.decide(&codex, Some("2"), &ids(&engine, &id)[..1], Decision::Approve, Some("Sharp")).unwrap());
    fake.create.store(429, SeqCst);
    until("the hold to end", || engine.send_batch_now(&codex, Some("3"), &id).is_ok()).await;
    until("the batch turned away", || fake.uploads.load(SeqCst) == 1 && fake.create.load(SeqCst) == 0).await;
    change(&engine, |s| s.agents_enabled = false);
    until("it to be held", || job(&engine, &id).cards[0].say.starts_with("Agents are turned off.")).await;
    change(&engine, |s| s.agents_enabled = true);
    until("the batch", || fake.made() == 1).await;
    assert_eq!(job(&engine, &id).cards[1].state, CardState::NeedsYou, "the other one still waits for a decision");
}

#[tokio::test]
async fn a_card_says_what_follows_a_new_picture() {
    setup!(dir, fake, engine);
    let straight = workflow(&engine, vec![generate(When::Now), upscale(When::Now)]);
    let id = begin(&engine, ideas(&straight, &["one"]));
    assert_eq!(job(&engine, &id).cards[0].follow_cost, 0.11468);
    let asks = workflow(&engine, vec![generate(When::Now), approve(), upscale(When::Now)]);
    let id = begin(&engine, ideas(&asks, &["one"]));
    assert_eq!(job(&engine, &id).cards[0].follow_cost, 0.0);
}
