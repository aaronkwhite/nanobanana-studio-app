//! The Model Context Protocol, without a transport. The server and the connector both answer through `handle`.
//!
//! Two eras are served side by side. From 2026-07-28 every request names its version in `_meta` and there is no
//! handshake. Up to 2025-11-25 a client opens with `initialize`.

use std::future::Future;
use std::pin::Pin;

use base64::Engine as _;
use serde_json::{json, Value};

pub const MODERN: &str = "2026-07-28";
const LEGACY: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

pub const META_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
pub const META_CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
const META_SERVER: &str = "io.modelcontextprotocol/serverInfo";

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const HEADER_MISMATCH: i64 = -32020;
const UNSUPPORTED_VERSION: i64 = -32022;

/// What a tool answers: MCP content items, text first.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolReply {
    pub content: Vec<Value>,
    pub is_error: bool,
}

impl ToolReply {
    pub fn text(text: impl Into<String>) -> Self {
        ToolReply { content: vec![json!({"type": "text", "text": text.into()})], is_error: false }
    }
    pub fn error(text: impl Into<String>) -> Self {
        ToolReply { is_error: true, ..Self::text(text) }
    }
}

pub type Call<'a> = Pin<Box<dyn Future<Output = ToolReply> + Send + 'a>>;

pub trait Backend: Send + Sync {
    fn call<'a>(&'a self, name: &'a str, args: Value) -> Call<'a>;
}

/// The headers that repeat parts of the body, on HTTP only.
#[derive(Debug, Default, Clone)]
pub struct Headers {
    pub version: Option<String>,
    pub method: Option<String>,
    pub name: Option<String>,
}

/// `body` is `None` for a notification.
#[derive(Debug, PartialEq)]
pub struct Reply {
    pub status: u16,
    pub body: Option<Value>,
}

fn error(status: u16, id: Value, code: i64, message: &str) -> Reply {
    Reply { status, body: Some(json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})) }
}

fn ok(id: Value, result: Value) -> Reply {
    Reply { status: 200, body: Some(json!({"jsonrpc": "2.0", "id": id, "result": result})) }
}

pub fn parse_error() -> Reply {
    error(400, Value::Null, PARSE_ERROR, "Parse error")
}

fn server_info() -> Value {
    json!({"name": super::SERVER_NAME, "title": "Nana Studio", "version": env!("CARGO_PKG_VERSION")})
}

fn supported() -> Vec<&'static str> {
    std::iter::once(MODERN).chain(LEGACY).collect()
}

pub async fn handle(backend: &dyn Backend, headers: Option<&Headers>, message: Value) -> Reply {
    let Some(obj) = message.as_object() else {
        return error(400, Value::Null, INVALID_REQUEST, "Send one JSON-RPC message at a time");
    };
    let Some(id) = obj.get("id").cloned() else { return Reply { status: 202, body: None } };
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        if obj.contains_key("result") || obj.contains_key("error") {
            return Reply { status: 202, body: None };
        }
        return error(400, id, INVALID_REQUEST, "The method is missing");
    };
    if !(id.is_string() || id.is_number()) {
        return error(400, Value::Null, INVALID_REQUEST, "The id must be text or a number");
    }
    let params = obj.get("params").cloned().unwrap_or(Value::Null);
    let asked = params["_meta"][META_VERSION].as_str().map(str::to_string);
    let modern_header = headers.and_then(|h| h.version.as_deref()) == Some(MODERN);
    // initialize belongs to the older versions, whatever else comes with it.
    if method != "initialize" && (asked.is_some() || modern_header || method == "server/discover") {
        return modern(backend, headers, id, method, params, asked).await;
    }
    legacy(backend, headers, id, method, params).await
}

async fn modern(backend: &dyn Backend, headers: Option<&Headers>, id: Value, method: &str, params: Value, asked: Option<String>) -> Reply {
    let Some(asked) = asked else {
        return error(400, id, INVALID_PARAMS, &format!("_meta needs {META_VERSION}"));
    };
    if let Some(h) = headers {
        if let Err(why) = check_headers(h, &asked, method, &params) {
            return error(400, id, HEADER_MISMATCH, &format!("Header mismatch: {why}"));
        }
    }
    if asked != MODERN {
        let mut r = error(400, id, UNSUPPORTED_VERSION, "Unsupported protocol version");
        r.body.as_mut().expect("an error has a body")["error"]["data"] = json!({"supported": supported(), "requested": asked});
        return r;
    }
    if !params["_meta"][META_CAPABILITIES].is_object() {
        return error(400, id, INVALID_PARAMS, &format!("_meta needs {META_CAPABILITIES}"));
    }
    let mut result = match method {
        "server/discover" => json!({
            "supportedVersions": supported(),
            "capabilities": {"tools": {}},
            "instructions": super::tools::INSTRUCTIONS,
            "ttlMs": 300_000,
            "cacheScope": "private",
        }),
        "tools/list" => json!({"tools": super::tools::list(), "ttlMs": 300_000, "cacheScope": "private"}),
        "tools/call" => match call(backend, params).await {
            Ok(r) => r,
            Err(why) => return error(200, id, INVALID_PARAMS, &why),
        },
        _ => return error(404, id, METHOD_NOT_FOUND, "Method not found"),
    };
    result["resultType"] = json!("complete");
    result["_meta"] = json!({META_SERVER: server_info()});
    ok(id, result)
}

