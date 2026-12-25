//! Requests to Google and what comes back. Google's pages show a batch's state and results in several places, so every
//! documented one is read (image generation, batch and API reference pages, read 2026-12-24).

use std::path::Path;
use std::time::Duration;

use base64::prelude::{Engine as _, BASE64_STANDARD};
use reqwest::header::{HeaderMap, HeaderValue, CONTENT_LENGTH, CONTENT_TYPE};
use reqwest::{RequestBuilder, Response, StatusCode};
use serde_json::{json, Value};
use tokio::io::AsyncWriteExt;
use tokio::time::timeout;

use super::catalog;
use super::types::ImageOptions;

pub const REAL_URL: &str = "https://generativelanguage.googleapis.com";

/// How a request ended when it did not work.
#[derive(Debug, Clone, PartialEq)]
pub enum CallError {
    /// No connection was made, so nothing was sent.
    NotSent,
    /// Google said it is busy and did not take the request.
    Busy,
    /// Google's clear no.
    Refused { status: u16, message: String },
    /// It may have arrived.
    Unclear,
}

impl CallError {
    /// No picture can be made until the person does something about the key or its credit.
    pub fn is_account(&self) -> bool {
        matches!(self, CallError::Refused { status: 401..=403, .. }) || matches!(self, CallError::Refused { message, .. } if message.to_lowercase().contains("api key"))
    }

    /// A sentence for the person. The key is never part of Google's message, but is taken out in case.
    pub fn say(&self) -> String {
        match self {
            CallError::NotSent => "There is no connection to Google.".into(),
            CallError::Busy => "Google is too busy right now. Try again later.".into(),
            CallError::Refused { status: 401 | 403, .. } => "Google did not accept the key. Check it in Settings.".into(),
            CallError::Refused { message, .. } if message.to_lowercase().contains("api key") => "Google did not accept the key. Check it in Settings.".into(),
            CallError::Refused { status: 402, .. } => "Google says there is no credit left on this key.".into(),
            CallError::Refused { message, .. } if message.is_empty() => "Google said no and gave no reason.".into(),
            CallError::Refused { message, .. } => format!("Google said no: {message}"),
            CallError::Unclear => "The connection dropped before Google answered. It may have been charged.".into(),
        }
    }
}

type Answer<T> = Result<T, CallError>;

/// A download that sends nothing for this long has stopped.
const QUIET: Duration = Duration::from_secs(120);

#[derive(Clone)]
pub struct Google {
    http: reqwest::Client,
    base: String,
}

