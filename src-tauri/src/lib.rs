mod commands;
mod db;
pub mod engine;
mod mac;
pub mod mcp;

use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tauri::menu::{AboutMetadata, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::{App, AppHandle, Emitter, Manager, RunEvent, WebviewWindow, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};

use commands::{AgentServer, DataDir};
use engine::keys::{InMemory, Keychain, KeyStore};
use engine::{Card, CardState, Column, Engine, JobKind, Snapshot, EngineOptions, Notice, Notify, Timing};

/// Where the app keeps things. Debug builds can be pointed at test data and a fake Google, and then the key is only
/// kept in memory.
fn options(data: Option<PathBuf>, google_url: Option<String>, real_data: PathBuf, real_pictures: PathBuf, service: &str) -> EngineOptions {
    let testing = data.is_some() || google_url.is_some();
    let keys: Box<dyn KeyStore> = if testing { Box::new(InMemory::default()) } else { Box::new(Keychain { service: service.into() }) };
    let default_image_folder = data.as_ref().map_or_else(|| real_pictures.join("Nana Studio"), |d| d.join("Pictures"));
    EngineOptions { data_dir: data.unwrap_or(real_data), default_image_folder, google_url, keys, timing: Timing::default() }
}

fn test_setting(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| cfg!(debug_assertions) && !v.is_empty())
}

