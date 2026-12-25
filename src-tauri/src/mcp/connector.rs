//! `nanobanana-studio mcp --agent <id>`: what a named agent starts. It speaks MCP over stdin and stdout and hands every
//! tool call to the running app. It starts, lists the tools and explains itself with the app closed, so an agent that
//! was opened first works as soon as the app is.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::Mutex;

use super::protocol::{self, Backend, Call, ToolReply, META_CAPABILITIES, META_VERSION, MODERN};
use super::{agents, server, store};

const CLOSED: &str = "Open Nana Studio on this Mac, then try again. If it is open, agents are turned off: ask the person to turn them on in Settings, Agents. Nothing was sent.";
const UNKNOWN: &str = "Nana Studio does not know this agent any more. Ask the person to open Nana Studio, go to Settings, Agents, and connect it again. Nothing was sent.";
const NO_ANSWER: &str = "Nana Studio stopped answering, so it is not clear whether this went through. Check that the app is open, then make the same call again with the same call_id. That returns the first result and never starts it twice.";

const TOO_MUCH: &str = "That is too much text for one call. Send fewer ideas at a time. Nothing was sent.";
const NOT_PRIVATE: &str = "The folder Nana Studio uses to talk to agents can be opened by other people on this Mac, so nothing was sent. Ask the person to quit Nana Studio and open it again, which closes the folder.";

/// Every tool answers long before this.
const TIMEOUT: Duration = Duration::from_secs(25);

/// Runs until stdin closes. Returns the exit code. `args` is everything after `mcp`.
pub fn run(args: &[String]) -> i32 {
    let id = match args {
        [flag, id] if flag == "--agent" => id.as_str(),
        _ => {
            eprintln!("Usage: nanobanana-studio mcp --agent <id>");
            return 2;
        }
    };
    let Some(agent) = agents::find(id) else {
        let known: Vec<&str> = agents::ALL.iter().map(|a| a.id).collect();
        eprintln!("Unknown agent. Use one of: {}", known.join(", "));
        return 2;
    };
    let Some(data_dir) = data_dir() else {
        eprintln!("The home folder could not be found.");
        return 1;
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("Could not start: {e}");
            return 1;
        }
    };
    let app = App::new(data_dir, agent.id);
    runtime.block_on(serve(app, BufReader::new(tokio::io::stdin()), tokio::io::stdout()));
    // Reading stdin holds a thread that would otherwise keep the process alive.
    runtime.shutdown_background();
    0
}

/// Where the app keeps its data. The same folder Tauri gives the app.
fn data_dir() -> Option<PathBuf> {
    #[cfg(debug_assertions)]
    if let Some(dir) = std::env::var_os("NANA_DATA_DIR").filter(|d| !d.is_empty()) {
        return Some(dir.into());
    }
    agents::home().map(|h| h.join("Library/Application Support/com.nanobanana.studio"))
}

struct App {
    data_dir: PathBuf,
    id: &'static str,
    http: reqwest::Client,
}

impl App {
    fn new(data_dir: PathBuf, id: &'static str) -> Self {
        // The socket is the only way out of this client, and only this user can put one there. So whoever answers is our
        // app, and the token cannot go anywhere else.
        let http = reqwest::Client::builder().unix_socket(store::socket(&data_dir)).redirect(reqwest::redirect::Policy::none()).timeout(TIMEOUT).build();
        App { data_dir, id, http: http.expect("an HTTP client with no certificates to load") }
    }

