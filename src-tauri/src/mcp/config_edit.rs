//! Adds, updates and removes one entry in an agent's config file, and leaves every other byte as it was.

use jsonc_parser::cst::{CstInputValue, CstObject, CstRootNode};
use jsonc_parser::ParseOptions;
use toml_edit::{DocumentMut, Item, TableLike};

use super::SERVER_NAME;

/// One setting of our entry, in the order it is written.
#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    Text(String),
    List(Vec<String>),
    Bool(bool),
}

pub type Entry = Vec<(&'static str, Val)>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edited {
    pub text: String,
    /// What a person is shown: exactly the text that is added, or the whole entry when one was already there, with what
    /// is taken out of it first.
    pub change: String,
}

/// What an entry for an address has. Codex refuses its whole file when one of these is beside `command`, and other
/// agents would have to guess which of the two is meant.
/// https://github.com/openai/codex/blob/main/codex-rs/config/src/mcp_types.rs
const ADDRESS_KEYS: &[&str] = &[
    "url", "httpUrl", "serverUrl", "headers", "bearer_token", "bearer_token_env_var", "http_headers", "http_headers_helper", "env_http_headers", "auth", "oauth",
    "oauth_resource",
];

/// A `type` that means an address: "http", "streamable-http", "sse".
fn is_address_type(kind: &str) -> bool {
    let kind = kind.to_ascii_lowercase();
    kind.contains("http") || kind.contains("sse")
}

fn with_taken_out(taken: &[String], entry: String) -> String {
    if taken.is_empty() { entry } else { format!("Taken out:\n{}\n\nPut in:\n{entry}", taken.join("\n")) }
}

const BOM: char = '\u{feff}';

fn unreadable(why: impl std::fmt::Display) -> String {
    format!("it could not be read ({why})")
}

// JSON and JSON with comments

fn options() -> ParseOptions {
    ParseOptions {
        allow_comments: true,
        allow_trailing_commas: true,
        allow_loose_object_property_names: false,
        allow_missing_commas: false,
        allow_single_quoted_strings: false,
        allow_hexadecimal_numbers: false,
        allow_unary_plus_numbers: false,
        allow_bare_decimal_point_numbers: false,
        allow_non_finite_numbers: false,
        allow_extended_string_escapes: false,
    }
}

fn input(v: &Val) -> CstInputValue {
    match v {
        Val::Text(s) => CstInputValue::String(s.clone()),
        Val::Bool(b) => CstInputValue::Bool(*b),
        Val::List(l) => CstInputValue::Array(l.iter().cloned().map(CstInputValue::String).collect()),
    }
}

fn json(v: &Val) -> serde_json::Value {
    match v {
        Val::Text(s) => s.clone().into(),
        Val::Bool(b) => (*b).into(),
        Val::List(l) => l.clone().into(),
    }
}

fn parse_json(text: &str) -> Result<(CstRootNode, CstObject), String> {
    let root = CstRootNode::parse(text, &options()).map_err(unreadable)?;
    let object = match root.value() {
        None => root.object_value_or_create(),
        Some(_) => root.object_value(),
    };
    let object = object.ok_or_else(|| unreadable("it does not hold settings in the usual form"))?;
    Ok((root, object))
}

/// The object under `name`. Two settings with the same name would leave us guessing which one the agent reads.
fn child(object: &CstObject, name: &str) -> Result<Option<CstObject>, String> {
    let found: Vec<_> = object.properties().into_iter().filter(|p| p.decoded_name().as_deref() == Some(name)).collect();
    match found.as_slice() {
        [] => Ok(None),
        [one] => one.object_value().map(Some).ok_or_else(|| unreadable(format!("\"{name}\" is not in the usual form"))),
        _ => Err(unreadable(format!("\"{name}\" is in it more than once"))),
    }
}

fn walk(object: CstObject, path: &[&str]) -> Result<Option<CstObject>, String> {
    let mut at = object;
    for name in path {
        match child(&at, name)? {
            Some(next) => at = next,
            None => return Ok(None),
        }
    }
    Ok(Some(at))
}

/// True when the object at `path` is there at all, whether or not our entry is.
pub fn json_has_path(text: &str, path: &[&str]) -> Result<bool, String> {
    let (_, object) = parse_json(text.trim_start_matches(BOM))?;
    Ok(walk(object, path)?.is_some())
}