impl Google {
    pub fn new(base: &str) -> Google {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(600))
            // A kept connection can be closed under a request, which would leave a paid picture unclear for nothing.
            .pool_max_idle_per_host(0)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("the HTTP client has no settings that can fail");
        Google { http, base: base.trim_end_matches('/').to_string() }
    }

    async fn send(&self, request: RequestBuilder, key: &str) -> Answer<Response> {
        self.send_once(request, key, false).await
    }

    /// `makes_batch`: any trouble on Google's side leaves it open whether the batch was made. Looking it up is free.
    async fn send_once(&self, request: RequestBuilder, key: &str, makes_batch: bool) -> Answer<Response> {
        let mut secret = HeaderValue::from_str(key).map_err(|_| CallError::Refused { status: 401, message: String::new() })?;
        secret.set_sensitive(true);
        let response = request.header("x-goog-api-key", secret).send().await.map_err(|e| if e.is_connect() || e.is_builder() { CallError::NotSent } else { CallError::Unclear })?;
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        Err(match status {
            _ if makes_batch && status.is_server_error() => CallError::Unclear,
            StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE => CallError::Busy,
            // A gateway gave up waiting: the request may still have reached the model.
            StatusCode::REQUEST_TIMEOUT | StatusCode::BAD_GATEWAY | StatusCode::GATEWAY_TIMEOUT => CallError::Unclear,
            _ => {
                let body: Value = response.json().await.unwrap_or(Value::Null);
                CallError::Refused { status: status.as_u16(), message: plain(text_at(&body, "message").or_else(|| text_at(&body["error"], "message")).unwrap_or(""), key) }
            }
        })
    }

    async fn json(&self, request: RequestBuilder, key: &str) -> Answer<Value> {
        self.send(request, key).await?.json().await.map_err(|_| CallError::Unclear)
    }

    pub async fn generate(&self, key: &str, model: &str, body: &Value) -> Answer<Value> {
        self.json(self.http.post(format!("{}/v1beta/models/{model}:generateContent", self.base)).json(body), key).await
    }

    /// Free: one page of the list of models.
    pub async fn test_key(&self, key: &str) -> Answer<()> {
        self.json(self.http.get(format!("{}/v1beta/models?pageSize=1", self.base)).timeout(Duration::from_secs(20)), key).await.map(|_| ())
    }

    /// Uploads a file of requests. Costs nothing and may be repeated.
    pub async fn upload(&self, key: &str, path: &Path, name: &str) -> Answer<String> {
        let file = tokio::fs::File::open(path).await.map_err(|_| CallError::NotSent)?;
        let size = file.metadata().await.map_err(|_| CallError::NotSent)?.len();
        let start = self
            .http
            .post(format!("{}/upload/v1beta/files", self.base))
            .header("X-Goog-Upload-Protocol", "resumable")
            .header("X-Goog-Upload-Command", "start")
            .header("X-Goog-Upload-Header-Content-Length", size)
            .header("X-Goog-Upload-Header-Content-Type", "application/jsonl")
            .json(&json!({ "file": { "display_name": name } }));
        let started = self.send(start, key).await?;
        let to = started.headers().get("x-goog-upload-url").and_then(|v| v.to_str().ok()).ok_or(CallError::Unclear)?.to_string();
        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_LENGTH, HeaderValue::from(size));
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/jsonl"));
        // Time for a slow connection: 100 KB each second.
        let send = self.http.post(to).timeout(Duration::from_secs(600 + size / 100_000)).headers(headers).header("X-Goog-Upload-Offset", 0).header("X-Goog-Upload-Command", "upload, finalize").body(reqwest::Body::from(file));
        let done = self.json(send, key).await?;
        let file = text_at(&done["file"], "name").or_else(|| text_at(&done, "name")).ok_or(CallError::Unclear)?;
        safe_name(file, "files/").ok_or(CallError::Unclear)
    }

    /// The one request that must never be sent twice. Returns Google's name for the batch.
    pub async fn create_batch(&self, key: &str, model: &str, display_name: &str, file: &str) -> Answer<String> {
        let body = json!({ "batch": { "display_name": display_name, "input_config": { "file_name": file } } });
        let request = self.http.post(format!("{}/v1beta/models/{model}:batchGenerateContent", self.base)).json(&body);
        let made: Value = self.send_once(request, key, true).await?.json().await.map_err(|_| CallError::Unclear)?;
        read_batch(&made).name.ok_or(CallError::Unclear)
    }

    pub async fn get_batch(&self, key: &str, name: &str) -> Answer<BatchAnswer> {
        let name = safe_name(name, "batches/").ok_or(CallError::Unclear)?;
        Ok(read_batch(&self.json(self.http.get(format!("{}/v1beta/{name}", self.base)), key).await?))
    }

    pub async fn find_batch(&self, key: &str, display_name: &str) -> Answer<Option<String>> {
        let mut page = String::new();
        for _ in 0..50 {
            let mut request = self.http.get(format!("{}/v1beta/batches", self.base)).query(&[("pageSize", "100")]);
            if !page.is_empty() {
                request = request.query(&[("pageToken", &page)]);
            }
            let list = self.json(request, key).await?;
            let items = ["operations", "batches"].iter().find_map(|k| list[*k].as_array());
            if let Some(found) = items.into_iter().flatten().map(read_batch).find(|b| b.display_name.as_deref() == Some(display_name)) {
                return Ok(found.name);
            }
            match text_at(&list, "nextPageToken").or_else(|| text_at(&list, "next_page_token")) {
                Some(next) if !next.is_empty() => page = next.to_string(),
                _ => break,
            }
        }
        Ok(None)
    }

    pub async fn cancel_batch(&self, key: &str, name: &str) -> Answer<()> {
        let name = safe_name(name, "batches/").ok_or(CallError::Unclear)?;
        self.send(self.http.post(format!("{}/v1beta/{name}:cancel", self.base)).header(CONTENT_LENGTH, 0), key).await.map(|_| ())
    }

    /// Saves a results file to `path`, piece by piece: a batch of large pictures can be hundreds of megabytes.
    pub async fn download(&self, key: &str, file: &str, path: &Path) -> Answer<()> {
        let file = safe_name(file, "files/").ok_or(CallError::Unclear)?;
        // As long as something keeps coming it may take hours. These pictures are paid for.
        let request = self.http.get(format!("{}/download/v1beta/{file}:download?alt=media", self.base)).timeout(Duration::from_secs(24 * 60 * 60));
        let mut response = timeout(QUIET, self.send(request, key)).await.map_err(|_| CallError::Unclear)??;
        let mut out = tokio::fs::File::create(path).await.map_err(|_| CallError::Unclear)?;
        while let Some(piece) = timeout(QUIET, response.chunk()).await.map_err(|_| CallError::Unclear)?.map_err(|_| CallError::Unclear)? {
            out.write_all(&piece).await.map_err(|_| CallError::Unclear)?;
        }
        out.flush().await.map_err(|_| CallError::Unclear)
    }
}

