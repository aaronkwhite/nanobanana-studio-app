//! For scripts/mcp-check.mjs: the real engine and the real agent server without the window. Everything lives in
//! NANA_DATA_DIR and Google is whatever NANA_GOOGLE_URL points at. Lines on stdin play the part of the person.

use std::io::BufRead;
use std::path::PathBuf;

use app_lib::engine::Engine;
use app_lib::mcp;

fn main() {
    let need = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
    let dir = PathBuf::from(need("NANA_DATA_DIR"));
    let engine = Engine::for_tests(&dir, &need("NANA_GOOGLE_URL"));
    let running = engine.clone();
    tauri::async_runtime::spawn(async move { running.run().await });
    let server = mcp::start(engine.clone(), dir.clone());
    println!("ready {}", server.port);
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let said = match line.split_once(' ') {
            Some(("connect", id)) => mcp::connect_agent(&dir, id).map(|_| "ok".to_string()),
            Some(("disconnect", id)) => mcp::disconnect_agent(&dir, id).map(|_| "ok".to_string()),
            Some(("allow", id)) => engine.answer_request(id, true).map(|_| "ok".to_string()),
            _ => break,
        };
        println!("{}", said.unwrap_or_else(|e| format!("error {}", e.message)));
    }
    server.stop();
    engine.stop();
}
