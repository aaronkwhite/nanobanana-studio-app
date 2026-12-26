//! What the screens can ask for. Everything here is the person's own doing.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use tauri::ipc::Invoke;
use tauri::{AppHandle, Manager, Runtime, State, WebviewWindow};
use tauri_plugin_opener::OpenerExt;

use crate::engine::{files, rules, Actor, Batch, Card, Decision, Engine, EngineError, Estimate, Job, KeyStatus, MakeRequest, Outcome, Reference, Result, Settings, Snapshot, StartRequest, Workflow};
use crate::mcp;

pub struct DataDir(pub PathBuf);

/// The agent server while agents are on.
#[derive(Default)]
pub struct AgentServer(Mutex<Option<mcp::ServerHandle>>);

impl AgentServer {
    /// Starts or stops it. Gives back a plain sentence when agents cannot reach the app.
    pub fn follow(&self, engine: &Engine, data_dir: &Path, on: bool) -> Option<String> {
        let mut server = self.0.lock().unwrap();
        // One that could not listen is started again.
        if !on || server.as_ref().is_some_and(|s| s.error.is_some()) {
            *server = None;
        }
        if on && server.is_none() {
            *server = Some(mcp::start(engine.clone(), data_dir.to_path_buf()));
        }
        server.as_ref()?.error.clone()
    }
}

fn err(code: &'static str, message: &str) -> EngineError {
    EngineError { code, message: message.into() }
}

/// A person is never asked for permission, so there is always a result.
fn done<T>(outcome: Outcome<T>) -> Result<T> {
    match outcome {
        Outcome::Done { value } => Ok(value),
        Outcome::WaitingForPerson { .. } => Err(err("waiting", "This is waiting for your yes on the Board.")),
    }
}

/// The screens may show pictures from these folders and from nowhere else.
pub fn show_pictures<R: Runtime>(app: &AppHandle<R>, engine: &Engine) -> Result<()> {
    for folder in engine.picture_folders()? {
        for folder in [real(&folder), folder] {
            if let Err(e) = app.asset_protocol_scope().allow_directory(&folder, false) {
                log::error!("Pictures in one folder cannot be shown: {e}");
            }
        }
    }
    Ok(())
}

/// The folder with links followed, also when its last parts are not made yet.
fn real(folder: &Path) -> PathBuf {
    let exists = folder.ancestors().find_map(|a| Some((a, a.canonicalize().ok()?)));
    exists.map_or_else(|| folder.to_path_buf(), |(a, real)| real.join(folder.strip_prefix(a).unwrap_or(Path::new(""))))
}

#[tauri::command(async)]
fn snapshot(engine: State<'_, Engine>, data: State<'_, DataDir>) -> Result<Snapshot> {
    let mut snapshot = engine.snapshot()?;
    snapshot.agents = mcp::connections(&engine, &data.0);
    Ok(snapshot)
}

#[tauri::command(async)]
fn get_card(engine: State<'_, Engine>, card_id: String) -> Result<Card> {
    engine.get_card(&card_id)
}

#[tauri::command(async)]
fn make_picture(engine: State<'_, Engine>, request: MakeRequest) -> Result<Card> {
    done(engine.make_picture(&Actor::You, None, request)?)
}

#[tauri::command(async)]
fn select_version(engine: State<'_, Engine>, card_id: String, version_id: String) -> Result<Card> {
    engine.select_version(&Actor::You, &card_id, &version_id)
}

#[tauri::command(async)]
fn estimate(engine: State<'_, Engine>, request: StartRequest) -> Result<Estimate> {
    engine.estimate(&request)
}

#[tauri::command(async)]
fn start_job(engine: State<'_, Engine>, request: StartRequest) -> Result<Job> {
    done(engine.start_job(&Actor::You, None, request)?)
}

#[tauri::command(async)]
fn begin_job(engine: State<'_, Engine>, job_id: String) -> Result<Job> {
    done(engine.begin_job(&Actor::You, &job_id)?)
}

#[tauri::command(async)]
fn cancel_job(engine: State<'_, Engine>, job_id: String) -> Result<Job> {
    done(engine.cancel_job(&Actor::You, &job_id)?)
}

#[tauri::command(async)]
fn delete_job(engine: State<'_, Engine>, job_id: String) -> Result<()> {
    engine.delete_job(&job_id)
}

#[tauri::command(async)]
fn decide(engine: State<'_, Engine>, card_ids: Vec<String>, decision: Decision, reason: Option<String>) -> Result<Vec<Card>> {
    done(engine.decide(&Actor::You, None, &card_ids, decision, reason.as_deref())?)
}