/// One line without dashes a person would stumble over, short enough to show, and never with the key in it.
fn plain(message: &str, key: &str) -> String {
    let message = if key.is_empty() { message.to_string() } else { message.replace(key, "the key") };
    let message = message.replace([' ', '\n', '\t'], " ").replace(" \u{2014} ", ", ").replace(['\u{2014}', '\u{2013}'], "-");
    let message = message.split_whitespace().collect::<Vec<_>>().join(" ");
    if message.chars().count() > 240 {
        return format!("{}...", message.chars().take(240).collect::<String>());
    }
    message
}

fn text_at<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key)?.as_str()
}

/// Names from Google end up in addresses, so only plain ones are used.
fn safe_name(name: &str, prefix: &str) -> Option<String> {
    let rest = name.strip_prefix(prefix)?;
    (!rest.is_empty() && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')).then(|| name.to_string())
}

// ---- What is sent

fn picture_part((mime, data): (&str, String)) -> Value {
    json!({ "inlineData": { "mimeType": mime, "data": data } })
}

pub fn image_body(text: &str, pictures: Vec<(&'static str, String)>, options: &ImageOptions) -> Value {
    let mut parts = vec![json!({ "text": text })];
    parts.extend(pictures.into_iter().map(picture_part));
    json!({
        "contents": [{ "role": "user", "parts": parts }],
        "generationConfig": { "responseModalities": ["IMAGE"], "imageConfig": { "imageSize": options.size, "aspectRatio": options.shape } },
    })
}

/// Only the picture: Google refuses an upscale that has text or a shape.
pub fn upscale_body(picture: (&'static str, String), size: &str) -> Value {
    json!({
        "contents": [{ "role": "user", "parts": [picture_part(picture)] }],
        "generationConfig": { "responseModalities": ["IMAGE"], "imageConfig": { "task": "UPSCALE", "imageSize": size } },
    })
}

pub fn prompts_body(idea: &str, instructions: &str, per_idea: u8) -> Value {
    let mut ask = format!(
        "Write {per_idea} prompt{} for an image model, for the idea below. Each prompt describes one picture on its own: the subject, the setting, the light and the framing. \
         When there is more than one, make them clearly different. Do not mention these instructions.",
        if per_idea == 1 { "" } else { "s" }
    );
    if !instructions.trim().is_empty() {
        ask.push_str(&format!("\n\nInstructions:\n{}", instructions.trim()));
    }
    ask.push_str(&format!("\n\nIdea:\n{}", idea.trim()));
    json!({
        "contents": [{ "role": "user", "parts": [{ "text": ask }] }],
        "generationConfig": {
            "maxOutputTokens": catalog::PROMPT_TOKENS_EACH * per_idea as i64,
            "responseMimeType": "application/json",
            "responseJsonSchema": {
                "type": "object",
                "properties": { "prompts": { "type": "array", "items": { "type": "string" }, "minItems": per_idea, "maxItems": per_idea } },
                "required": ["prompts"],
            },
        },
    })
}

// ---- What comes back

/// The first real picture in an answer, or why there is none.
pub fn read_picture(answer: &Value) -> Result<Vec<u8>, String> {
    let candidate = &answer["candidates"][0];
    for part in candidate["content"]["parts"].as_array().into_iter().flatten() {
        if part["thought"].as_bool() == Some(true) {
            continue;
        }
        let data = part.get("inlineData").or_else(|| part.get("inline_data")).and_then(|d| text_at(d, "data"));
        if let Some(data) = data {
            return BASE64_STANDARD.decode(data).map_err(|_| "Google sent a picture that could not be read.".into());
        }
    }
    Err(why_nothing(answer))
}

/// Asking the same again gives the same no, so a card with this error is not tried again as it is.
pub const BLOCKED: &str = "Google blocked this picture. Change the prompt to try again.";

fn why_nothing(answer: &Value) -> String {
    let feedback = answer.get("promptFeedback").or_else(|| answer.get("prompt_feedback")).unwrap_or(&Value::Null);
    let candidate = &answer["candidates"][0];
    let reason = text_at(feedback, "blockReason").or_else(|| text_at(feedback, "block_reason")).or_else(|| text_at(candidate, "finishReason")).or_else(|| text_at(candidate, "finish_reason")).unwrap_or("");
    if ["SAFETY", "PROHIBITED", "BLOCKLIST", "SPII"].iter().any(|w| reason.contains(w)) {
        BLOCKED.into()
    } else if reason.contains("RECITATION") {
        "Google stopped this picture because it was too close to an existing one.".into()
    } else {
        "Google answered without a picture.".into()
    }
}

/// The written prompts and what they cost, when Google says how much was used.
pub fn read_prompts(answer: &Value, per_idea: u8) -> Result<(Vec<String>, Option<i64>), String> {
    let text: String = answer["candidates"][0]["content"]["parts"].as_array().into_iter().flatten().filter(|p| p["thought"].as_bool() != Some(true)).filter_map(|p| text_at(p, "text")).collect();
    let from = text.find(['{', '[']).unwrap_or(0);
    let to = text.rfind(['}', ']']).map_or(0, |i| i + 1);
    let parsed: Value = serde_json::from_str(text.get(from..to).unwrap_or("")).unwrap_or(Value::Null);
    let list = parsed["prompts"].as_array().or_else(|| parsed.as_array());
    let prompts: Vec<String> = list.into_iter().flatten().filter_map(Value::as_str).map(str::trim).filter(|p| !p.is_empty()).map(String::from).take(per_idea as usize).collect();
    if prompts.is_empty() {
        let why = why_nothing(answer);
        return Err(if why == BLOCKED { why } else { "Google's answer had no prompt in it.".into() });
    }
    let used = &answer["usageMetadata"];
    let tokens = |k: &str| used[k].as_i64();
    let cost = tokens("promptTokenCount").map(|i| catalog::prompts_cost_of(i, tokens("candidatesTokenCount").unwrap_or(0) + tokens("thoughtsTokenCount").unwrap_or(0)));
    Ok((prompts, cost))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchState {
    Waiting,
    Succeeded,
    Failed,
    Cancelled,
    Expired,
}

#[derive(Debug, Clone)]
pub struct BatchAnswer {
    pub name: Option<String>,
    pub display_name: Option<String>,
    pub state: BatchState,
    /// Google's word, for display: "Running".
    pub word: Option<String>,
    pub file: Option<String>,
    pub inline: Vec<Value>,
    pub error: Option<String>,
}

impl BatchAnswer {
    pub fn has_results(&self) -> bool {
        self.file.is_some() || !self.inline.is_empty()
    }
}

pub fn read_batch(v: &Value) -> BatchAnswer {
    let meta = &v["metadata"];
    let either = |value: &Value, a: &str, b: &str| text_at(value, a).or_else(|| text_at(value, b)).map(String::from);
    let word = [v, meta, &v["response"]].iter().find_map(|r| text_at(r, "state")).map(|s| s.trim_start_matches("JOB_STATE_").trim_start_matches("BATCH_STATE_").to_string());
    let done = v["done"].as_bool() == Some(true);
    let error = v.get("error").or_else(|| meta.get("error")).filter(|e| !e.is_null());
    let state = match word.as_deref() {
        Some("SUCCEEDED" | "PARTIALLY_SUCCEEDED") => BatchState::Succeeded,
        Some("FAILED") => BatchState::Failed,
        Some("CANCELLED") => BatchState::Cancelled,
        Some("EXPIRED") => BatchState::Expired,
        // The operation's own fields, for an answer without a state we know. 1 is Google's code for cancelled.
        _ if done && error.is_some_and(|e| e["code"] == 1) => BatchState::Cancelled,
        _ if done && error.is_some() => BatchState::Failed,
        _ if done => BatchState::Succeeded,
        _ => BatchState::Waiting,
    };
    let mut file = None;
    let mut inline = Vec::new();
    for root in [&v["response"], &v["dest"], &v["output"], &meta["output"], &meta["dest"], &v["response"]["output"], &v["response"]["dest"], v] {
        file = file.or_else(|| either(root, "responsesFile", "responses_file")).or_else(|| if std::ptr::eq(root, v) { None } else { either(root, "fileName", "file_name") });
        if inline.is_empty() {
            let list = root.get("inlinedResponses").or_else(|| root.get("inlined_responses")).unwrap_or(&Value::Null);
            let list = list.as_array().or_else(|| list.get("inlinedResponses").or_else(|| list.get("inlined_responses")).and_then(Value::as_array));
            inline = list.cloned().unwrap_or_default();
        }
    }
    BatchAnswer {
        name: text_at(v, "name").or_else(|| text_at(meta, "name")).and_then(|n| safe_name(n, "batches/")),
        display_name: either(meta, "displayName", "display_name").or_else(|| either(v, "displayName", "display_name")),
        state,
        word: word.map(|w| {
            let w = w.replace('_', " ").to_lowercase();
            w[..1.min(w.len())].to_uppercase() + w.get(1..).unwrap_or("")
        }),
        file,
        inline,
        error: error.and_then(|e| text_at(e, "message")).map(|m| plain(m, "")),
    }
}

/// One result of a batch: the key it was sent with, and the answer or the reason there is none.
pub fn read_result(line: &Value) -> Option<(String, Result<Value, String>)> {
    let key = text_at(line, "key").or_else(|| text_at(&line["metadata"], "key"))?.to_string();
    let error = line.get("error").filter(|e| !e.is_null()).or_else(|| line["response"].get("error"));
    let answer = if let Some(error) = error {
        let message = plain(text_at(error, "message").unwrap_or(""), "");
        Err(if message.is_empty() { "Google could not make this picture and gave no reason.".into() } else { format!("Google could not make this picture: {message}") })
    } else if line["response"].is_object() {
        Ok(line["response"].clone())
    } else if line.get("candidates").is_some() {
        Ok(line.clone())
    } else {
        Err("Google's answer for this picture was not understood.".into())
    };
    Some((key, answer))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_batch_is_read_from_every_place_google_shows_it() {
        let inline = json!([{ "metadata": { "key": "a" }, "response": { "candidates": [] } }]);
        for (answer, state) in [
            (json!({ "name": "batches/1", "metadata": { "state": "JOB_STATE_SUCCEEDED", "displayName": "x" }, "response": { "inlinedResponses": inline } }), BatchState::Succeeded),
            (json!({ "name": "batches/1", "state": "JOB_STATE_SUCCEEDED", "displayName": "x", "dest": { "inlinedResponses": inline } }), BatchState::Succeeded),
            (json!({ "name": "batches/1", "metadata": { "state": "BATCH_STATE_SUCCEEDED", "displayName": "x", "output": { "inlinedResponses": { "inlinedResponses": inline } } } }), BatchState::Succeeded),
            (json!({ "name": "batches/1", "done": true, "displayName": "x", "response": { "inlinedResponses": { "inlinedResponses": inline } } }), BatchState::Succeeded),
        ] {
            let b = read_batch(&answer);
            assert_eq!((b.state, b.inline.len(), b.display_name.as_deref(), b.name.as_deref()), (state, 1, Some("x"), Some("batches/1")), "{answer}");
        }
        for answer in [
            json!({ "metadata": { "state": "BATCH_STATE_SUCCEEDED" }, "response": { "responsesFile": "files/r" } }),
            json!({ "state": "JOB_STATE_SUCCEEDED", "dest": { "fileName": "files/r" } }),
            json!({ "metadata": { "state": "BATCH_STATE_SUCCEEDED", "output": { "responsesFile": "files/r" } } }),
        ] {
            assert_eq!(read_batch(&answer).file.as_deref(), Some("files/r"));
        }
        // The file we sent is not the file of results.
        assert_eq!(read_batch(&json!({ "metadata": { "state": "BATCH_STATE_RUNNING", "inputConfig": { "fileName": "files/in" } } })).file, None);
    }

    #[test]
    fn every_state_is_understood() {
        let state = |s: &str| read_batch(&json!({ "metadata": { "state": s } })).state;
        assert_eq!(state("BATCH_STATE_PENDING"), BatchState::Waiting);
        assert_eq!(state("JOB_STATE_RUNNING"), BatchState::Waiting);
        assert_eq!(state("BATCH_STATE_FAILED"), BatchState::Failed);
        assert_eq!(state("JOB_STATE_CANCELLED"), BatchState::Cancelled);
        assert_eq!(state("BATCH_STATE_EXPIRED"), BatchState::Expired);
        assert_eq!(read_batch(&json!({ "done": true, "error": { "code": 1, "message": "stopped" } })).state, BatchState::Cancelled);
        assert_eq!(read_batch(&json!({ "metadata": { "state": "BATCH_STATE_RUNNING" } })).word.as_deref(), Some("Running"));
    }

    #[test]
    fn an_answer_without_a_picture_says_why() {
        assert!(read_picture(&json!({ "candidates": [{ "finishReason": "IMAGE_SAFETY" }] })).unwrap_err() == BLOCKED);
        assert!(read_picture(&json!({ "promptFeedback": { "blockReason": "PROHIBITED_CONTENT" } })).unwrap_err() == BLOCKED);
        assert!(read_picture(&json!({})).unwrap_err().contains("without a picture"));
        let thought = json!({ "candidates": [{ "content": { "parts": [
            { "thought": true, "inlineData": { "data": "AAAA" } }, { "text": "Here" }, { "inline_data": { "data": "aGk=" } }
        ] } }] });
        assert_eq!(read_picture(&thought).unwrap(), b"hi");
    }

    #[test]
    fn prompts_are_read_with_their_real_cost() {
        let answer = |text: &str| json!({ "candidates": [{ "content": { "parts": [{ "text": text }] } }], "usageMetadata": { "promptTokenCount": 1000, "candidatesTokenCount": 100 } });
        let (prompts, cost) = read_prompts(&answer("```json\n{\"prompts\":[\"one\",\"two\",\"three\"]}\n```"), 2).unwrap();
        assert_eq!(prompts, ["one", "two"]);
        assert_eq!(cost, Some(550));
        assert!(read_prompts(&answer("sorry"), 1).is_err());
    }

    #[test]
    fn a_result_is_matched_by_its_key() {
        assert_eq!(read_result(&json!({ "key": "a", "response": { "candidates": [] } })).unwrap().0, "a");
        let (key, answer) = read_result(&json!({ "metadata": { "key": "b" }, "error": { "code": 3, "message": "bad" } })).unwrap();
        assert_eq!((key.as_str(), answer.unwrap_err().as_str()), ("b", "Google could not make this picture: bad"));
        assert!(read_result(&json!({ "key": "c" })).unwrap().1.is_err());
        assert!(read_result(&json!({ "response": {} })).is_none());
    }

    #[test]
    fn an_upscale_sends_only_the_picture() {
        let body = upscale_body(("image/png", "AAAA".into()), "4K");
        assert_eq!(body["contents"][0]["parts"].as_array().unwrap().len(), 1);
        assert_eq!(body["generationConfig"]["imageConfig"], json!({ "task": "UPSCALE", "imageSize": "4K" }));
    }

    #[test]
    fn a_message_never_carries_the_key() {
        assert_eq!(plain("bad key AIza123 here \u{2014} sorry", "AIza123"), "bad key the key here, sorry");
    }
}