async fn legacy(backend: &dyn Backend, headers: Option<&Headers>, id: Value, method: &str, params: Value) -> Reply {
    let named = headers.and_then(|h| h.version.as_deref()).filter(|_| method != "initialize");
    if let Some(v) = named.filter(|v| !LEGACY.contains(v)) {
        let mut r = error(400, id, UNSUPPORTED_VERSION, "Unsupported protocol version");
        r.body.as_mut().expect("an error has a body")["error"]["data"] = json!({"supported": supported(), "requested": v});
        return r;
    }
    match method {
        "initialize" => {
            let asked = params["protocolVersion"].as_str().unwrap_or_default();
            let version = LEGACY.iter().find(|v| **v == asked).copied().unwrap_or(LEGACY[0]);
            ok(id, json!({
                "protocolVersion": version,
                "capabilities": {"tools": {}},
                "serverInfo": server_info(),
                "instructions": super::tools::INSTRUCTIONS,
            }))
        }
        "ping" => ok(id, json!({})),
        "tools/list" => ok(id, json!({"tools": super::tools::list()})),
        "tools/call" => match call(backend, params).await {
            Ok(r) => ok(id, r),
            Err(why) => error(200, id, INVALID_PARAMS, &why),
        },
        _ => error(200, id, METHOD_NOT_FOUND, "Method not found"),
    }
}

async fn call(backend: &dyn Backend, params: Value) -> Result<Value, String> {
    let name = params["name"].as_str().ok_or("The tool name is missing")?;
    if !super::tools::list().iter().any(|t| t["name"] == name) {
        return Err(format!("Unknown tool: {}", name.chars().take(60).collect::<String>()));
    }
    let args = match params.get("arguments") {
        None | Some(Value::Null) => json!({}),
        Some(a) if a.is_object() => a.clone(),
        Some(_) => return Err("The arguments must be an object".into()),
    };
    let r = backend.call(name, args).await;
    Ok(json!({"content": r.content, "isError": r.is_error}))
}

fn check_headers(h: &Headers, version: &str, method: &str, params: &Value) -> Result<(), String> {
    let same = |header: &str, given: &Option<String>, body: &str| match given {
        None => Err(format!("{header} is missing")),
        Some(g) if g == body => Ok(()),
        Some(_) => Err(format!("{header} does not match the body")),
    };
    same("MCP-Protocol-Version", &h.version, version)?;
    same("Mcp-Method", &h.method, method)?;
    if method == "tools/call" {
        same("Mcp-Name", &h.name.as_deref().map(decode), params["name"].as_str().unwrap_or_default())?;
    }
    Ok(())
}