pub fn json_set(text: &str, path: &[&str], entry: &Entry) -> Result<Edited, String> {
    let bom = text.starts_with(BOM);
    let body = text.trim_start_matches(BOM);
    let (root, object) = parse_json(body)?;
    let mut at = object;
    for name in path {
        at = match child(&at, name)? {
            Some(next) => next,
            None => at.object_value_or_set(name),
        };
    }
    let had = child(&at, SERVER_NAME)?;
    let was_there = had.is_some();
    let mut taken = Vec::new();
    match had {
        Some(ours) => {
            for prop in ours.properties() {
                let Some(key) = prop.decoded_name() else { continue };
                let kind = prop.value().and_then(|v| v.to_serde_value()).and_then(|v| v.as_str().map(is_address_type));
                // Connecting turns it back on when it had been switched off in the agent.
                let goes = ADDRESS_KEYS.contains(&key.as_str()) || key == "disabled" || (key == "type" && kind == Some(true));
                if goes {
                    taken.push(prop.to_string().trim().to_string());
                    prop.remove();
                }
            }
            for (key, value) in entry {
                match ours.get(key) {
                    Some(prop) if prop.value().and_then(|v| v.to_serde_value()) == Some(json(value)) => {}
                    Some(prop) => {
                        taken.push(prop.to_string().trim().to_string());
                        prop.set_value(input(value));
                    }
                    None => {
                        ours.append(key, input(value));
                    }
                }
            }
        }
        None => {
            at.append(SERVER_NAME, CstInputValue::Object(entry.iter().map(|(k, v)| (k.to_string(), input(v))).collect()));
        }
    }
    let mut new = root.to_string();
    if body.trim().is_empty() && !new.ends_with('\n') {
        new.push('\n');
    }
    let added = if was_there { None } else { inserted(body, &new) };
    let change = added.unwrap_or_else(|| at.get(SERVER_NAME).map(|p| p.to_string()).unwrap_or_default());
    Ok(Edited { text: if bom { format!("{BOM}{new}") } else { new }, change: with_taken_out(&taken, change) })
}

/// `None` when our entry is not in the file.
pub fn json_remove(text: &str, path: &[&str]) -> Result<Option<String>, String> {
    let bom = text.starts_with(BOM);
    let (root, object) = parse_json(text.trim_start_matches(BOM))?;
    let Some(at) = walk(object, path)? else { return Ok(None) };
    if child(&at, SERVER_NAME)?.is_none() {
        return Ok(None);
    }
    at.get(SERVER_NAME).expect("it was just found").remove();
    let new = root.to_string();
    Ok(Some(if bom { format!("{BOM}{new}") } else { new }))
}

/// The text `new` has and `old` does not, when `new` is `old` with one piece put in. Without the comma and line breaks
/// that join it to its neighbours.
fn inserted(old: &str, new: &str) -> Option<String> {
    let start = old.bytes().zip(new.bytes()).take_while(|(a, b)| a == b).count();
    let end = old[..].bytes().rev().zip(new.bytes().rev()).take_while(|(a, b)| a == b).count().min(old.len() - start);
    if start + end != old.len() || !new.is_char_boundary(start) || !new.is_char_boundary(new.len() - end) {
        return None;
    }
    let piece = &new[start..new.len() - end];
    Some(piece.trim_start_matches(',').trim_matches(|c| c == '\n' || c == '\r').trim_end().to_string())
}

// TOML

fn toml_item(v: &Val) -> Item {
    match v {
        Val::Text(s) => toml_edit::value(s.as_str()),
        Val::Bool(b) => toml_edit::value(*b),
        Val::List(l) => toml_edit::value(l.iter().map(String::as_str).collect::<toml_edit::Array>()),
    }
}

fn parse_toml(text: &str) -> Result<DocumentMut, String> {
    text.parse::<DocumentMut>().map_err(|e| {
        let line = e.span().map(|s| text[..s.start].matches('\n').count() + 1);
        unreadable(line.map_or_else(|| "it has a mistake in it".to_string(), |l| format!("there is a mistake on line {l}")))
    })
}

fn servers<'a>(doc: &'a DocumentMut, table: &str) -> Result<Option<&'a dyn TableLike>, String> {
    match doc.get(table) {
        None => Ok(None),
        Some(item) => item.as_table_like().map(Some).ok_or_else(|| unreadable(format!("\"{table}\" is not in the usual form"))),
    }
}

