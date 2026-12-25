//! The two doors, with the same tools behind both. The connector uses a socket in a folder only this user can enter, so
//! it knows it talks to this app before it sends its token. "Another agent" that wants an address gets 127.0.0.1, where
//! Host and Origin are checked too and only its own token is accepted.

use std::net::TcpListener as StdListener;
use std::os::unix::net::{UnixListener as StdSocket, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Extension, Json, Router};
use serde_json::{json, Value};
use subtle::ConstantTimeEq;
use tokio::sync::watch;

use super::agents::{self, Agent};
use super::protocol::{self, Backend, Call, Headers, ToolReply};
use super::{store, tools};
use crate::engine::Engine;

/// Room for a long list of ideas, far below anything that could trouble the app.
pub(super) const BODY_LIMIT: usize = 1024 * 1024;

/// The one connection that is given an address.
const BY_ADDRESS: &str = "other";

/// The running server. Dropping it stops it.
pub struct ServerHandle {
    /// The address for "another agent". 0 when it could not listen.
    pub port: u16,
    /// A plain sentence when it could not listen.
    pub error: Option<String>,
    stopped: Arc<AtomicBool>,
    shutdown: Option<watch::Sender<bool>>,
    socket: PathBuf,
}

impl ServerHandle {
    /// Takes no new calls from here on. Calls already running finish.
    pub fn stop(mut self) {
        self.close();
    }

    fn close(&mut self) {
        self.stopped.store(true, Ordering::SeqCst);
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(true);
            // Ours, because the handle is only made once the socket is.
            let _ = std::fs::remove_file(&self.socket);
        }
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        self.close();
    }
}

struct Shared {
    engine: Engine,
    data_dir: PathBuf,
    /// `None` on the socket.
    port: Option<u16>,
    stopped: Arc<AtomicBool>,
}

/// Starts listening on the socket, and on the remembered port or on a free one when there is none yet or another app
/// has it. Call it only while holding the engine's lock on the data folder.
pub fn start(engine: Engine, data_dir: PathBuf) -> ServerHandle {
    let stopped = Arc::new(AtomicBool::new(false));
    let path = store::socket(&data_dir);
    let failed = |why: &str| {
        log::error!("agent server could not start: {why}");
        ServerHandle { port: 0, error: Some(why.to_string()), stopped: stopped.clone(), shutdown: None, socket: path.clone() }
    };
    let socket = match open_socket(&data_dir) {
        Ok(s) => s,
        Err(why) => return failed(&why),
    };
    let (listener, port) = match listen(&data_dir) {
        Ok(l) => l,
        Err(e) => {
            let _ = std::fs::remove_file(&path);
            return failed(&cannot_open(e));
        }
    };
    let app = |port| {
        let shared = Arc::new(Shared { engine: engine.clone(), data_dir: data_dir.clone(), port, stopped: stopped.clone() });
        Router::new()
            .route("/mcp", post(answer))
            .layer(DefaultBodyLimit::max(BODY_LIMIT))
            .layer(middleware::from_fn_with_state(shared.clone(), gate))
            .with_state(shared)
    };
    let (tx, rx) = watch::channel(false);
    let (by_socket, by_port) = (app(None), app(Some(port)));
    let (rx1, rx2) = (rx.clone(), rx);
    tauri::async_runtime::spawn(async move {
        match tokio::net::UnixListener::from_std(socket) {
            Ok(l) => ended(axum::serve(l, by_socket).with_graceful_shutdown(told(rx1)).await),
            Err(e) => ended(Err(e)),
        }
    });
    tauri::async_runtime::spawn(async move {
        match tokio::net::TcpListener::from_std(listener) {
            Ok(l) => ended(axum::serve(l, by_port).with_graceful_shutdown(told(rx2)).await),
            Err(e) => ended(Err(e)),
        }
    });
    log::info!("agent server listening, on 127.0.0.1:{port} too");
    ServerHandle { port, error: None, stopped, shutdown: Some(tx), socket: path }
}

async fn told(mut stop: watch::Receiver<bool>) {
    let _ = stop.wait_for(|s| *s).await;
}

fn ended(how: std::io::Result<()>) {
    if let Err(e) = how {
        log::error!("agent server stopped: {e}");
    }
}

fn cannot_open(e: std::io::Error) -> String {
    format!("Nana Studio could not open its door for agents ({}). Restart the app and try again.", e.kind())
}