    async fn forward(&self, name: &str, args: Value) -> ToolReply {
        // Read each time: the agent may have been connected again since the last call.
        let Some(token) = store::token(&self.data_dir, self.id) else { return ToolReply::error(UNKNOWN) };
        if !store::is_private(&self.data_dir) {
            return ToolReply::error(NOT_PRIVATE);
        }
        let body = json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": name, "arguments": args, "_meta": {META_VERSION: MODERN, META_CAPABILITIES: {}}},
        });
        // Said here, because an app that hangs up on a message this long can look like one that stopped answering.
        let body = body.to_string();
        if body.len() > server::BODY_LIMIT {
            return ToolReply::error(TOO_MUCH);
        }
        let sent = self
            .http
            .post("http://localhost/mcp")
            .bearer_auth(token)
            .header("Accept", "application/json, text/event-stream")
            .header("MCP-Protocol-Version", MODERN)
            .header("Mcp-Method", "tools/call")
            .header("Mcp-Name", name)
            .header("Content-Type", "application/json")
            .body(body)
            .send()
            .await;
        let response = match sent {
            Ok(r) => r,
            Err(e) if e.is_connect() => return ToolReply::error(CLOSED),
            Err(_) => return ToolReply::error(NO_ANSWER),
        };
        match response.status().as_u16() {
            401 => return ToolReply::error(UNKNOWN),
            // The app is closing its door.
            503 => return ToolReply::error(CLOSED),
            413 => return ToolReply::error(TOO_MUCH),
            _ => {}
        }
        let Ok(answer) = response.json::<Value>().await else { return ToolReply::error(NO_ANSWER) };
        if let Some(content) = answer["result"]["content"].as_array() {
            return ToolReply { content: content.clone(), is_error: answer["result"]["isError"] == true };
        }
        match answer["error"]["message"].as_str() {
            Some(why) => ToolReply::error(format!("Nana Studio could not read this call: {why}. If the app was just updated, restart this agent.")),
            None => ToolReply::error(NO_ANSWER),
        }
    }
}

impl Backend for App {
    fn call<'a>(&'a self, name: &'a str, args: Value) -> Call<'a> {
        Box::pin(self.forward(name, args))
    }
}