/// Names that do not fit in a header arrive as `=?base64?...?=`.
fn decode(value: &str) -> String {
    let inner = value.strip_prefix("=?base64?").and_then(|v| v.strip_suffix("?="));
    inner
        .and_then(|v| base64::engine::general_purpose::STANDARD.decode(v).ok())
        .and_then(|b| String::from_utf8(b).ok())
        .unwrap_or_else(|| value.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Echo;
    impl Backend for Echo {
        fn call<'a>(&'a self, name: &'a str, args: Value) -> Call<'a> {
            Box::pin(async move { ToolReply::text(format!("{name} {args}")) })
        }
    }

    fn meta(version: &str) -> Value {
        json!({META_VERSION: version, META_CAPABILITIES: {}})
    }
    fn req(method: &str, params: Value) -> Value {
        json!({"jsonrpc": "2.0", "id": 7, "method": method, "params": params})
    }
    async fn stdio(m: Value) -> Reply {
        handle(&Echo, None, m).await
    }
    fn headers(version: &str, method: &str, name: Option<&str>) -> Headers {
        Headers { version: Some(version.into()), method: Some(method.into()), name: name.map(Into::into) }
    }

    #[tokio::test]
    async fn older_clients_shake_hands() {
        for v in LEGACY {
            let r = stdio(req("initialize", json!({"protocolVersion": v, "capabilities": {}}))).await.body.unwrap();
            assert_eq!(r["result"]["protocolVersion"], v);
            assert_eq!(r["result"]["serverInfo"]["name"], "nanastudio");
            assert!(r["result"].get("resultType").is_none());
        }
        let r = stdio(req("initialize", json!({"protocolVersion": "1999-01-01"}))).await.body.unwrap();
        assert_eq!(r["result"]["protocolVersion"], "2025-11-25");
        assert_eq!(stdio(json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).await, Reply { status: 202, body: None });
        assert_eq!(stdio(req("ping", Value::Null)).await.body.unwrap()["result"], json!({}));
        assert!(stdio(req("tools/list", json!({}))).await.body.unwrap()["result"]["tools"].as_array().unwrap().len() > 15);
        let r = stdio(req("tools/call", json!({"name": "get_status"}))).await.body.unwrap();
        assert_eq!(r["result"]["content"][0]["text"], "get_status {}");
        assert_eq!(r["result"]["isError"], false);
    }

    #[tokio::test]
    async fn newer_clients_name_their_version_each_time() {
        let r = stdio(req("server/discover", json!({"_meta": meta(MODERN)}))).await.body.unwrap();
        assert_eq!(r["result"]["supportedVersions"][0], MODERN);
        assert_eq!(r["result"]["resultType"], "complete");
        assert_eq!(r["result"]["_meta"][META_SERVER]["name"], "nanastudio");
        let r = stdio(req("tools/list", json!({"_meta": meta(MODERN)}))).await.body.unwrap();
        assert!(r["result"]["ttlMs"].is_number() && r["result"]["cacheScope"] == "private");
        let r = stdio(req("tools/call", json!({"name": "get_status", "arguments": {}, "_meta": meta(MODERN)}))).await.body.unwrap();
        assert_eq!(r["result"]["resultType"], "complete");
        let r = stdio(req("ping", json!({"_meta": meta(MODERN)}))).await;
        assert_eq!((r.status, r.body.unwrap()["error"]["code"].clone()), (404, json!(-32601)));
    }

    #[tokio::test]
    async fn a_version_we_do_not_speak_is_answered_with_the_ones_we_do() {
        let r = stdio(req("tools/list", json!({"_meta": meta("2030-01-01")}))).await;
        let b = r.body.unwrap();
        assert_eq!((r.status, &b["error"]["code"], &b["error"]["data"]["requested"]), (400, &json!(-32022), &json!("2030-01-01")));
        assert_eq!(b["error"]["data"]["supported"][0], MODERN);
        let r = stdio(req("server/discover", json!({}))).await;
        assert_eq!((r.status, r.body.unwrap()["error"]["code"].clone()), (400, json!(-32602)));
        let r = stdio(req("tools/list", json!({"_meta": {META_VERSION: MODERN}}))).await;
        assert_eq!((r.status, r.body.unwrap()["error"]["code"].clone()), (400, json!(-32602)));
    }

    #[tokio::test]
    async fn headers_must_repeat_the_body() {
        let list = || req("tools/list", json!({"_meta": meta(MODERN)}));
        let call = || req("tools/call", json!({"name": "get_status", "_meta": meta(MODERN)}));
        let code = |r: Reply| (r.status, r.body.unwrap()["error"]["code"].clone());
        assert_eq!(handle(&Echo, Some(&headers(MODERN, "tools/list", None)), list()).await.status, 200);
        assert_eq!(code(handle(&Echo, Some(&headers("2025-11-25", "tools/list", None)), list()).await), (400, json!(-32020)));
        assert_eq!(code(handle(&Echo, Some(&headers(MODERN, "tools/call", None)), list()).await), (400, json!(-32020)));
        assert_eq!(code(handle(&Echo, Some(&headers(MODERN, "tools/call", None)), call()).await), (400, json!(-32020)));
        assert_eq!(code(handle(&Echo, Some(&headers(MODERN, "tools/call", Some("get_job"))), call()).await), (400, json!(-32020)));
        assert_eq!(handle(&Echo, Some(&headers(MODERN, "tools/call", Some("=?base64?Z2V0X3N0YXR1cw==?="))), call()).await.status, 200);
        // An older client that names its version, and one that names none.
        let old = req("tools/list", json!({}));
        assert_eq!(handle(&Echo, Some(&Headers { version: Some("2025-06-18".into()), ..Default::default() }), old.clone()).await.status, 200);
        assert_eq!(handle(&Echo, Some(&Headers::default()), old.clone()).await.status, 200);
        assert_eq!(handle(&Echo, Some(&Headers { version: Some("2031-01-01".into()), ..Default::default() }), old).await.status, 400);
    }

    #[tokio::test]
    async fn bad_messages_are_refused() {
        let code = |r: Reply| r.body.unwrap()["error"]["code"].clone();
        assert_eq!(code(stdio(json!([])).await), json!(-32600));
        assert_eq!(code(stdio(json!({"jsonrpc": "2.0", "id": 1})).await), json!(-32600));
        assert_eq!(code(stdio(json!({"jsonrpc": "2.0", "id": null, "method": "ping"})).await), json!(-32600));
        assert_eq!(code(stdio(req("tools/call", json!({"name": "rm_rf"}))).await), json!(-32602));
        assert_eq!(code(stdio(req("tools/call", json!({"name": "get_status", "arguments": [1]}))).await), json!(-32602));
        assert_eq!(code(stdio(req("nope", json!({}))).await), json!(-32601));
        assert_eq!(stdio(json!({"jsonrpc": "2.0", "id": 1, "result": {}})).await.status, 202);
    }
}