pub fn run() {
    // A fake Google never gets to work on the real pictures or the real agents.
    if test_setting("NANA_GOOGLE_URL").is_some() && test_setting("NANA_DATA_DIR").is_none() {
        std::env::set_var("NANA_DATA_DIR", std::env::temp_dir().join("nana-studio-test"));
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(logging())
        .invoke_handler(commands::handler())
        .setup(|app| {
            // Copies made for dragging out. The app they were dropped on may still be reading them until now.
            let _ = std::fs::remove_dir_all(std::env::temp_dir().join("nana-studio-drag"));
            let real_data = app.path().app_data_dir()?;
            let options = options(test_setting("NANA_DATA_DIR").map(PathBuf::from), test_setting("NANA_GOOGLE_URL"), real_data, app.path().picture_dir()?, &app.config().identifier);
            let data_dir = options.data_dir.clone();
            let (tell, told) = channel();
            match Engine::open(options, Arc::new(move |notice| drop(tell.send(notice)))) {
                Ok(engine) => start(app, engine, &data_dir, told),
                Err(e) => {
                    log::error!("Could not open: {e}");
                    let handle = app.handle().clone();
                    app.dialog().message(e.message).title("Nana Studio").show(move |_| handle.exit(0));
                    Ok(())
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("the app could not start")
        .run(|app, event| match event {
            RunEvent::WindowEvent { event: WindowEvent::CloseRequested { api, .. }, .. } if !may_quit(app) => api.prevent_close(),
            RunEvent::Exit => {
                if let Some(engine) = app.try_state::<Engine>() {
                    app.state::<AgentServer>().follow(&engine, &app.state::<DataDir>().0, false);
                    engine.stop();
                }
            }
            _ => {}
        });
}

fn logging() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    use tauri_plugin_log::{Builder, RotationStrategy, Target, TargetKind};
    if cfg!(debug_assertions) {
        return Builder::default().level(log::LevelFilter::Info).targets([Target::new(TargetKind::Stdout), Target::new(TargetKind::Webview)]).build();
    }
    Builder::default()
        .level(log::LevelFilter::Warn)
        .max_file_size(2 * 1024 * 1024)
        .rotation_strategy(RotationStrategy::KeepAll)
        .targets([Target::new(TargetKind::LogDir { file_name: None })])
        .build()
}

fn start(app: &mut App, engine: Engine, data_dir: &Path, notices: Receiver<Notice>) -> Result<(), Box<dyn Error>> {
    let settings = engine.settings()?;
    app.manage(engine.clone());
    app.manage(DataDir(data_dir.to_path_buf()));
    app.manage(AgentServer::default());
    app.manage(Zoom(Mutex::new(0)));
    commands::show_pictures(app.handle(), &engine)?;
    mcp::refresh_skills(data_dir);
    if let Some(problem) = app.state::<AgentServer>().follow(&engine, data_dir, settings.agents_enabled) {
        app.dialog().message(problem).title("Agents cannot reach Nana Studio").show(|_| {});
    }

    // The window is made here and not by the config, so that no screen opens before the engine is there.
    let window = WebviewWindowBuilder::from_config(app.handle(), &app.config().app.windows[0])?.build()?;
    // SAFETY: Tauri runs this on the main thread with the window's own web view.
    window.with_webview(|w| unsafe { mac::tab_reaches_everything(w.inner()) })?;
    menu(app)?;
    let handle = app.handle().clone();
    mac::ask_before_quitting(Box::new(move || may_quit(&handle)));

    let working = engine.clone();
    tauri::async_runtime::spawn(async move { working.run().await });
    std::thread::spawn(move || pass_on(&window, &engine, &notices));
    Ok(())
}

/// Tells the window and the Mac what the engine says. Changes go out at most once per 100 ms.
fn pass_on(window: &WebviewWindow, engine: &Engine, notices: &Receiver<Notice>) {
    let mut awake = None;
    let mut badge = 0;
    while let Ok(first) = notices.recv() {
        let mut changed = false;
        for notice in std::iter::once(first).chain(notices.try_iter()) {
            match notification(notice) {
                None => changed = true,
                Some((wanted, title, text)) => {
                    if engine.settings().is_ok_and(|s| wanted(&s.notify)) {
                        mac::notify(&title, &text);
                    }
                }
            }
        }
        if !changed {
            continue;
        }
        let _ = window.emit("changed", ());
        if !engine.is_sending() {
            awake = None;
        } else if awake.is_none() {
            awake = Some(mac::Awake::new());
        }
        let now = engine.snapshot().map_or(badge, |s| waiting(&s));
        if now != badge {
            badge = now;
            let _ = window.set_badge_count((badge > 0).then_some(badge as i64));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The number on the Dock icon, the same as the one beside Board.
/// A job that is there only because an agent asked about it is counted once, as the request.
fn stops(c: &Card) -> bool {
    matches!(c.state, CardState::NeedsYou | CardState::Failed | CardState::Unclear)
}

fn waiting(s: &Snapshot) -> usize {
    s.requests.len() + s.jobs.iter().filter(|j| j.kind == JobKind::Board && j.column == Column::NeedsYou && j.cards.iter().any(stops)).count()
}

type Wanted = fn(&Notify) -> bool;

/// Which setting allows it, the title and the text. None is a plain change.
fn notification(notice: Notice) -> Option<(Wanted, String, String)> {
    match notice {
        Notice::Changed => None,
        Notice::NeedsYou { title, text, .. } | Notice::KeyTrouble { title, text } => Some((|n| n.needs_you, title, text)),
        Notice::AgentAsks { title, text, .. } => Some((|n| n.agent_asks, title, text)),
        Notice::Finished { title, text, .. } => Some((|n| n.finished, title, text)),
        Notice::LimitReached { title, text } => Some((|n| n.limit, title, text)),
    }
}

/// True when nothing would be lost. Otherwise asks, and quits by itself after a yes.
fn may_quit(app: &AppHandle) -> bool {
    static ASKING: AtomicBool = AtomicBool::new(false);
    static AGREED: AtomicBool = AtomicBool::new(false);
    let count = app.try_state::<Engine>().map_or(0, |e| e.at_risk());
    if count == 0 || AGREED.load(Ordering::SeqCst) {
        return true;
    }
    if !ASKING.swap(true, Ordering::SeqCst) {
        let app_after = app.clone();
        let buttons = MessageDialogButtons::OkCancelCustom("Keep Open".into(), "Quit Anyway".into());
        let mut question = app.dialog().message(quit_question(count)).title("Quit Nana Studio?").buttons(buttons);
        if let Some(window) = app.get_webview_window("main") {
            question = question.parent(&window);
        }
        question.show(move |keep_open| {
            ASKING.store(false, Ordering::SeqCst);
            if !keep_open {
                AGREED.store(true, Ordering::SeqCst);
                app_after.exit(0);
            }
        });
    }
    false
}

fn quit_question(count: usize) -> String {
    if count == 1 {
        "1 picture is still being made or saved. If you quit now, it may be charged and lost.".into()
    } else {
        format!("{count} pictures are still being made or saved. If you quit now, they may be charged and lost.")
    }
}

const ZOOMS: [f64; 6] = [1.0, 1.1, 1.25, 1.5, 1.75, 2.0];

/// The place in ZOOMS. Starts at 100% every time the app opens.
struct Zoom(Mutex<usize>);

fn zoomed(at: usize, item: &str) -> usize {
    match item {
        "zoom_in" | "zoom_in_equals" => (at + 1).min(ZOOMS.len() - 1),
        "zoom_out" => at.saturating_sub(1),
        _ => 0,
    }
}

fn menu(app: &App) -> tauri::Result<()> {
    const ZOOM_IN: &str = "Zoom In";
    let h = app.handle();
    let item = |id: &str, text: &str, keys: &str| MenuItem::with_id(h, id, text, true, Some(keys));
    let line = || PredefinedMenuItem::separator(h);
    let about = AboutMetadata { name: Some("Nana Studio".into()), version: Some(app.package_info().version.to_string()), ..Default::default() };
    let menu = Menu::with_items(
        h,
        &[
            &Submenu::with_items(
                h,
                "Nana Studio",
                true,
                &[
                    &PredefinedMenuItem::about(h, Some("About Nana Studio"), Some(about))?,
                    &line()?,
                    &item("settings", "Settings…", "Cmd+,")?,
                    &line()?,
                    &PredefinedMenuItem::services(h, None)?,
                    &line()?,
                    &PredefinedMenuItem::hide(h, Some("Hide Nana Studio"))?,
                    &PredefinedMenuItem::hide_others(h, None)?,
                    &PredefinedMenuItem::show_all(h, None)?,
                    &line()?,
                    &PredefinedMenuItem::quit(h, Some("Quit Nana Studio"))?,
                ],
            )?,
            &Submenu::with_items(
                h,
                "File",
                true,
                &[&item("new_picture", "New Picture", "Cmd+N")?, &item("new_job", "New Job", "Cmd+Shift+N")?, &line()?, &PredefinedMenuItem::close_window(h, None)?],
            )?,
            &Submenu::with_items(
                h,
                "Edit",
                true,
                &[
                    &PredefinedMenuItem::undo(h, None)?,
                    &PredefinedMenuItem::redo(h, None)?,
                    &line()?,
                    &PredefinedMenuItem::cut(h, None)?,
                    &PredefinedMenuItem::copy(h, None)?,
                    &PredefinedMenuItem::paste(h, None)?,
                    &PredefinedMenuItem::select_all(h, None)?,
                ],
            )?,
            &Submenu::with_items(
                h,
                "View",
                true,
                &[
                    &item("create", "Create", "Cmd+1")?,
                    &item("board", "Board", "Cmd+2")?,
                    &item("workflows", "Workflows", "Cmd+3")?,
                    &line()?,
                    &item("zoom_in", ZOOM_IN, "Cmd+Shift+=")?,
                    &item("zoom_in_equals", ZOOM_IN, "Cmd+=")?,
                    &item("zoom_out", "Zoom Out", "Cmd+-")?,
                    &item("zoom_reset", "Actual Size", "Cmd+0")?,
                    &line()?,
                    &PredefinedMenuItem::fullscreen(h, None)?,
                ],
            )?,
            &Submenu::with_items(h, "Window", true, &[&PredefinedMenuItem::minimize(h, None)?, &PredefinedMenuItem::maximize(h, None)?])?,
        ],
    )?;
    app.set_menu(menu)?;
    mac::tidy_zoom_items(ZOOM_IN);
    app.on_menu_event(|app, event| {
        let id = event.id().as_ref();
        if id.starts_with("zoom_") {
            let zoom = app.state::<Zoom>();
            let mut at = zoom.0.lock().unwrap();
            *at = zoomed(*at, id);
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.set_zoom(ZOOMS[*at]);
            }
        } else if ["new_picture", "new_job", "create", "board", "workflows", "settings"].contains(&id) {
            let _ = app.emit("menu", id);
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_data_never_mixes_with_the_real_data_or_keychain() {
        let opts = |data: Option<&str>, url: Option<&str>| options(data.map(PathBuf::from), url.map(String::from), "/real/data".into(), "/real/Pictures".into(), "test.nothing");
        let test = opts(Some("/t"), Some("http://127.0.0.1:1"));
        assert_eq!((test.data_dir, test.default_image_folder, test.keys.lasts()), ("/t".into(), "/t/Pictures".into(), false));
        assert!(!opts(None, Some("http://127.0.0.1:1")).keys.lasts());
        let real = opts(None, None);
        assert_eq!((real.data_dir, real.default_image_folder, real.google_url), ("/real/data".into(), "/real/Pictures/Nana Studio".into(), None));
        assert!(real.keys.lasts());
    }

    #[test]
    fn each_notice_follows_its_own_setting() {
        let (title, text) = (String::from("a"), String::from("b"));
        let off = Notify { needs_you: false, agent_asks: false, finished: false, limit: false };
        let all = [
            (Notice::NeedsYou { job_id: "j".into(), title: title.clone(), text: text.clone() }, Notify { needs_you: true, ..off.clone() }),
            (Notice::KeyTrouble { title: title.clone(), text: text.clone() }, Notify { needs_you: true, ..off.clone() }),
            (Notice::AgentAsks { request_id: "r".into(), title: title.clone(), text: text.clone() }, Notify { agent_asks: true, ..off.clone() }),
            (Notice::Finished { job_id: "j".into(), title: title.clone(), text: text.clone() }, Notify { finished: true, ..off.clone() }),
            (Notice::LimitReached { title, text }, Notify { limit: true, ..off.clone() }),
        ];
        for (notice, on) in all {
            let (wanted, ..) = notification(notice).unwrap();
            assert!(wanted(&on) && !wanted(&off));
        }
        assert!(notification(Notice::Changed).is_none());
    }

    #[test]
    fn zoom_stays_between_100_and_200_percent() {
        let mut at = 0;
        for _ in 0..9 {
            at = zoomed(at, "zoom_in");
        }
        assert_eq!(ZOOMS[at], 2.0);
        assert_eq!(ZOOMS[zoomed(at, "zoom_out")], 1.75);
        assert_eq!(ZOOMS[zoomed(at, "zoom_reset")], 1.0);
        assert_eq!(zoomed(0, "zoom_out"), 0);
    }

    #[test]
    fn the_quit_question_says_how_many() {
        assert!(quit_question(1).starts_with("1 picture is"));
        assert!(quit_question(3).starts_with("3 pictures are"));
    }
}