pub fn toml_set(text: &str, table: &str, entry: &Entry) -> Result<Edited, String> {
    let mut doc = parse_toml(text)?;
    let ours = servers(&doc, table)?.and_then(|s| s.get(SERVER_NAME)).is_some();
    if ours {
        let item = doc[table].as_table_like_mut().and_then(|s| s.get_mut(SERVER_NAME)).expect("it was just found");
        let ours = item.as_table_like_mut().ok_or_else(|| unreadable(format!("\"{SERVER_NAME}\" is not in the usual form")))?;
        let goes = |key: &str, item: &Item| {
            ADDRESS_KEYS.contains(&key) || (key == "type" && item.as_str().is_some_and(is_address_type)) || (key == "enabled" && item.as_bool() == Some(false))
        };
        let gone: Vec<String> = ours.iter().filter(|(k, item)| goes(k, item)).map(|(k, _)| k.to_string()).collect();
        let mut taken: Vec<String> = gone.iter().filter_map(|k| Some(toml_line(k, &ours.remove(k)?))).collect();
        for (key, value) in entry {
            let new = toml_item(value);
            let same = ours.get(key).and_then(Item::as_value).map(plain) == new.as_value().map(plain);
            if !same {
                taken.extend(ours.get(key).map(|old| toml_line(key, old)));
                ours.insert(key, new);
            }
        }
        return Ok(Edited { text: doc.to_string(), change: with_taken_out(&taken, toml_block(table, entry)) });
    }
    let block = toml_block(table, entry);
    let gap = match text {
        "" => "",
        t if t.ends_with('\n') => "\n",
        _ => "\n\n",
    };
    let new = format!("{text}{gap}{block}\n");
    // Appending is only wrong when the servers are written on one line, which TOML does not let us extend.
    let ok = parse_toml(&new).is_ok_and(|d| matches!(servers(&d, table), Ok(Some(s)) if s.get(SERVER_NAME).is_some()));
    if !ok {
        return Err(unreadable(format!("\"{table}\" is written on one line, so nothing can be added safely")));
    }
    Ok(Edited { text: new, change: block })
}

fn plain(v: &toml_edit::Value) -> String {
    v.clone().decorated("", "").to_string()
}

/// One setting on one line, a table of its own included.
fn toml_line(key: &str, item: &Item) -> String {
    format!("{key} = {}", item.clone().into_value().map(|v| plain(&v)).unwrap_or_default())
}

fn toml_block(table: &str, entry: &Entry) -> String {
    let lines: Vec<String> = entry.iter().map(|(k, v)| format!("{k} = {}", toml_item(v))).collect();
    format!("[{table}.{SERVER_NAME}]\n{}", lines.join("\n"))
}

pub fn toml_remove(text: &str, table: &str) -> Result<Option<String>, String> {
    let mut doc = parse_toml(text)?;
    if servers(&doc, table)?.and_then(|s| s.get(SERVER_NAME)).is_none() {
        return Ok(None);
    }
    doc[table].as_table_like_mut().expect("it was just found").remove(SERVER_NAME);
    // Cutting the lines keeps comments around our entry, which the parser would drop with it. It is used only when
    // what is left means the same as the file without our entry.
    let cut = cut_block(text, table);
    let same = |a: &DocumentMut| meaning(a.as_table()) == meaning(doc.as_table());
    if parse_toml(&cut).is_ok_and(|d| same(&d)) {
        return Ok(Some(cut));
    }
    Ok(Some(doc.to_string()))
}

/// The settings with their layout left out. An empty parent table counts as none.
fn meaning(t: &dyn TableLike) -> Vec<(String, String)> {
    let mut all = Vec::new();
    collect(t, "", &mut all);
    all.sort();
    all
}

fn collect(t: &dyn TableLike, at: &str, all: &mut Vec<(String, String)>) {
    for (k, item) in t.iter() {
        let name = format!("{at}/{k}");
        if let Some(v) = item.as_value().filter(|v| !v.is_inline_table()) {
            all.push((name, plain(v)));
        } else if let Some(t) = item.as_table_like() {
            collect(t, &name, all);
        } else if let Some(a) = item.as_array_of_tables() {
            for (i, t) in a.iter().enumerate() {
                collect(t, &format!("{name}/{i}"), all);
            }
        }
    }
}