#[tauri::command(async)]
fn undo(engine: State<'_, Engine>, card_ids: Vec<String>) -> Result<Vec<Card>> {
    engine.undo(&card_ids)
}

#[tauri::command(async)]
fn retry_cards(engine: State<'_, Engine>, card_ids: Vec<String>, prompt: Option<String>) -> Result<Vec<Card>> {
    done(engine.retry_cards(&Actor::You, None, &card_ids, prompt.as_deref())?)
}

#[tauri::command(async)]
fn add_note(engine: State<'_, Engine>, card_id: String, text: String, to_agent: bool) -> Result<Card> {
    engine.add_note(&Actor::You, &card_id, &text, to_agent)
}

#[tauri::command(async)]
fn take_back(engine: State<'_, Engine>, card_id: String) -> Result<Card> {
    engine.take_back(&card_id)
}

#[tauri::command(async)]
fn save_workflow(engine: State<'_, Engine>, workflow: Workflow) -> Result<Workflow> {
    done(engine.save_workflow(&Actor::You, workflow)?)
}

#[tauri::command(async)]
fn duplicate_workflow(engine: State<'_, Engine>, workflow_id: String) -> Result<Workflow> {
    engine.duplicate_workflow(&workflow_id)
}

#[tauri::command(async)]
fn delete_workflow(engine: State<'_, Engine>, workflow_id: String) -> Result<()> {
    engine.delete_workflow(&workflow_id)
}

#[tauri::command(async)]
fn answer_request(engine: State<'_, Engine>, request_id: String, allow: bool) -> Result<()> {
    engine.answer_request(&request_id, allow)
}

#[tauri::command(async)]
fn add_references(engine: State<'_, Engine>, paths: Vec<String>) -> Result<Vec<Reference>> {
    engine.add_references(&paths)
}

#[tauri::command(async)]
fn reference_from_version(engine: State<'_, Engine>, version_id: String) -> Result<Reference> {
    engine.reference_from_version(&version_id)
}

#[tauri::command(async)]
fn send_batch_now(engine: State<'_, Engine>, job_id: String) -> Result<Job> {
    done(engine.send_batch_now(&Actor::You, None, &job_id)?)
}

#[tauri::command]
async fn check_batch(engine: State<'_, Engine>, batch_id: String) -> Result<Batch> {
    engine.check_batch(&batch_id).await
}

#[tauri::command]
async fn cancel_batch(engine: State<'_, Engine>, batch_id: String) -> Result<Batch> {
    done(engine.cancel_batch(&Actor::You, &batch_id).await?)
}

#[tauri::command(async)]
fn save_settings<R: Runtime>(app: AppHandle<R>, engine: State<'_, Engine>, data: State<'_, DataDir>, server: State<'_, AgentServer>, settings: Settings) -> Result<Settings> {
    let turned_on = settings.agents_enabled && !engine.settings()?.agents_enabled;
    let saved = engine.save_settings(settings)?;
    show_pictures(&app, &engine)?;
    match server.follow(&engine, &data.0, saved.agents_enabled) {
        Some(problem) if turned_on => Err(err("agents", &problem)),
        _ => Ok(saved),
    }
}

#[tauri::command(async)]
fn set_paused(engine: State<'_, Engine>, paused: bool) -> Result<()> {
    engine.set_paused(paused)
}

#[tauri::command(async)]
fn key_status(engine: State<'_, Engine>) -> Result<KeyStatus> {
    engine.key_status()
}

#[tauri::command(async)]
fn save_key(engine: State<'_, Engine>, key: String, confirm: bool) -> Result<KeyStatus> {
    engine.save_key(&key, confirm)
}

#[tauri::command(async)]
fn delete_key(engine: State<'_, Engine>, confirm: bool) -> Result<KeyStatus> {
    engine.delete_key(confirm)
}

#[tauri::command]
async fn test_key(engine: State<'_, Engine>) -> Result<KeyStatus> {
    engine.test_key().await
}

#[tauri::command(async)]
fn show_in_finder<R: Runtime>(app: AppHandle<R>, engine: State<'_, Engine>, version_id: String) -> Result<()> {
    let path = engine.version_path(&version_id)?;
    app.opener().reveal_item_in_dir(path).map_err(|_| err("finder", "Finder did not open."))
}