fn open_socket(data_dir: &Path) -> Result<StdSocket, String> {
    let path = store::socket(data_dir);
    if !store::socket_fits(data_dir) {
        return Err(format!("Agents cannot connect, because the path to Nana Studio's data folder is too long for macOS: {}", data_dir.display()));
    }
    store::lock_down(data_dir).map_err(cannot_open)?;
    match UnixStream::connect(&path) {
        Ok(_) => return Err("Nana Studio is already open and answering agents.".into()),
        // Left behind by an app that did not get to clean up.
        Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => std::fs::remove_file(&path).map_err(cannot_open)?,
        Err(_) => {}
    }
    let socket = StdSocket::bind(&path).map_err(cannot_open)?;
    socket.set_nonblocking(true).map_err(cannot_open)?;
    Ok(socket)
}

fn listen(data_dir: &Path) -> std::io::Result<(StdListener, u16)> {
    let remembered = store::port(data_dir).and_then(|port| {
        // The server that just stopped may need a moment to let go of it.
        (0..10).find_map(|n| {
            if n > 0 {
                std::thread::sleep(Duration::from_millis(30));
            }
            StdListener::bind(("127.0.0.1", port)).ok()
        })
    });
    let listener = match remembered {
        Some(l) => l,
        None => StdListener::bind(("127.0.0.1", 0))?,
    };
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    if store::port(data_dir) != Some(port) {
        store::save_port(data_dir, port)?;
    }
    Ok((listener, port))
}

fn refuse(status: StatusCode, why: &str) -> Response {
    (status, Json(json!({"error": why}))).into_response()
}

/// `127.0.0.1` or `localhost`, with our port. A web page that points its own name at this Mac fails here.
fn host_ok(host: &str, port: u16) -> bool {
    ["127.0.0.1", "localhost"].iter().any(|h| host.eq_ignore_ascii_case(&format!("{h}:{port}")))
}

fn origin_ok(origin: &str, port: u16) -> bool {
    origin.strip_prefix("http://").is_some_and(|h| host_ok(h, port))
}

async fn gate(State(shared): State<Arc<Shared>>, mut request: Request, next: Next) -> Response {
    if shared.stopped.load(Ordering::SeqCst) {
        return refuse(StatusCode::SERVICE_UNAVAILABLE, "Agents are turned off in Nana Studio");
    }
    let headers = request.headers();
    if let Some(port) = shared.port {
        let mut hosts = headers.get_all(header::HOST).iter();
        let host = hosts.next().and_then(|h| h.to_str().ok()).is_some_and(|h| host_ok(h, port)) && hosts.next().is_none();
        if !host || request.uri().authority().is_some_and(|a| !host_ok(a.as_str(), port)) {
            return refuse(StatusCode::FORBIDDEN, "This address is not allowed");
        }
        if headers.get_all(header::ORIGIN).iter().any(|o| !o.to_str().is_ok_and(|o| origin_ok(o, port))) {
            return refuse(StatusCode::FORBIDDEN, "Web pages cannot use Nana Studio");
        }
    }
    // The agents with a settings file always come through the connector, so their tokens open nothing here.
    let agent = who(&shared.data_dir, headers).filter(|a| shared.port.is_none() || a.id == BY_ADDRESS);
    let Some(agent) = agent else {
        return refuse(StatusCode::UNAUTHORIZED, "This connection is not known. Connect the agent in Nana Studio, in Settings, Agents");
    };
    request.extensions_mut().insert(agent);
    next.run(request).await
}

/// The agent this token belongs to. Every token is compared, so the time taken says nothing about any of them.
fn who(data_dir: &Path, headers: &HeaderMap) -> Option<&'static Agent> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, given) = value.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") || given.is_empty() {
        return None;
    }
    let mut found = None;
    for agent in agents::ALL {
        if let Some(token) = store::token(data_dir, agent.id) {
            if bool::from(given.as_bytes().ct_eq(token.as_bytes())) {
                found = Some(agent);
            }
        }
    }
    found
}

struct Live {
    engine: Engine,
    agent: &'static Agent,
}