/// One message per line, each answered on its own task so a slow call does not hold up the others.
async fn serve<R, W>(app: App, mut input: R, output: W)
where
    R: AsyncBufReadExt + Unpin,
    W: AsyncWriteExt + Unpin + Send + 'static,
{
    let app = Arc::new(app);
    let output = Arc::new(Mutex::new(output));
    let mut running = tokio::task::JoinSet::new();
    let mut line = Vec::new();
    loop {
        line.clear();
        match input.read_until(b'\n', &mut line).await {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let message = serde_json::from_slice::<Value>(&line);
        let (app, output) = (app.clone(), output.clone());
        running.spawn(async move {
            let reply = match message {
                Ok(m) => protocol::handle(app.as_ref(), None, m).await,
                Err(_) => protocol::parse_error(),
            };
            if let Some(body) = reply.body {
                let mut out = output.lock().await;
                let _ = out.write_all(format!("{body}\n").as_bytes()).await;
                let _ = out.flush().await;
            }
        });
        while running.try_join_next().is_some() {}
    }
    while running.join_next().await.is_some() {}
}


#[cfg(test)]
mod tests {
    use super::*;

    fn said(r: &ToolReply) -> &str {
        r.content[0]["text"].as_str().unwrap()
    }

    #[tokio::test]
    async fn with_the_app_closed_it_says_to_open_it() {
        let dir = tempfile::tempdir().unwrap();
        store::ensure_token(dir.path(), "codex").unwrap();
        let app = App::new(dir.path().into(), "codex");
        let never_opened = app.forward("get_status", json!({})).await;
        assert!(never_opened.is_error && said(&never_opened) == CLOSED);
        // A socket nobody listens on any more.
        drop(std::os::unix::net::UnixListener::bind(store::socket(dir.path())).unwrap());
        let closed = app.forward("get_status", json!({})).await;
        assert!(closed.is_error && said(&closed) == CLOSED);
    }

    /// Another program on the remembered port used to be handed the token.
    #[tokio::test]
    async fn a_program_on_the_old_port_hears_nothing() {
        let dir = tempfile::tempdir().unwrap();
        store::ensure_token(dir.path(), "codex").unwrap();
        let stranger = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        stranger.set_nonblocking(true).unwrap();
        store::save_port(dir.path(), stranger.local_addr().unwrap().port()).unwrap();
        assert_eq!(said(&App::new(dir.path().into(), "codex").forward("get_status", json!({})).await), CLOSED);
        assert_eq!(stranger.accept().unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
    }

    #[tokio::test]
    async fn a_folder_others_can_enter_gets_no_token() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        store::ensure_token(dir.path(), "codex").unwrap();
        let socket = std::os::unix::net::UnixListener::bind(store::socket(dir.path())).unwrap();
        socket.set_nonblocking(true).unwrap();
        std::fs::set_permissions(dir.path().join("agents"), std::fs::Permissions::from_mode(0o777)).unwrap();
        assert_eq!(said(&App::new(dir.path().into(), "codex").forward("get_status", json!({})).await), NOT_PRIVATE);
        assert_eq!(socket.accept().unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
    }

    #[tokio::test]
    async fn a_call_reaches_the_app_and_comes_back() {
        let dir = tempfile::tempdir().unwrap();
        store::ensure_token(dir.path(), "codex").unwrap();
        let engine = crate::engine::Engine::for_tests(dir.path(), "http://127.0.0.1:9");
        let server = super::super::start(engine, dir.path().into());
        let reply = App::new(dir.path().into(), "codex").forward("get_status", json!({})).await;
        assert!(!reply.is_error && said(&reply).contains("is open"), "{}", said(&reply));
        server.stop();
    }

    #[tokio::test]
    async fn too_much_text_is_always_explained_the_same_way() {
        let dir = tempfile::tempdir().unwrap();
        store::ensure_token(dir.path(), "codex").unwrap();
        let app = App::new(dir.path().into(), "codex");
        let much = |n: usize| json!({"text": "x".repeat(n)});
        // Nobody is asked, so it does not depend on how fast the app hangs up.
        assert_eq!(said(&app.forward("add_note", much(server::BODY_LIMIT)).await), TOO_MUCH);
        assert_eq!(said(&app.forward("add_note", much(server::BODY_LIMIT / 2)).await), CLOSED);
        let engine = crate::engine::Engine::for_tests(dir.path(), "http://127.0.0.1:9");
        let server = super::super::start(engine, dir.path().into());
        for n in [server::BODY_LIMIT - 100, server::BODY_LIMIT, 8 * server::BODY_LIMIT] {
            assert_eq!(said(&app.forward("add_note", much(n)).await), TOO_MUCH, "{n}");
        }
        assert!(said(&app.forward("add_note", much(server::BODY_LIMIT / 2)).await).contains("needs card_id"));
        server.stop();
    }

    #[tokio::test]
    async fn an_agent_that_was_disconnected_is_told_so() {
        let dir = tempfile::tempdir().unwrap();
        let app = App::new(dir.path().into(), "codex");
        assert_eq!(said(&app.forward("get_status", json!({})).await), UNKNOWN);
    }

    #[tokio::test]
    async fn it_starts_and_lists_tools_with_the_app_closed() {
        let dir = tempfile::tempdir().unwrap();
        let app = App::new(dir.path().into(), "codex");
        let input = concat!(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-06-18\",\"capabilities\":{},\"clientInfo\":{\"name\":\"t\",\"version\":\"1\"}}}\n",
            "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n\nnot json\n",
            "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\"}\n"
        );
        let (ours, mut theirs) = tokio::io::duplex(1 << 20);
        serve(app, input.as_bytes(), ours).await;
        let mut out = String::new();
        tokio::io::AsyncReadExt::read_to_string(&mut theirs, &mut out).await.unwrap();
        let all: Vec<Value> = out.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(all.len(), 3, "one line for each request and one for the broken line");
        let of = |id: i64| all.iter().find(|m| m["id"] == id).unwrap();
        assert_eq!(of(1)["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(of(2)["result"]["tools"].as_array().unwrap().len(), 20);
        assert!(all.iter().any(|m| m["error"]["code"] == -32700));
    }

    #[test]
    fn bad_arguments_end_at_once() {
        assert_eq!(run(&[]), 2);
        assert_eq!(run(&["--agent".into(), "nobody".into()]), 2);
    }
}