/// Saves pictures with a readable name, more than one with numbers after it. No folder means Downloads. Gives back where
/// they are. Never replaces a file. One that fails does not hold up the others, and the error says which it was.
#[tauri::command(async)]
fn export_pictures<R: Runtime>(app: AppHandle<R>, engine: State<'_, Engine>, data: State<'_, DataDir>, version_ids: Vec<String>, name: String, kind: files::FileType, folder: Option<String>) -> Result<Vec<PathBuf>> {
    let folder = match folder {
        Some(folder) => PathBuf::from(folder),
        None => app.path().download_dir().map_err(|_| err("bad_place", "The Downloads folder was not found. Pick a folder with Export."))?,
    };
    if !folder.is_absolute() || real(&folder).starts_with(real(&data.0)) {
        return Err(err("bad_place", "Pick another folder for the pictures."));
    }
    let name = rules::file_name(&name);
    let many = version_ids.len() > 1;
    let named = |i: usize| if many { format!("{name} {}", i + 1) } else { name.clone() };
    let (mut saved, mut failed) = (Vec::new(), Vec::new());
    for (i, id) in version_ids.iter().enumerate() {
        match engine.version_path(id).and_then(|source| files::save_for_person(&source, &folder, &named(i), kind)) {
            Ok(path) => saved.push(path),
            Err(e) => failed.push((i + 1, e)),
        }
    }
    let Some((first, error)) = failed.first() else { return Ok(saved) };
    if !many {
        return Err(error.clone());
    }
    let place = folder.file_name().unwrap_or_default().to_string_lossy();
    Err(err(error.code, &format!("{} of {} pictures were saved in {place}. Number {first} was not. {}", saved.len(), version_ids.len(), error.message)))
}

/// Shows a file that was just saved.
#[tauri::command(async)]
fn show_saved<R: Runtime>(app: AppHandle<R>, path: PathBuf) -> Result<()> {
    if !path.exists() {
        return Err(err("file_gone", "The file is not there anymore. It may have been moved or deleted."));
    }
    app.opener().reveal_item_in_dir(path).map_err(|_| err("finder", "Finder did not open."))
}

/// Lets a picture be dragged into Finder or another app, as a file with a readable name. Answers when it is let go.
#[tauri::command]
async fn drag_out<R: Runtime>(window: WebviewWindow<R>, engine: State<'_, Engine>, version_id: String, name: String) -> Result<()> {
    let source = engine.version_path(&version_id)?;
    let failed = || err("drag", "This picture could not be dragged out. Use Download instead.");
    let folder = std::env::temp_dir().join("nana-studio-drag").join(&version_id);
    let file = folder.join(format!("{}.{}", rules::file_name(&name), source.extension().unwrap_or_default().to_string_lossy()));
    std::fs::create_dir_all(&folder).and_then(|()| std::fs::copy(&source, &file)).map_err(|_| failed())?;
    let small = engine.version_thumb(&version_id).and_then(|t| files::drag_picture(&t)).or_else(|| files::drag_picture(&source));
    let small = small.ok_or_else(|| err("bad_picture", "This picture could not be opened."))?;
    let (ended, end) = tokio::sync::oneshot::channel();
    let from = window.clone();
    let start = move || match from.ns_view() {
        // SAFETY: the view belongs to `from`, which is alive here.
        Ok(view) => unsafe { crate::mac::drag_file(view, &file, &small, ended) },
        Err(e) => log::error!("A picture could not be dragged out: {e}"),
    };
    window.run_on_main_thread(start).map_err(|_| failed())?;
    // Nothing is sent when the button was let go before the drag could start.
    let _ = end.await;
    Ok(())
}

#[tauri::command(async)]
fn copy_image(engine: State<'_, Engine>, version_id: String) -> Result<()> {
    let path = engine.version_path(&version_id)?;
    let png = files::as_png(&path.to_string_lossy()).ok_or_else(|| err("bad_picture", "This picture could not be opened."))?;
    if crate::mac::copy_png(&png) {
        Ok(())
    } else {
        Err(err("clipboard", "The Mac did not take the picture. Try again."))
    }
}

fn link(which: &str) -> Option<&'static str> {
    match which {
        "get_key" => Some("https://aistudio.google.com/api-keys"),
        "spending_cap" => Some("https://aistudio.google.com/spend"),
        "coffee" => Some("https://buymeacoffee.com/aaronkwhite"),
        _ => None,
    }
}

#[tauri::command(async)]
fn open_link<R: Runtime>(app: AppHandle<R>, which: String) -> Result<()> {
    let url = link(&which).ok_or_else(|| err("no_link", "Nana Studio does not know this link."))?;
    app.opener().open_url(url, None::<&str>).map_err(|_| err("browser", "Your browser did not open."))
}