fn cut_block(text: &str, table: &str) -> String {
    let own = [format!("[{table}.{SERVER_NAME}]"), format!("[{table}.\"{SERVER_NAME}\"]")];
    let sub = [format!("[{table}.{SERVER_NAME}."), format!("[{table}.\"{SERVER_NAME}\".")];
    let is_ours = |l: &str| own.iter().chain(&sub).any(|h| l.trim_start().starts_with(h.as_str()));
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let mut keep = vec![true; lines.len()];
    let mut i = 0;
    while i < lines.len() {
        if !is_ours(lines[i]) {
            i += 1;
            continue;
        }
        let next = (i + 1..lines.len()).find(|&n| lines[n].trim_start().starts_with('[')).unwrap_or(lines.len());
        // Comments and blank lines right before the next heading belong to it.
        let mut end = next;
        while end > i + 1 && (lines[end - 1].trim().is_empty() || lines[end - 1].trim_start().starts_with('#')) {
            end -= 1;
        }
        keep[i..end].fill(false);
        // The blank line put in with the entry.
        if i > 0 && lines[i - 1].trim().is_empty() && (end == lines.len() || lines[end].trim().is_empty()) {
            keep[i - 1] = false;
        }
        i = next;
    }
    lines.iter().zip(keep).filter(|(_, k)| *k).map(|(l, _)| *l).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry() -> Entry {
        vec![("command", Val::Text("/Applications/Nana Studio.app/x".into())), ("args", Val::List(vec!["mcp".into(), "--agent".into(), "a".into()]))]
    }

    const PATH: &[&str] = &["mcpServers"];

    /// Same file with our entry put in: taking the shown change (and its comma) back out gives the original.
    fn check_json(old: &str) -> String {
        let new = json_set(old, PATH, &entry()).unwrap();
        assert!(new.text.contains(&new.change), "{}\n---\n{}", new.text, new.change);
        assert!(new.change.contains("\"nanastudio\""));
        let v: serde_json::Value = jsonc_parser_value(&new.text);
        assert_eq!(v["mcpServers"]["nanastudio"]["command"], "/Applications/Nana Studio.app/x");
        assert_eq!(v["mcpServers"]["nanastudio"]["args"][2], "a");
        new.text
    }

    fn jsonc_parser_value(text: &str) -> serde_json::Value {
        CstRootNode::parse(text.trim_start_matches(BOM), &options()).unwrap().to_serde_value().unwrap()
    }

    #[test]
    fn adds_to_an_existing_json_file_and_takes_it_out_again() {
        let old = "{\n  \"numStartups\": 12,\n  \"big\": 1.50e3,\n  \"mcpServers\": {\n    \"other\": { \"command\":   \"x\" }\n  },\n  \"last\": \"\\u00e9\"\n}\n";
        let new = check_json(old);
        assert_eq!(new, "{\n  \"numStartups\": 12,\n  \"big\": 1.50e3,\n  \"mcpServers\": {\n    \"other\": { \"command\":   \"x\" },\n    \"nanastudio\": {\n      \"command\": \"/Applications/Nana Studio.app/x\",\n      \"args\": [\"mcp\", \"--agent\", \"a\"]\n    }\n  },\n  \"last\": \"\\u00e9\"\n}\n");
        assert_eq!(json_remove(&new, PATH).unwrap().unwrap(), old);
    }

    #[test]
    fn keeps_comments_tabs_and_trailing_commas() {
        let old = "// mine\n{\n\t/* a */ \"theme\": \"dark\", // why\n\t\"mcpServers\": {\n\t\t// keep me\n\t\t\"other\": {\"url\": \"http://x\"}, // and me\n\t},\n}\n";
        let new = check_json(old);
        for kept in ["// mine", "/* a */", "// why", "// keep me", "// and me", "\n\t\t\"nanastudio\""] {
            assert!(new.contains(kept), "{kept} is gone:\n{new}");
        }
        assert_eq!(json_remove(&new, PATH).unwrap().unwrap(), old);
    }

    #[test]
    fn makes_what_is_missing() {
        for old in ["", "{}", "{\n}\n", "{\n  \"a\": 1\n}", "\n"] {
            check_json(old);
        }
        let new = json_set("{\n  \"a\": 1\n}", PATH, &entry()).unwrap();
        assert!(new.change.trim_start().starts_with("\"mcpServers\""), "{}", new.change);
    }

    #[test]
    fn keeps_windows_line_ends_and_the_byte_order_mark() {
        let old = "\u{feff}{\r\n  \"mcpServers\": {\r\n    \"o\": {}\r\n  }\r\n}\r\n";
        let new = check_json(old);
        assert!(new.starts_with(BOM) && !new.replace("\r\n", "").contains('\n'));
        assert_eq!(json_remove(&new, PATH).unwrap().unwrap(), old);
    }

    #[test]
    fn updates_our_entry_in_place_and_keeps_what_the_person_added_to_it() {
        let old = "{\"mcpServers\": {\"nanastudio\": {\"command\": \"/old\", \"alwaysAllow\": [\"get_status\"], \"disabled\": true}, \"z\": {}}}";
        let new = json_set(old, PATH, &entry()).unwrap();
        let v = jsonc_parser_value(&new.text);
        assert_eq!(v["mcpServers"]["nanastudio"]["command"], "/Applications/Nana Studio.app/x");
        assert_eq!(v["mcpServers"]["nanastudio"]["alwaysAllow"][0], "get_status");
        assert!(v["mcpServers"]["nanastudio"].get("disabled").is_none());
        assert!(v["mcpServers"].get("z").is_some());
        let again = json_set(&new.text, PATH, &entry()).unwrap();
        assert_eq!(again.text, new.text);
    }

    #[test]
    fn an_entry_with_an_address_becomes_one_with_a_command_only() {
        for kind in ["http", "sse", "streamable-http", "streamableHttp"] {
            let old = format!(
                "{{\"mcpServers\": {{\"nanastudio\": {{\"type\": \"{kind}\", \"url\": \"http://127.0.0.1:1/mcp\", \"httpUrl\": \"b\", \"serverUrl\": \"c\", \"headers\": {{\"A\": \"b\"}}, \"timeout\": 5}}, \"o\": {{\"url\": \"keep\"}}}}}}"
            );
            let new = json_set(&old, PATH, &entry()).unwrap();
            let v = jsonc_parser_value(&new.text);
            assert_eq!(v["mcpServers"]["nanastudio"], serde_json::json!({"timeout": 5, "command": "/Applications/Nana Studio.app/x", "args": ["mcp", "--agent", "a"]}));
            assert_eq!(v["mcpServers"]["o"]["url"], "keep");
            for shown in [&format!("\"type\": \"{kind}\""), "\"url\": \"http://127.0.0.1:1/mcp\"", "\"httpUrl\"", "\"serverUrl\"", "\"headers\"", "Taken out:", "Put in:", "\"command\""] {
                assert!(new.change.contains(shown), "{shown} is not shown:\n{}", new.change);
            }
        }
        // A type of ours is swapped in, and what was there is shown.
        let with_type: Entry = [vec![("type", Val::Text("stdio".into()))], entry()].concat();
        let new = json_set("{\"mcpServers\": {\"nanastudio\": {\"type\": \"http\", \"url\": \"x\"}}}", PATH, &with_type).unwrap();
        assert_eq!(jsonc_parser_value(&new.text)["mcpServers"]["nanastudio"]["type"], "stdio");
        assert!(new.change.contains("\"type\": \"http\""));
    }

    #[test]
    fn a_codex_entry_with_an_address_becomes_one_with_a_command_only() {
        let old = "[mcp_servers.nanastudio]\nurl = \"http://127.0.0.1:1/mcp\"\ntype = \"http\"\nbearer_token_env_var = \"T\"\nenv_http_headers = { A = \"B\" }\ntool_timeout_sec = 45 # mine\n\n[mcp_servers.nanastudio.http_headers]\nX = \"y\"\n\n[mcp_servers.o]\nurl = \"keep\"\n";
        let new = toml_set(old, "mcp_servers", &entry()).unwrap();
        let d: DocumentMut = new.text.parse().unwrap();
        let keys: Vec<&str> = d["mcp_servers"]["nanastudio"].as_table_like().unwrap().iter().map(|(k, _)| k).collect();
        assert_eq!(keys, ["tool_timeout_sec", "command", "args"], "{}", new.text);
        assert!(new.text.contains("45 # mine") && new.text.contains("[mcp_servers.o]\nurl = \"keep\""), "{}", new.text);
        for shown in ["url = \"http://127.0.0.1:1/mcp\"", "type = \"http\"", "bearer_token_env_var = \"T\"", "env_http_headers = {", "http_headers = { X = \"y\" }", "command = "] {
            assert!(new.change.contains(shown), "{shown} is not shown:\n{}", new.change);
        }
        // Written with dots, on one line, or with quotes, it is the same entry.
        for old in ["mcp_servers.nanastudio.url = \"x\"\n", "[mcp_servers]\nnanastudio = { url = \"x\" }\n", "[mcp_servers.\"nanastudio\"]\n\"url\" = \"x\"\n"] {
            let d: DocumentMut = toml_set(old, "mcp_servers", &entry()).unwrap().text.parse().unwrap();
            assert!(d["mcp_servers"]["nanastudio"].get("url").is_none() && d["mcp_servers"]["nanastudio"].get("command").is_some(), "{d}");
        }
    }

    #[test]
    fn refuses_json_it_cannot_read() {
        for bad in ["{\"a\": }", "{\"mcpServers\": []}", "[]", "{\"a\": 1", "{'a': 1}", "{\"mcpServers\": {}, \"mcpServers\": {}}", "nope"] {
            assert!(json_set(bad, PATH, &entry()).is_err(), "{bad}");
            assert!(json_remove(bad, PATH).is_err(), "{bad}");
        }
        assert_eq!(json_remove("{\"mcpServers\": {}}", PATH), Ok(None));
        assert_eq!(json_remove("{}", PATH), Ok(None));
    }

    fn check_toml(old: &str) {
        let new = toml_set(old, "mcp_servers", &entry()).unwrap();
        assert!(new.text.starts_with(old), "the old text changed:\n{}", new.text);
        assert!(new.text.contains(&new.change));
        let d: DocumentMut = new.text.parse().unwrap();
        assert_eq!(d["mcp_servers"]["nanastudio"]["command"].as_str(), Some("/Applications/Nana Studio.app/x"));
        let back = toml_remove(&new.text, "mcp_servers").unwrap().unwrap();
        assert_eq!(back.trim_end_matches('\n'), old.trim_end_matches('\n'));
    }

    #[test]
    fn toml_is_added_at_the_end_and_comes_out_clean() {
        check_toml("");
        check_toml("model = \"x\" # mine\n");
        check_toml("model = \"x\"");
        check_toml("# top\n[mcp_servers.other]\ncommand = \"o\"   # keep\n\n[projects.\"/a b\"]\ntrust_level = \"trusted\"\n# last words\n");
        check_toml("[mcp_servers]\n[mcp_servers.o]\nurl = \"http://x\"\n");
        check_toml("mcp_servers.o.command = \"x\"\n");
    }

    #[test]
    fn toml_in_the_middle_comes_out_without_its_neighbours() {
        let old = "[a]\nx = 1\n\n[mcp_servers.nanastudio]\ncommand = \"/x\"\nargs = [\n  \"mcp\",\n]\n\n[mcp_servers.nanastudio.tools.get_card]\napproval_mode = \"approve\"\n\n# about b\n[b]\ny = 2\n";
        assert_eq!(toml_remove(old, "mcp_servers").unwrap().unwrap(), "[a]\nx = 1\n\n# about b\n[b]\ny = 2\n");
        assert_eq!(toml_remove("[a]\nx = 1\n", "mcp_servers"), Ok(None));
    }

    #[test]
    fn toml_updates_in_place() {
        let old = "[mcp_servers.nanastudio]\ncommand = \"/old\"\nenabled = false\ntool_timeout_sec = 45 # mine\n\n[z]\na = 1 # b\n";
        let new = toml_set(old, "mcp_servers", &entry()).unwrap().text;
        assert!(new.contains("tool_timeout_sec = 45 # mine") && new.contains("a = 1 # b") && !new.contains("enabled") && !new.contains("/old"), "{new}");
        assert_eq!(toml_set(&new, "mcp_servers", &entry()).unwrap().text, new);
    }

    #[test]
    fn refuses_toml_it_cannot_read_and_never_quotes_the_file() {
        for bad in ["a = \"sk-secret", "mcp_servers = 3", "mcp_servers = { o = { command = \"x\" } }"] {
            let e = toml_set(bad, "mcp_servers", &entry()).unwrap_err();
            assert!(!e.contains("sk-secret"), "{e}");
        }
    }
}