impl Backend for Live {
    fn call<'a>(&'a self, name: &'a str, args: Value) -> Call<'a> {
        let (engine, agent, name) = (self.engine.clone(), self.agent, name.to_string());
        Box::pin(async move {
            // On its own task, so an agent that hangs up cannot stop a call half way through.
            let work = tauri::async_runtime::spawn(async move { tools::call(&engine, agent, &name, args).await });
            work.await.unwrap_or_else(|_| ToolReply::error("Something went wrong inside Nana Studio. Check get_status, then try again with the same call_id."))
        })
    }
}

async fn answer(State(shared): State<Arc<Shared>>, Extension(agent): Extension<&'static Agent>, headers: HeaderMap, body: Bytes) -> Response {
    let _ = shared.engine.touch_agent(agent.id);
    let reply = match serde_json::from_slice::<Value>(&body) {
        Err(_) => protocol::parse_error(),
        Ok(message) => {
            let text = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).map(str::to_string);
            let repeated = Headers { version: text("mcp-protocol-version"), method: text("mcp-method"), name: text("mcp-name") };
            protocol::handle(&Live { engine: shared.engine.clone(), agent }, Some(&repeated), message).await
        }
    };
    let status = StatusCode::from_u16(reply.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    match reply.body {
        Some(body) => (status, Json(body)).into_response(),
        None => status.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Desk {
        _dir: tempfile::TempDir,
        server: ServerHandle,
        token: String,
        http: reqwest::Client,
    }

    async fn desk() -> Desk {
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::for_tests(dir.path(), "http://127.0.0.1:9");
        store::ensure_token(dir.path(), "other").unwrap();
        let token = store::token(dir.path(), "other").unwrap();
        let server = start(engine, dir.path().to_path_buf());
        assert!(server.error.is_none());
        Desk { _dir: dir, server, token, http: reqwest::Client::builder().no_proxy().build().unwrap() }
    }

    fn list_message() -> Value {
        json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})
    }

    impl Desk {
        fn post(&self) -> reqwest::RequestBuilder {
            self.http.post(format!("http://127.0.0.1:{}/mcp", self.server.port)).header("MCP-Protocol-Version", "2025-06-18")
        }
        async fn status(&self, r: reqwest::RequestBuilder) -> u16 {
            r.json(&list_message()).send().await.unwrap().status().as_u16()
        }
    }

    #[tokio::test]
    async fn only_a_known_token_gets_in() {
        let d = desk().await;
        assert_eq!(d.status(d.post().bearer_auth(&d.token)).await, 200);
        assert_eq!(d.status(d.post()).await, 401);
        assert_eq!(d.status(d.post().bearer_auth("wrong")).await, 401);
        assert_eq!(d.status(d.post().bearer_auth(&d.token[1..])).await, 401);
        assert_eq!(d.status(d.post().header("Authorization", format!("Basic {}", d.token))).await, 401);
    }

    #[tokio::test]
    async fn a_removed_connection_stops_working_at_once() {
        let d = desk().await;
        store::remove_token(d._dir.path(), "other").unwrap();
        assert_eq!(d.status(d.post().bearer_auth(&d.token)).await, 401);
    }

    #[tokio::test]
    async fn only_this_mac_and_this_port_are_accepted_as_host() {
        let d = desk().await;
        let port = d.server.port;
        for (host, want) in [
            (format!("127.0.0.1:{port}"), 200),
            (format!("localhost:{port}"), 200),
            ("evil.example".into(), 403),
            (format!("evil.example:{port}"), 403),
            ("127.0.0.1".into(), 403),
            (format!("127.0.0.1:{}", port.wrapping_add(1)), 403),
        ] {
            assert_eq!(d.status(d.post().bearer_auth(&d.token).header("Host", &host)).await, want, "{host}");
        }
    }

    #[tokio::test]
    async fn web_pages_are_refused() {
        let d = desk().await;
        let port = d.server.port;
        for (origin, want) in [(format!("http://localhost:{port}"), 200), ("https://evil.example".into(), 403), ("null".into(), 403), ("http://localhost:3000".into(), 403)] {
            assert_eq!(d.status(d.post().bearer_auth(&d.token).header("Origin", &origin)).await, want, "{origin}");
        }
    }

    #[tokio::test]
    async fn a_huge_message_is_refused_and_only_post_works() {
        let d = desk().await;
        let big = d.post().bearer_auth(&d.token).body(vec![b' '; BODY_LIMIT + 1]).send().await.unwrap();
        assert_eq!(big.status().as_u16(), 413);
        let get = d.http.get(format!("http://127.0.0.1:{}/mcp", d.server.port)).bearer_auth(&d.token).send().await.unwrap();
        assert_eq!(get.status().as_u16(), 405);
    }

    #[tokio::test]
    async fn the_port_is_remembered_unless_another_app_has_it() {
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::for_tests(dir.path(), "http://127.0.0.1:9");
        let first = start(engine.clone(), dir.path().to_path_buf());
        let port = first.port;
        first.stop();
        let again = start(engine.clone(), dir.path().to_path_buf());
        assert_eq!(again.port, port);
        again.stop();
        let _taken = (0..50).find_map(|_| {
            std::thread::sleep(Duration::from_millis(20));
            StdListener::bind(("127.0.0.1", port)).ok()
        });
        assert!(_taken.is_some());
        let other = start(engine, dir.path().to_path_buf());
        assert_ne!(other.port, port);
        assert_eq!(store::port(dir.path()), Some(other.port));
    }

    #[tokio::test]
    async fn nothing_answers_after_stop() {
        // Between the stop and the moment the doors are shut, calls still arrive. The gate has to turn them away.
        let d = desk().await;
        let dir = d._dir.path();
        store::ensure_token(dir, "codex").unwrap();
        let codex = store::token(dir, "codex").unwrap();
        assert_eq!(d.status(d.post().bearer_auth(&d.token)).await, 200);
        assert_eq!(d.status(by_socket(dir).bearer_auth(&codex)).await, 200);
        d.server.stopped.store(true, Ordering::SeqCst);
        assert_eq!(d.status(d.post().bearer_auth(&d.token)).await, 503);
        assert_eq!(d.status(by_socket(dir).bearer_auth(&codex)).await, 503);

        // After a real stop the doors are shut too.
        let d = desk().await;
        assert_eq!(d.status(d.post().bearer_auth(&d.token)).await, 200);
        let (http, port, token) = (d.http.clone(), d.server.port, d.token.clone());
        d.server.stop();
        let sent = http.post(format!("http://127.0.0.1:{port}/mcp")).bearer_auth(token).json(&list_message()).send().await;
        assert!(sent.is_err() || sent.unwrap().status().as_u16() == 503);
    }

    fn by_socket(dir: &Path) -> reqwest::RequestBuilder {
        let http = reqwest::Client::builder().unix_socket(store::socket(dir)).build().unwrap();
        http.post("http://localhost/mcp").header("MCP-Protocol-Version", "2025-06-18")
    }

    #[tokio::test]
    async fn a_named_agent_gets_in_by_the_socket_only() {
        use std::os::unix::fs::PermissionsExt;
        let d = desk().await;
        let dir = d._dir.path();
        store::ensure_token(dir, "codex").unwrap();
        let codex = store::token(dir, "codex").unwrap();
        assert_eq!(d.status(by_socket(dir).bearer_auth(&codex)).await, 200);
        assert_eq!(d.status(by_socket(dir).bearer_auth("wrong")).await, 401);
        assert_eq!(d.status(by_socket(dir)).await, 401);
        assert_eq!(d.status(d.post().bearer_auth(&codex)).await, 401);
        let mode = std::fs::metadata(store::socket(dir).parent().unwrap()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    #[tokio::test]
    async fn a_socket_left_behind_is_replaced_and_one_in_use_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::for_tests(dir.path(), "http://127.0.0.1:9");
        store::lock_down(dir.path()).unwrap();
        drop(StdSocket::bind(store::socket(dir.path())).unwrap());
        assert!(store::socket(dir.path()).exists(), "left behind");
        let first = start(engine.clone(), dir.path().to_path_buf());
        assert_eq!(first.error, None);
        let second = start(engine, dir.path().to_path_buf());
        assert!(second.error.as_deref().is_some_and(|e| e.contains("already open")));
        drop(second);
        assert!(store::socket(dir.path()).exists(), "the first one keeps its socket");
        first.stop();
        assert!(!store::socket(dir.path()).exists());
    }

    #[test]
    fn a_path_too_long_for_a_socket_is_explained() {
        let dir = tempfile::tempdir().unwrap();
        let why = open_socket(&dir.path().join("x".repeat(80))).unwrap_err();
        assert!(why.contains("too long"), "{why}");
    }
}