#[tauri::command(async)]
fn reduce_transparency() -> bool {
    crate::mac::reduce_transparency()
}

#[tauri::command(async)]
fn connect_preview(data: State<'_, DataDir>, id: String) -> Result<mcp::ConnectPreview> {
    mcp::connect_preview(&data.0, &id)
}

#[tauri::command(async)]
fn connect_agent(data: State<'_, DataDir>, id: String) -> Result<()> {
    mcp::connect_agent(&data.0, &id)
}

#[tauri::command(async)]
fn disconnect_agent(data: State<'_, DataDir>, id: String) -> Result<()> {
    mcp::disconnect_agent(&data.0, &id)
}

pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        snapshot,
        get_card,
        make_picture,
        select_version,
        estimate,
        start_job,
        begin_job,
        cancel_job,
        delete_job,
        decide,
        undo,
        retry_cards,
        add_note,
        take_back,
        save_workflow,
        duplicate_workflow,
        delete_workflow,
        answer_request,
        add_references,
        reference_from_version,
        send_batch_now,
        check_batch,
        cancel_batch,
        save_settings,
        set_paused,
        key_status,
        save_key,
        delete_key,
        test_key,
        show_in_finder,
        export_pictures,
        show_saved,
        drag_out,
        copy_image,
        open_link,
        reduce_transparency,
        connect_preview,
        connect_agent,
        disconnect_agent,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    use tauri::test::{get_ipc_response, mock_builder, mock_context, noop_assets, MockRuntime, INVOKE_KEY};
    use tauri::webview::InvokeRequest;

    /// The app's own commands on a fake window, with its data in `dir` and nothing listening where Google would be.
    fn window(dir: &Path) -> (tauri::App<MockRuntime>, WebviewWindow<MockRuntime>) {
        let engine = Engine::for_tests(dir, "http://127.0.0.1:9");
        let app = mock_builder()
            .manage(DataDir(dir.join("data")))
            .manage(engine)
            .manage(AgentServer::default())
            .invoke_handler(handler())
            .build(mock_context(noop_assets()))
            .unwrap();
        let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default()).build().unwrap();
        (app, window)
    }

    fn call(window: &WebviewWindow<MockRuntime>, cmd: &str, args: Value) -> std::result::Result<Value, Value> {
        let request = InvokeRequest {
            cmd: cmd.into(),
            callback: tauri::ipc::CallbackFn(0),
            error: tauri::ipc::CallbackFn(1),
            url: "tauri://localhost".parse().unwrap(),
            body: args.into(),
            headers: Default::default(),
            invoke_key: INVOKE_KEY.to_string(),
        };
        get_ipc_response(window, request).map(|body| body.deserialize().unwrap())
    }

    /// The commands of plan review 3 and all others with an id: a wrong argument name fails before the engine is asked,
    /// with a plain text error. The engine's own errors have a code.
    #[test]
    fn r03_every_command_takes_the_names_the_screens_send() {
        let dir = tempfile::tempdir().unwrap();
        let (_app, window) = window(dir.path());
        for (cmd, args) in [
            ("duplicate_workflow", json!({ "workflowId": "x" })),
            ("delete_workflow", json!({ "workflowId": "x" })),
            ("check_batch", json!({ "batchId": "x" })),
            ("cancel_batch", json!({ "batchId": "x" })),
            ("get_card", json!({ "cardId": "x" })),
            ("select_version", json!({ "cardId": "x", "versionId": "y" })),
            ("begin_job", json!({ "jobId": "x" })),
            ("cancel_job", json!({ "jobId": "x" })),
            ("delete_job", json!({ "jobId": "x" })),
            ("send_batch_now", json!({ "jobId": "x" })),
            ("decide", json!({ "cardIds": ["x"], "decision": "approve", "reason": null })),
            ("undo", json!({ "cardIds": ["x"] })),
            ("retry_cards", json!({ "cardIds": ["x"], "prompt": null })),
            ("add_note", json!({ "cardId": "x", "text": "t", "toAgent": true })),
            ("take_back", json!({ "cardId": "x" })),
            ("answer_request", json!({ "requestId": "x", "allow": true })),
            ("add_references", json!({ "paths": ["/nowhere.png"] })),
            ("reference_from_version", json!({ "versionId": "x" })),
            ("show_in_finder", json!({ "versionId": "x" })),
            ("export_pictures", json!({ "versionIds": ["x"], "name": "Fly", "kind": "as_made", "folder": "/nowhere" })),
            ("show_saved", json!({ "path": "/nowhere/a.jpg" })),
            ("drag_out", json!({ "versionId": "x", "name": "Fly" })),
            ("copy_image", json!({ "versionId": "x" })),
            ("save_key", json!({ "key": "", "confirm": false })),
            ("open_link", json!({ "which": "https://example.com" })),
            ("connect_preview", json!({ "id": "x" })),
            ("connect_agent", json!({ "id": "x" })),
            ("disconnect_agent", json!({ "id": "x" })),
        ] {
            let error = call(&window, cmd, args).expect_err(cmd);
            assert!(error["code"].is_string() && error["message"].is_string(), "{cmd}: {error}");
        }
        let error = call(&window, "export_pictures", json!({ "versionIds": ["x", "y"], "name": "Fly", "kind": "png", "folder": "/nowhere" })).unwrap_err();
        assert!(error["message"].as_str().unwrap().starts_with("0 of 2 pictures were saved in nowhere. Number 1 was not. "), "{error}");
    }

    #[test]
    fn the_rest_of_the_commands_answer() {
        let dir = tempfile::tempdir().unwrap();
        let (_app, window) = window(dir.path());
        let shot = call(&window, "snapshot", json!({})).unwrap();
        assert!(!shot["agents"].as_array().unwrap().is_empty());
        let flow = &shot["workflows"][0];
        let request = json!({ "name": null, "workflow_id": flow["id"], "ideas": ["a fly"], "when": null, "model": null, "start": false });
        assert!(call(&window, "estimate", json!({ "request": request })).unwrap()["pictures"].is_number());
        assert_eq!(call(&window, "start_job", json!({ "request": request })).unwrap()["column"], "todo");
        let copy = call(&window, "duplicate_workflow", json!({ "workflowId": flow["id"] })).unwrap();
        assert_eq!(call(&window, "save_workflow", json!({ "workflow": copy })).unwrap()["id"], copy["id"]);
        let made = json!({ "card_id": null, "mode": "new", "base_version": null, "text": "a fly", "guardrails": [], "references": [], "options": shot["settings"]["defaults"] });
        assert_eq!(call(&window, "make_picture", json!({ "request": made })).unwrap()["prompt"], "a fly");
        call(&window, "set_paused", json!({ "paused": true })).unwrap();
        assert_eq!(call(&window, "key_status", json!({})).unwrap()["has_key"], true);
        assert!(call(&window, "test_key", json!({})).unwrap_err()["code"].is_string());
        assert!(call(&window, "reduce_transparency", json!({})).unwrap().is_boolean());
        assert_eq!(call(&window, "delete_key", json!({ "confirm": false })).unwrap()["has_key"], false);
    }

    #[test]
    fn only_picture_folders_can_be_shown() {
        let dir = tempfile::tempdir().unwrap();
        let (app, window) = window(dir.path());
        let mut settings = call(&window, "snapshot", json!({})).unwrap()["settings"].clone();
        settings["image_folder"] = json!(dir.path().join("Elsewhere"));
        settings["agents_enabled"] = json!(false);
        call(&window, "save_settings", json!({ "settings": settings })).unwrap();
        let scope = app.asset_protocol_scope();
        let data = dir.path().join("data");
        for shown in [data.join("references/a.jpg"), dir.path().join("Elsewhere").join(crate::engine::files::ORIGINALS).join("a.jpg")] {
            std::fs::create_dir_all(shown.parent().unwrap()).unwrap();
            std::fs::write(&shown, "x").unwrap();
            assert!(scope.is_allowed(&shown), "{shown:?}");
        }
        std::fs::write(dir.path().join("Elsewhere/private.txt"), "x").unwrap();
        let database = std::fs::read_dir(&data).unwrap().flatten().map(|f| f.path()).filter(|p| p.is_file());
        for hidden in database.chain([dir.path().join("Elsewhere/private.txt"), PathBuf::from("/etc/hosts")]) {
            assert!(!scope.is_allowed(&hidden), "{hidden:?}");
        }
    }

    #[test]
    fn only_our_own_links_open() {
        assert!(["get_key", "spending_cap"].iter().all(|w| link(w).unwrap().starts_with("https://aistudio.google.com/")));
        assert_eq!(link("coffee"), Some("https://buymeacoffee.com/aaronkwhite"));
        assert_eq!(link("https://aistudio.google.com/spend"), None);
    }
}
