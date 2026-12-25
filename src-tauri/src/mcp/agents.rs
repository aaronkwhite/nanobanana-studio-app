//! The agents that can be connected, and the change each one needs. Where every path and format comes from is next to it.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use super::config_edit::{self as edit, Edited, Entry, Val};
use super::{store, SERVER_NAME, SKILL};
use crate::engine::{AgentConnection, Engine, EngineError};

type Result<T> = std::result::Result<T, EngineError>;

/// What pressing Connect will do. Nothing has been changed yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectPreview {
    /// The file that changes. Empty for "another agent", which has none.
    pub path: String,
    /// Exactly the text that is put in the file, after what is taken out when our entry was there in another form. For
    /// "another agent": the address, the token and the command.
    pub change: String,
    /// The agent only sees the change after it is closed and opened again.
    pub restart_needed: bool,
    /// One or two plain sentences: the backup, the skill, and what to do next.
    pub note: String,
}

#[derive(Debug)]
enum Config {
    /// Servers are listed under `mcpServers`. The flags add the fields some agents want.
    Servers { file: &'static str, stdio: bool, all_tools: bool },
    /// `[mcp_servers.<name>]`
    Codex { file: &'static str },
    OpenCode { dir: &'static str },
    ByHand,
}

#[derive(Debug)]
pub struct Agent {
    pub id: &'static str,
    pub name: &'static str,
    config: Config,
    /// The folder it looks for skills in.
    skills: Option<&'static str>,
    /// It is on this Mac when one of these is in the home folder, or one of the apps is installed.
    signs: &'static [&'static str],
    apps: &'static [&'static str],
    after: &'static str,
}

/// Read by Codex, Gemini CLI, Cursor, Copilot, Devin and OpenCode.
const SHARED_SKILLS: &str = ".agents/skills";

pub static ALL: &[Agent] = &[
    // https://code.claude.com/docs/en/mcp (user scope) and /skills
    Agent {
        id: "claude_code",
        name: "Claude Code",
        config: Config::Servers { file: ".claude.json", stdio: true, all_tools: false },
        skills: Some(".claude/skills"),
        signs: &[".claude.json", ".claude", ".local/bin/claude"],
        apps: &[],
        after: "Start a new Claude Code session to use it.",
    },
    // https://modelcontextprotocol.io/docs/develop/connect-local-servers. Skills are uploaded by hand:
    // https://support.claude.com/en/articles/12512180-use-skills-in-claude
    Agent {
        id: "claude_desktop",
        name: "Claude Desktop",
        config: Config::Servers { file: "Library/Application Support/Claude/claude_desktop_config.json", stdio: false, all_tools: false },
        skills: None,
        signs: &[],
        apps: &["Claude.app"],
        after: "Quit Claude completely and open it again.",
    },
    // https://learn.chatgpt.com/docs/extend/mcp: the desktop app, the CLI and the IDE extension share this file.
    // https://learn.chatgpt.com/docs/build-skills
    Agent {
        id: "codex",
        name: "Codex",
        config: Config::Codex { file: ".codex/config.toml" },
        skills: Some(SHARED_SKILLS),
        signs: &[".codex"],
        apps: &["Codex.app", "ChatGPT.app"],
        after: "This also connects ChatGPT for Mac. Quit Codex or ChatGPT and open it again.",
    },
    // https://antigravity.google/docs/mcp and /skills. Its own skill folder is the one all its versions read.
    Agent {
        id: "antigravity",
        name: "Antigravity",
        config: Config::Servers { file: ".gemini/config/mcp_config.json", stdio: false, all_tools: false },
        skills: Some(".gemini/config/skills"),
        signs: &[".gemini/config", ".gemini/antigravity", ".gemini/antigravity-cli"],
        apps: &["Antigravity.app", "Antigravity IDE.app"],
        after: "Restart Antigravity to use it.",
    },
    // https://github.com/google-gemini/gemini-cli/blob/main/docs/tools/mcp-server.md and docs/cli/skills.md
    Agent {
        id: "gemini_cli",
        name: "Gemini CLI",
        config: Config::Servers { file: ".gemini/settings.json", stdio: false, all_tools: false },
        skills: Some(SHARED_SKILLS),
        signs: &[".gemini/settings.json"],
        apps: &[],
        after: "Start Gemini CLI again to use it.",
    },
    // https://cursor.com/docs/mcp and /docs/skills
    Agent {
        id: "cursor",
        name: "Cursor",
        config: Config::Servers { file: ".cursor/mcp.json", stdio: true, all_tools: false },
        skills: Some(SHARED_SKILLS),
        signs: &[".cursor"],
        apps: &["Cursor.app"],
        after: "Restart Cursor to use it.",
    },
    // https://code.visualstudio.com/docs/agents/reference/mcp-configuration: the Copilot harness and Copilot CLI read
    // this file. The editor's own mcp.json belongs to the older harness, which goes away in February 2027.
    // https://docs.github.com/en/copilot/how-tos/copilot-cli/customize-copilot/add-skills
    Agent {
        id: "vs_code",
        name: "VS Code",
        config: Config::Servers { file: ".copilot/mcp-config.json", stdio: true, all_tools: true },
        skills: Some(SHARED_SKILLS),
        signs: &[".copilot", ".vscode"],
        apps: &["Visual Studio Code.app"],
        after: "Start a new Copilot chat to use it. In VS Code, choose Copilot as the agent, not Local.",
    },
    // https://docs.devin.ai/desktop/devin-local/customizations and /cli/extensibility/mcp/configuration
    Agent {
        id: "devin",
        name: "Devin Desktop",
        config: Config::Servers { file: ".config/devin/mcp_config.json", stdio: false, all_tools: false },
        skills: Some(SHARED_SKILLS),
        signs: &[".config/devin", ".codeium/windsurf"],
        apps: &["Devin.app", "Devin Desktop.app", "Windsurf.app"],
        after: "Restart Devin Desktop to use it.",
    },
    // https://opencode.ai/docs/mcp-servers, /config and /migrate-v1
    Agent {
        id: "opencode",
        name: "OpenCode",
        config: Config::OpenCode { dir: ".config/opencode" },
        skills: Some(SHARED_SKILLS),
        signs: &[".config/opencode", ".opencode"],
        apps: &["OpenCode.app"],
        after: "Restart OpenCode to use it.",
    },
    Agent { id: "other", name: "Another agent", config: Config::ByHand, skills: None, signs: &[], apps: &[], after: "" },
];

pub fn find(id: &str) -> Option<&'static Agent> {
    ALL.iter().find(|a| a.id == id)
}

pub fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from)
}

/// One row for each agent, connected or not, in the order they are shown.
pub fn connections(engine: &Engine, data_dir: &Path) -> Vec<AgentConnection> {
    let place = Place::real(data_dir).ok();
    ALL.iter()
        .map(|a| {
            let seen = engine.agent_activity(a.id).unwrap_or_default();
            AgentConnection {
                id: a.id.into(),
                name: a.name.into(),
                connected: place.as_ref().is_some_and(|p| p.connected(a)),
                installed: place.as_ref().is_some_and(|p| p.installed(a)),
                last_active: seen.last_active,
                running: seen.running,
                waiting: seen.waiting,
            }
        })
        .collect()
}

pub fn connect_preview(data_dir: &Path, id: &str) -> Result<ConnectPreview> {
    Place::real(data_dir)?.preview(known(id)?)
}

pub fn connect_agent(data_dir: &Path, id: &str) -> Result<()> {
    Place::real(data_dir)?.connect(known(id)?)
}

pub fn disconnect_agent(data_dir: &Path, id: &str) -> Result<()> {
    Place::real(data_dir)?.disconnect(known(id)?)
}

/// Call once when the app starts, after the engine is open. An app update brings a new guide: agents that are connected
/// and still have the copy we wrote get it. A copy the person edited stays, and no agent gets one it did not have.
pub fn refresh_skills(data_dir: &Path) {
    match Place::real(data_dir) {
        Ok(place) => place.refresh_skills(),
        Err(e) => log::warn!("the agents' guides were not checked: {e}"),
    }
}

fn known(id: &str) -> Result<&'static Agent> {
    find(id).ok_or_else(|| fail("unknown_agent", "Nana Studio does not know this agent."))
}

fn fail(code: &'static str, message: impl Into<String>) -> EngineError {
    EngineError { code, message: message.into() }
}

/// Two clicks at once must not both read the same old file.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// Where things are on this Mac. Tests use a temporary one.
struct Place {
    home: PathBuf,
    data_dir: PathBuf,
    exe: PathBuf,
    /// The two folders apps belong in.
    apps: Vec<PathBuf>,
    /// Only an app in one of them can be connected. A debug build runs from its build folder.
    must_be_installed: bool,
}

/// A change worked out but not made.
struct Plan {
    /// The file itself, with links followed, so a linked settings file stays a link.
    file: PathBuf,
    old: Option<String>,
    new: Edited,
}

/// A skill folder as it was before we touched it.
struct SkillBefore {
    dir: &'static str,
    text: Option<String>,
    noted: Option<String>,
    /// The folders that were not there, the innermost first.
    made: Vec<PathBuf>,
}

impl Place {
    fn real(data_dir: &Path) -> Result<Self> {
        let mut home = home().ok_or_else(|| fail("no_home", "The home folder could not be found."))?;
        // A debug run on test data must not change the real agents on this Mac.
        if cfg!(debug_assertions) && std::env::var_os("NANA_DATA_DIR").is_some() {
            home = data_dir.join("home");
        }
        let exe = std::env::current_exe().map_err(|_| fail("no_app", "Nana Studio could not find itself on this Mac."))?;
        let apps = vec![PathBuf::from("/Applications"), home.join("Applications")];
        Ok(Place { home, data_dir: data_dir.to_path_buf(), exe, apps, must_be_installed: !cfg!(debug_assertions) })
    }

    fn installed(&self, a: &Agent) -> bool {
        matches!(a.config, Config::ByHand)
            || a.signs.iter().any(|s| self.home.join(s).exists())
            || a.apps.iter().any(|app| self.apps.iter().any(|dir| dir.join(app).exists()))
    }

    /// We gave it a token, and its settings start the app from where it is now. After the app moved, the old entry
    /// starts nothing, so it has to be connected again.
    fn connected(&self, a: &Agent) -> bool {
        store::token(&self.data_dir, a.id).is_some() && (matches!(a.config, Config::ByHand) || self.command(a).is_some_and(|c| Path::new(&c) == self.exe))
    }

    /// The program our entry in the agent's settings starts.
    fn command(&self, a: &Agent) -> Option<String> {
        let text = fs::read_to_string(self.config_file(a)?).ok().filter(|t| t.contains(SERVER_NAME))?;
        let text = text.trim_start_matches('\u{feff}');
        if let Config::Codex { .. } = a.config {
            let doc: toml_edit::DocumentMut = text.parse().ok()?;
            return Some(doc.get("mcp_servers")?.get(SERVER_NAME)?.get("command")?.as_str()?.to_string());
        }
        let v: serde_json::Value = jsonc_parser::cst::CstRootNode::parse(text, &Default::default()).ok()?.to_serde_value()?;
        let command = match a.config {
            Config::OpenCode { .. } => [&v["mcp"]["servers"][SERVER_NAME], &v["mcp"][SERVER_NAME]].into_iter().find(|e| e.is_object())?["command"][0].clone(),
            _ => v["mcpServers"][SERVER_NAME]["command"].clone(),
        };
        command.as_str().map(str::to_string)
    }

    fn config_file(&self, a: &Agent) -> Option<PathBuf> {
        match a.config {
            Config::Servers { file, .. } | Config::Codex { file } => Some(self.home.join(file)),
            Config::OpenCode { dir } => {
                let dir = self.home.join(dir);
                let (json, jsonc) = (dir.join("opencode.json"), dir.join("opencode.jsonc"));
                let ours = |p: &PathBuf| fs::read_to_string(p).is_ok_and(|t| t.contains(SERVER_NAME));
                Some(if !ours(&json) && jsonc.exists() { jsonc } else { json })
            }
            Config::ByHand => None,
        }
    }

    fn args(&self, a: &Agent) -> Vec<String> {
        vec!["mcp".into(), "--agent".into(), a.id.into()]
    }

    fn plan(&self, a: &Agent) -> Result<Plan> {
        let file = follow(self.config_file(a).expect("an agent with a settings file"))?;
        let old = read(&file)?;
        let text = old.as_deref().unwrap_or("");
        let exe = self.exe.to_string_lossy().to_string();
        let new = match a.config {
            Config::Servers { stdio, all_tools, .. } => {
                let mut entry: Entry = Vec::new();
                if stdio {
                    entry.push(("type", Val::Text("stdio".into())));
                }
                entry.push(("command", Val::Text(exe)));
                entry.push(("args", Val::List(self.args(a))));
                if all_tools {
                    entry.push(("tools", Val::List(vec!["*".into()])));
                }
                edit::json_set(text, &["mcpServers"], &entry)
            }
            Config::Codex { .. } => edit::toml_set(text, "mcp_servers", &vec![("command", Val::Text(exe)), ("args", Val::List(self.args(a)))]),
            Config::OpenCode { .. } => opencode_path(text).and_then(|path| {
                let mut entry: Entry = vec![("type", Val::Text("local".into())), ("command", Val::List([vec![exe], self.args(a)].concat()))];
                if path.len() == 1 {
                    entry.push(("enabled", Val::Bool(true)));
                }
                edit::json_set(text, path, &entry)
            }),
            Config::ByHand => unreachable!("it has no settings file"),
        };
        let new = new.map_err(|why| cannot_edit(a, &file, &why))?;
        if old.as_deref() != Some(&new.text) {
            refuse_read_only(&file)?;
        }
        Ok(Plan { file, old, new })
    }

    fn preview(&self, a: &'static Agent) -> Result<ConnectPreview> {
        self.check_app_place()?;
        if matches!(a.config, Config::ByHand) {
            return self.by_hand(a);
        }
        let plan = self.plan(a)?;
        let mut note = String::new();
        if plan.old.is_some() {
            note.push_str("Nothing else in the file changes, and a backup is saved beside it. ");
        }
        match a.skills {
            Some(dir) => note.push_str(&format!("A short guide for the agent is added in ~/{dir}/nana-studio. ")),
            None => note.push_str(&format!("To add the guide as a skill, upload {} in Claude's settings under Skills. ", self.zip().display())),
        }
        note.push_str(a.after);
        Ok(ConnectPreview { path: plan.file.display().to_string(), change: plan.new.change, restart_needed: true, note })
    }

    fn by_hand(&self, a: &Agent) -> Result<ConnectPreview> {
        let token = store::offer_token(&self.data_dir, a.id).map_err(cannot_save)?;
        let address = match store::port(&self.data_dir) {
            Some(port) => format!("http://127.0.0.1:{port}/mcp"),
            None => "Turn on agents to get the address".to_string(),
        };
        let command = format!("\"{}\" {}", self.exe.display(), self.args(a).join(" "));
        Ok(ConnectPreview {
            path: String::new(),
            change: format!("Address: {address}\nToken: {token}\nCommand: {command}"),
            restart_needed: false,
            note: "Use the command if the agent starts its tools itself. Otherwise use the address, and send the token as \"Authorization: Bearer\" and the token. Keep the token private. It works once you press Connect.".into(),
        })
    }

    fn connect(&self, a: &'static Agent) -> Result<()> {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        self.check_app_place()?;
        if matches!(a.config, Config::ByHand) {
            return store::ensure_token(&self.data_dir, a.id).map_err(cannot_save);
        }
        let plan = self.plan(a)?;
        let had = store::token(&self.data_dir, a.id).is_some();
        store::ensure_token(&self.data_dir, a.id).map_err(cannot_save)?;
        let skill = a.skills.map(|dir| self.skill_now(dir));
        let done = self.install_skill(a).and_then(|()| write(&plan.file, plan.old.as_deref(), &plan.new.text));
        if done.is_err() {
            if let Some(before) = skill {
                self.put_skill_back(before);
            }
            if !had {
                let _ = store::remove_token(&self.data_dir, a.id);
            }
        }
        done
    }

    fn disconnect(&self, a: &'static Agent) -> Result<()> {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        // The token goes first: whatever happens to the file, the agent is out.
        store::remove_token(&self.data_dir, a.id).map_err(cannot_save)?;
        if let Some(path) = self.config_file(a) {
            let file = follow(path)?;
            if let Some(old) = read(&file)? {
                let new = match a.config {
                    Config::Codex { .. } => edit::toml_remove(&old, "mcp_servers"),
                    Config::OpenCode { .. } => remove_opencode(&old),
                    _ => edit::json_remove(&old, &["mcpServers"]),
                };
                if let Some(new) = new.map_err(|why| cannot_edit(a, &file, &why))? {
                    write(&file, Some(&old), &new)?;
                }
            }
        }
        self.remove_skill(a);
        Ok(())
    }

    /// Opened from the disk image or straight from Downloads, macOS runs the app from a place that goes away.
    fn check_app_place(&self) -> Result<()> {
        let passing = self.exe.starts_with("/Volumes") || self.exe.to_string_lossy().contains("/AppTranslocation/");
        if passing || (self.must_be_installed && !self.apps.iter().any(|dir| self.exe.starts_with(dir))) {
            return Err(fail("app_not_in_applications", "Move Nana Studio to the Applications folder and open it from there, then connect the agent."));
        }
        Ok(())
    }

    fn zip(&self) -> PathBuf {
        self.data_dir.join("nana-studio-skill.zip")
    }

    fn install_skill(&self, a: &Agent) -> Result<()> {
        let Some(dir) = a.skills else {
            return fs::create_dir_all(&self.data_dir).and_then(|()| fs::write(self.zip(), zip_one("nana-studio/SKILL.md", SKILL.as_bytes()))).map_err(cannot_save);
        };
        let file = self.skill(dir);
        if let Some(text) = read(&file)? {
            if self.unfinished(dir, &text) {
                return self.write_skill(dir);
            }
            if !is_our_skill(&text) {
                return Err(fail("skill_taken", format!("{} is there already and is not ours, so nothing was changed. Move it away, then connect again.", file.display())));
            }
            if text != SKILL && !self.untouched(dir, &text) {
                return Ok(());
            }
        }
        self.write_skill(dir)
    }

    fn skill(&self, dir: &str) -> PathBuf {
        self.home.join(dir).join("nana-studio/SKILL.md")
    }

    fn write_skill(&self, dir: &str) -> Result<()> {
        let file = follow(self.skill(dir))?;
        put(&file, SKILL).and_then(|()| store::save_last_skill(&self.data_dir, dir, SKILL)).map_err(cannot_save)
    }

    /// Empty, or cut short before we noted that it was finished. A shorter copy after that is the person's own edit.
    fn unfinished(&self, dir: &str, text: &str) -> bool {
        text.trim().is_empty() || (text != SKILL && SKILL.starts_with(text) && store::last_skill(&self.data_dir, dir).as_deref() != Some(SKILL))
    }

    fn skill_now(&self, dir: &'static str) -> SkillBefore {
        let file = self.skill(dir);
        let made = file.ancestors().skip(1).take_while(|p| !p.exists()).map(Path::to_path_buf).collect();
        SkillBefore { dir, text: fs::read_to_string(&file).ok(), noted: store::last_skill(&self.data_dir, dir), made }
    }

    /// After a connection that did not work out.
    fn put_skill_back(&self, before: SkillBefore) {
        let file = self.skill(before.dir);
        match &before.text {
            Some(text) if fs::read_to_string(&file).is_ok_and(|now| now != *text) => {
                let _ = follow(file).map(|file| put(&file, text));
            }
            Some(_) => {}
            None if before.made.is_empty() && !file.exists() => {}
            None => {
                let _ = fs::remove_file(&file);
                // The folders we made, from the inside out. Each only goes when it is empty.
                for folder in &before.made {
                    let _ = fs::remove_dir(folder);
                }
            }
        }
        if let Some(noted) = &before.noted {
            let _ = store::save_last_skill(&self.data_dir, before.dir, noted);
        }
    }

    /// Exactly what we last wrote there, so the person has not edited it.
    fn untouched(&self, dir: &str, text: &str) -> bool {
        store::last_skill(&self.data_dir, dir).as_deref() == Some(text)
    }

    fn refresh_skills(&self) {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        for a in ALL.iter().filter(|a| self.connected(a)) {
            let done = match a.skills {
                Some(dir) => match fs::read_to_string(self.skill(dir)) {
                    Ok(text) if text != SKILL && (self.untouched(dir, &text) || self.unfinished(dir, &text)) => self.write_skill(dir),
                    _ => Ok(()),
                },
                // The ZIP to upload by hand lives in our own folder.
                None if self.zip().exists() => self.install_skill(a),
                None => Ok(()),
            };
            if let Err(e) = done {
                log::warn!("the guide for {} was not updated: {e}", a.name);
            }
        }
    }

    /// Stays while another agent we connected reads the same folder, and when the person edited it.
    fn remove_skill(&self, a: &Agent) {
        let Some(dir) = a.skills else { return };
        if ALL.iter().any(|b| b.id != a.id && b.skills == a.skills && store::token(&self.data_dir, b.id).is_some() && self.command(b).is_some()) {
            return;
        }
        let file = self.skill(dir);
        if fs::read_to_string(&file).is_ok_and(|t| self.untouched(dir, &t)) {
            let _ = fs::remove_file(&file);
            // Only goes when it is empty.
            let _ = fs::remove_dir(file.parent().expect("a file in a folder"));
        }
    }
}

/// The file itself, with links followed. A link that leads nowhere is refused, because writing there would replace it.
fn follow(path: PathBuf) -> Result<PathBuf> {
    match fs::canonicalize(&path) {
        Ok(file) => Ok(file),
        Err(e) => match path.ancestors().find(|p| fs::symlink_metadata(p).is_ok()) {
            Some(there) if fs::canonicalize(there).is_err() => {
                Err(fail("broken_link", format!("{} is a link that cannot be followed ({}), so nothing was changed. Fix the link, then try again.", there.display(), e.kind())))
            }
            // Nothing is there yet.
            _ if e.kind() == std::io::ErrorKind::NotFound => Ok(path),
            _ => Err(fail("config_unreadable", format!("Nana Studio could not read {} ({}). Nothing was changed.", path.display(), e.kind()))),
        },
    }
}

fn refuse_read_only(file: &Path) -> Result<()> {
    if fs::metadata(file).is_ok_and(|m| m.permissions().readonly()) {
        return Err(fail("read_only", format!("{} is read-only, so it was not changed. Allow changes to it, then try again.", file.display())));
    }
    Ok(())
}

/// Writes the whole file under another name, then swaps it in, so nobody ever sees half of it.
fn put(file: &Path, text: &str) -> std::io::Result<()> {
    let parent = file.parent().expect("a file in a folder");
    fs::create_dir_all(parent)?;
    let temp = parent.join(format!(".nana-{}", uuid::Uuid::new_v4().simple()));
    let write = || -> std::io::Result<()> {
        let mut f = fs::OpenOptions::new().write(true).create_new(true).open(&temp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        fs::rename(&temp, file)
    };
    let done = write();
    if done.is_err() {
        let _ = fs::remove_file(&temp);
    }
    done
}

fn is_our_skill(text: &str) -> bool {
    text.starts_with("---\nname: nana-studio\n")
}

/// Version 2 lists servers under `mcp.servers` and still reads the version 1 form, straight under `mcp`. Version 1 only
/// knows its own, so that is what goes in unless the file already uses the new one.
fn opencode_path(text: &str) -> std::result::Result<&'static [&'static str], String> {
    const NEW: &[&str] = &["mcp", "servers"];
    Ok(if edit::json_has_path(text, NEW)? { NEW } else { &["mcp"] })
}

fn remove_opencode(text: &str) -> std::result::Result<Option<String>, String> {
    let once = edit::json_remove(text, &["mcp", "servers"])?;
    let twice = edit::json_remove(once.as_deref().unwrap_or(text), &["mcp"])?;
    Ok(twice.or(once))
}

fn cannot_edit(a: &Agent, file: &Path, why: &str) -> EngineError {
    fail("config_unreadable", format!("Nana Studio did not change {}'s settings, because {why}. The file is {}. Fix it, then try again.", a.name, file.display()))
}

fn cannot_save(e: std::io::Error) -> EngineError {
    fail("cannot_save", format!("Nana Studio could not save a file it needs ({}).", e.kind()))
}

/// `None` when there is no such file.
fn read(file: &Path) -> Result<Option<String>> {
    match fs::read_to_string(file) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(fail("config_unreadable", format!("Nana Studio could not read {} ({}). Nothing was changed.", file.display(), e.kind()))),
    }
}

/// Backups hold whatever secrets the settings do, so only the newest one stays.
fn remove_backups(parent: &Path, name: &str, keep: Option<&Path>) {
    let start = format!("{name}.nana-backup-");
    for path in fs::read_dir(parent).into_iter().flatten().flatten().map(|e| e.path()) {
        let ours = path.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_prefix(&start)).is_some_and(|stamp| stamp.chars().all(|c| c.is_ascii_digit() || c == '-'));
        if ours && Some(path.as_path()) != keep {
            let _ = fs::remove_file(path);
        }
    }
}

/// Saves a backup, then swaps the new file in with one rename. Refuses when the file changed after it was read.
fn write(file: &Path, old: Option<&str>, new: &str) -> Result<()> {
    if old == Some(new) {
        return Ok(());
    }
    refuse_read_only(file)?;
    let parent = file.parent().expect("a file in a folder");
    let swap = || -> std::io::Result<bool> {
        fs::create_dir_all(parent)?;
        let name = file.file_name().expect("a file with a name").to_string_lossy();
        let backup = old.is_some().then(|| parent.join(format!("{name}.nana-backup-{}", chrono::Local::now().format("%Y%m%d-%H%M%S%3f"))));
        if let Some(backup) = &backup {
            // Takes the file's mode along.
            fs::copy(file, backup)?;
        }
        let temp = parent.join(format!(".{name}.nana-{}", uuid::Uuid::new_v4().simple()));
        let put = || -> std::io::Result<bool> {
            use std::os::unix::fs::OpenOptionsExt;
            let mut f = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&temp)?;
            f.write_all(new.as_bytes())?;
            f.sync_all()?;
            if old.is_some() {
                fs::set_permissions(&temp, fs::metadata(file)?.permissions())?;
            }
            // The agent may be running and saving its own settings.
            let now = match fs::read_to_string(file) {
                Ok(t) => Some(t),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => return Err(e),
            };
            if now.as_deref() != old {
                return Ok(false);
            }
            fs::rename(&temp, file)?;
            Ok(true)
        };
        let done = put();
        if matches!(done, Ok(true)) {
            remove_backups(parent, &name, backup.as_deref());
        } else {
            let _ = fs::remove_file(&temp);
            // Nothing changed, so there is nothing to go back to.
            backup.map(fs::remove_file);
        }
        done
    };
    match swap() {
        Ok(true) => Ok(()),
        Ok(false) => Err(fail("config_changed", format!("{} changed at the same moment, so nothing was written. Try again.", file.display()))),
        Err(e) => Err(fail("cannot_save", format!("Nana Studio could not change {} ({}).", file.display(), e.kind()))),
    }
}

/// A ZIP with one file, stored as it is. Claude Desktop takes skills only this way.
fn zip_one(name: &str, data: &[u8]) -> Vec<u8> {
    let crc = !data.iter().fold(!0u32, |crc, b| (0..8).fold(crc ^ u32::from(*b), |c, _| if c & 1 == 1 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 }));
    let (len, name_len) = (data.len() as u32, name.len() as u16);
    // Version, flags, method, time, date (1 January 1980), then the sizes. The same in both headers.
    let mut common = Vec::new();
    for v in [20u16, 0x0800, 0, 0, 0x21] {
        common.extend(v.to_le_bytes());
    }
    for v in [crc, len, len] {
        common.extend(v.to_le_bytes());
    }
    common.extend(name_len.to_le_bytes());
    common.extend([0, 0]);

    let mut zip = b"PK\x03\x04".to_vec();
    zip.extend(&common);
    zip.extend(name.as_bytes());
    zip.extend(data);
    let start = zip.len() as u32;
    zip.extend(b"PK\x01\x02\x14\x03");
    zip.extend(&common);
    zip.extend([0; 6]);
    zip.extend((0o100_644u32 << 16).to_le_bytes());
    zip.extend([0; 4]);
    zip.extend(name.as_bytes());
    let size = zip.len() as u32 - start;
    zip.extend(b"PK\x05\x06\0\0\0\0\x01\0\x01\0");
    zip.extend(size.to_le_bytes());
    zip.extend(start.to_le_bytes());
    zip.extend([0, 0]);
    zip
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    struct Mac {
        _dir: tempfile::TempDir,
        place: Place,
    }

    fn mac() -> Mac {
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        let place = Place { home: root.join("home"), data_dir: root.join("data"), exe: "/Applications/Nana Studio.app/Contents/MacOS/nanobanana-studio".into(), apps: vec![root.join("apps")], must_be_installed: false };
        fs::create_dir_all(&place.home).unwrap();
        Mac { _dir: dir, place }
    }

    impl Mac {
        fn put(&self, file: &str, text: &str) -> PathBuf {
            let p = self.place.home.join(file);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, text).unwrap();
            p
        }
        fn get(&self, file: &str) -> String {
            fs::read_to_string(self.place.home.join(file)).unwrap()
        }
        fn backups(&self, file: &str) -> Vec<PathBuf> {
            let p = self.place.home.join(file);
            let start = format!("{}.nana-backup-", p.file_name().unwrap().to_string_lossy());
            let all = fs::read_dir(p.parent().unwrap()).unwrap().map(|e| e.unwrap().path());
            all.filter(|p| p.file_name().unwrap().to_string_lossy().starts_with(&start)).collect()
        }
    }

    fn with_files() -> impl Iterator<Item = &'static Agent> {
        ALL.iter().filter(|a| !matches!(a.config, Config::ByHand))
    }

    /// What each agent's file looks like for someone who already uses it.
    fn sample(a: &Agent) -> &'static str {
        match a.config {
            Config::Codex { .. } => "# my settings\nmodel = \"gpt\"\n\n[mcp_servers.other]\ncommand = \"o\" # keep\n",
            Config::OpenCode { .. } => "{\n  // mine\n  \"theme\": \"x\",\n  \"mcp\": {\n    \"other\": { \"type\": \"local\", \"command\": [\"o\"] },\n  },\n}\n",
            _ => "{\n  \"theme\": \"x\",\n  \"mcpServers\": {\n    \"other\": { \"command\": \"o\" }\n  }\n}\n",
        }
    }

    #[test]
    fn every_agent_connects_and_disconnects_without_touching_the_rest_of_its_file() {
        for a in with_files() {
            let m = mac();
            let file = m.place.config_file(a).unwrap();
            let rel = file.strip_prefix(&m.place.home).unwrap().to_str().unwrap().to_string();
            m.put(&rel, sample(a));
            fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
            assert!(m.place.installed(a) || a.id == "claude_desktop", "{}", a.id);
            assert!(!m.place.connected(a));

            let preview = m.place.preview(a).unwrap();
            assert_eq!(m.get(&rel), sample(a), "a preview changes nothing");
            assert_eq!(preview.path, file.display().to_string());
            assert!(store::token(&m.place.data_dir, a.id).is_none());

            m.place.connect(a).unwrap();
            let new = m.get(&rel);
            assert!(m.place.connected(a));
            assert!(new.contains(&preview.change), "{}: the preview is not what was written\n{}\n---\n{new}", a.id, preview.change);
            let without = new.replacen(&preview.change, "", 1);
            for line in sample(a).lines().filter(|l| l.len() > 5) {
                assert!(without.contains(line), "{}: lost {line}", a.id);
            }
            assert!(new.contains(a.id) && new.contains("Nana Studio.app/Contents/MacOS/nanobanana-studio"));
            let token = store::token(&m.place.data_dir, a.id).unwrap();
            assert!(!new.contains(&token), "the token stays out of the agent's file");
            assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o640);
            assert_eq!(m.backups(&rel).len(), 1);
            assert_eq!(fs::read_to_string(&m.backups(&rel)[0]).unwrap(), sample(a));
            assert_eq!(fs::metadata(&m.backups(&rel)[0]).unwrap().permissions().mode() & 0o777, 0o640);

            // Connecting again changes nothing.
            m.place.connect(a).unwrap();
            assert_eq!((m.get(&rel), m.backups(&rel).len()), (new, 1));
            let new_text = m.get(&rel);
            assert_eq!(store::token(&m.place.data_dir, a.id).unwrap(), token);

            m.place.disconnect(a).unwrap();
            assert_eq!(m.get(&rel).trim_end(), sample(a).trim_end(), "{}", a.id);
            assert!(!m.place.connected(a) && store::token(&m.place.data_dir, a.id).is_none());
            assert_eq!(m.backups(&rel).len(), 1, "only the newest backup stays");
            assert_eq!(fs::read_to_string(&m.backups(&rel)[0]).unwrap(), new_text);
            m.place.disconnect(a).unwrap();
        }
    }

    #[test]
    fn a_missing_file_is_made_and_nothing_else() {
        for a in with_files() {
            let m = mac();
            let preview = m.place.preview(a).unwrap();
            assert_eq!(fs::read_dir(&m.place.home).unwrap().count(), 0, "a preview makes nothing");
            m.place.connect(a).unwrap();
            let file = m.place.config_file(a).unwrap();
            let text = fs::read_to_string(&file).unwrap();
            assert!(text.contains(&preview.change), "{}\n{text}\n---\n{}", a.id, preview.change);
            assert!(m.place.connected(a));
            m.place.disconnect(a).unwrap();
        }
    }

    #[test]
    fn each_agent_gets_the_form_it_reads() {
        let m = mac();
        for a in with_files() {
            m.place.connect(a).unwrap();
        }
        let exe = m.place.exe.to_str().unwrap();
        let json = |f: &str| serde_json::from_str::<serde_json::Value>(&m.get(f)).unwrap();
        let args = |id: &str| serde_json::json!(["mcp", "--agent", id]);
        for (file, id, kind) in [
            (".claude.json", "claude_code", Some("stdio")),
            ("Library/Application Support/Claude/claude_desktop_config.json", "claude_desktop", None),
            (".gemini/config/mcp_config.json", "antigravity", None),
            (".gemini/settings.json", "gemini_cli", None),
            (".cursor/mcp.json", "cursor", Some("stdio")),
            (".copilot/mcp-config.json", "vs_code", Some("stdio")),
            (".config/devin/mcp_config.json", "devin", None),
        ] {
            let e = &json(file)["mcpServers"]["nanastudio"];
            assert_eq!((e["command"].as_str(), &e["args"], e["type"].as_str()), (Some(exe), &args(id), kind), "{id}");
        }
        assert_eq!(json(".copilot/mcp-config.json")["mcpServers"]["nanastudio"]["tools"], serde_json::json!(["*"]));
        let o = &json(".config/opencode/opencode.json")["mcp"]["nanastudio"];
        assert_eq!((o["type"].as_str(), &o["command"], &o["enabled"]), (Some("local"), &serde_json::json!([exe, "mcp", "--agent", "opencode"]), &serde_json::json!(true)));
        let c: toml_edit::DocumentMut = m.get(".codex/config.toml").parse().unwrap();
        assert_eq!(c["mcp_servers"]["nanastudio"]["command"].as_str(), Some(exe));
        for dir in [".claude/skills", ".agents/skills", ".gemini/config/skills"] {
            assert_eq!(m.get(&format!("{dir}/nana-studio/SKILL.md")), SKILL);
        }
    }

    #[test]
    fn opencode_two_keeps_its_own_form() {
        let m = mac();
        let old = "{\n  \"mcp\": {\n    \"servers\": {\n      \"o\": { \"type\": \"local\", \"command\": [\"o\"] },\n    },\n  }, // two\n}\n";
        m.put(".config/opencode/opencode.jsonc", old);
        let a = find("opencode").unwrap();
        m.place.connect(a).unwrap();
        let new = m.get(".config/opencode/opencode.jsonc");
        assert!(!m.place.home.join(".config/opencode/opencode.json").exists());
        assert!(!new.contains("enabled") && new.contains("\n      \"nanastudio\""), "{new}");
        m.place.disconnect(a).unwrap();
        assert_eq!(m.get(".config/opencode/opencode.jsonc"), old);
    }

    #[test]
    fn a_file_with_a_mistake_is_left_alone() {
        for a in with_files() {
            let m = mac();
            let rel = m.place.config_file(a).unwrap().strip_prefix(&m.place.home).unwrap().to_str().unwrap().to_string();
            m.put(&rel, "{ \"key\": \"sk-secret\", oops");
            for e in [m.place.preview(a).unwrap_err(), m.place.connect(a).unwrap_err(), m.place.disconnect(a).unwrap_err()] {
                assert!(e.message.contains("did not change") && !e.message.contains("sk-secret"), "{}", e.message);
            }
            assert_eq!(m.get(&rel), "{ \"key\": \"sk-secret\", oops");
            assert!(m.backups(&rel).is_empty() && store::token(&m.place.data_dir, a.id).is_none());
        }
    }

    #[test]
    fn a_linked_settings_file_stays_a_link() {
        let m = mac();
        let real = m.put("dotfiles/claude.json", "{}");
        std::os::unix::fs::symlink(&real, m.place.home.join(".claude.json")).unwrap();
        m.place.connect(find("claude_code").unwrap()).unwrap();
        assert!(fs::symlink_metadata(m.place.home.join(".claude.json")).unwrap().is_symlink());
        assert!(fs::read_to_string(real).unwrap().contains(SERVER_NAME));
    }

    #[test]
    fn a_link_that_leads_nowhere_is_refused_and_stays() {
        let m = mac();
        let nowhere = m.place.home.join("dotfiles/gone");
        let codex = find("codex").unwrap();
        // The file itself, and the folder it is in.
        for (id, link) in [("claude_code", ".claude.json"), ("codex", ".codex")] {
            let (a, link) = (find(id).unwrap(), m.place.home.join(link));
            std::os::unix::fs::symlink(&nowhere, &link).unwrap();
            for e in [m.place.preview(a).unwrap_err(), m.place.connect(a).unwrap_err(), m.place.disconnect(a).unwrap_err()] {
                assert!(e.code == "broken_link" && e.message.contains("is a link that cannot be followed"), "{}", e.message);
            }
            assert_eq!(fs::read_link(&link).unwrap(), nowhere);
        }
        // A link to itself.
        let round = m.place.home.join(".codex");
        fs::remove_file(&round).unwrap();
        std::os::unix::fs::symlink(&round, &round).unwrap();
        assert_eq!(m.place.connect(codex).unwrap_err().code, "broken_link");
        assert!(!nowhere.exists() && !m.place.home.join(".claude").exists() && store::token(&m.place.data_dir, "codex").is_none());
    }

    fn mode(path: &Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    /// Everything in the home folder, by name and content.
    fn all_files(dir: &Path) -> Vec<(PathBuf, String)> {
        let mut all = Vec::new();
        for path in fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
            if path.is_dir() {
                all.push((path.clone(), String::new()));
                all.extend(all_files(&path));
            } else {
                all.push((path.clone(), fs::read_to_string(&path).unwrap()));
            }
        }
        all.sort();
        all
    }

    #[test]
    fn a_read_only_settings_file_is_refused_and_nothing_changes() {
        for a in with_files() {
            let m = mac();
            let rel = m.place.config_file(a).unwrap().strip_prefix(&m.place.home).unwrap().to_str().unwrap().to_string();
            let file = m.put(&rel, sample(a));
            mode(&file, 0o444);
            let before = all_files(&m.place.home);
            for e in [m.place.preview(a).unwrap_err(), m.place.connect(a).unwrap_err()] {
                assert!(e.code == "read_only" && e.message.contains("is read-only"), "{}: {}", a.id, e.message);
            }
            assert_eq!(all_files(&m.place.home), before, "{}", a.id);
            assert!(store::token(&m.place.data_dir, a.id).is_none());
            // Our entry stays in a file that was closed after connecting.
            mode(&file, 0o644);
            m.place.connect(a).unwrap();
            mode(&file, 0o444);
            let with_us = m.get(&rel);
            assert_eq!(m.place.disconnect(a).unwrap_err().code, "read_only");
            assert_eq!(m.get(&rel), with_us);
        }
    }

    #[test]
    fn a_settings_folder_that_cannot_be_written_leaves_no_skill() {
        let codex = find("codex").unwrap();
        let m = mac();
        let folder = m.put(".codex/config.toml", "model = \"x\"\n").parent().unwrap().to_path_buf();
        let before = all_files(&m.place.home);
        mode(&folder, 0o555);
        let e = m.place.connect(codex).unwrap_err();
        mode(&folder, 0o755);
        assert_eq!(e.code, "cannot_save");
        assert_eq!(all_files(&m.place.home), before, "no skill, no empty folders");
        assert!(store::token(&m.place.data_dir, "codex").is_none());

        // A guide that was there before stays as it was.
        let old = format!("{SKILL}\nAn older line.\n");
        m.put(".agents/skills/nana-studio/SKILL.md", &old);
        store::save_last_skill(&m.place.data_dir, ".agents/skills", &old).unwrap();
        let before = all_files(&m.place.home);
        mode(&folder, 0o555);
        m.place.connect(codex).unwrap_err();
        mode(&folder, 0o755);
        assert_eq!(all_files(&m.place.home), before);
        assert_eq!(store::last_skill(&m.place.data_dir, ".agents/skills").unwrap(), old);
    }

    #[test]
    fn a_guide_cut_short_by_a_crash_is_repaired() {
        let codex = find("codex").unwrap();
        for (left, noted) in [("", None), ("---\nna", None), (&SKILL[..200], None), (&SKILL[..200], Some("an older guide"))] {
            let m = mac();
            m.put(".agents/skills/nana-studio/SKILL.md", left);
            if let Some(noted) = noted {
                store::save_last_skill(&m.place.data_dir, ".agents/skills", noted).unwrap();
            }
            m.place.connect(codex).unwrap();
            assert_eq!(m.get(".agents/skills/nana-studio/SKILL.md"), SKILL, "{left}");
            // The same when the app starts.
            m.put(".agents/skills/nana-studio/SKILL.md", "");
            m.place.refresh_skills();
            assert_eq!(m.get(".agents/skills/nana-studio/SKILL.md"), SKILL);
            // A copy the person made shorter is theirs.
            m.put(".agents/skills/nana-studio/SKILL.md", &SKILL[..200]);
            m.place.connect(codex).unwrap();
            assert_eq!(m.get(".agents/skills/nana-studio/SKILL.md"), &SKILL[..200]);
        }
    }

    /// Whoever has the old copy open keeps reading the whole old copy, so nobody can see half of the new one.
    #[test]
    fn a_new_guide_is_swapped_in_whole() {
        use std::os::unix::fs::MetadataExt;
        let m = mac();
        let codex = find("codex").unwrap();
        m.place.connect(codex).unwrap();
        let file = m.place.home.join(".agents/skills/nana-studio/SKILL.md");
        let first = fs::metadata(&file).unwrap().ino();
        let old = format!("{SKILL}\nAn older line.\n");
        fs::write(&file, &old).unwrap();
        store::save_last_skill(&m.place.data_dir, ".agents/skills", &old).unwrap();
        m.place.refresh_skills();
        assert_eq!(m.get(".agents/skills/nana-studio/SKILL.md"), SKILL);
        assert_ne!(fs::metadata(&file).unwrap().ino(), first);
        assert_eq!(fs::read_dir(file.parent().unwrap()).unwrap().count(), 1, "nothing is left beside it");
    }

    #[test]
    fn a_file_that_changes_meanwhile_is_not_overwritten() {
        let m = mac();
        let f = m.put("x.json", "newer");
        assert_eq!(write(&f, Some("older"), "ours").unwrap_err().code, "config_changed");
        assert_eq!(m.get("x.json"), "newer");
        assert!(m.backups("x.json").is_empty());
    }

    #[test]
    fn the_shared_skill_stays_until_the_last_agent_leaves() {
        let m = mac();
        let (codex, cursor) = (find("codex").unwrap(), find("cursor").unwrap());
        m.place.connect(codex).unwrap();
        m.place.connect(cursor).unwrap();
        let skill = m.place.home.join(".agents/skills/nana-studio/SKILL.md");
        m.place.disconnect(codex).unwrap();
        assert!(skill.exists());
        m.place.disconnect(cursor).unwrap();
        assert!(!skill.parent().unwrap().exists() && m.place.home.join(".agents/skills").exists());
    }

    #[test]
    fn a_skill_that_is_not_ours_is_not_replaced() {
        let m = mac();
        m.put(".agents/skills/nana-studio/SKILL.md", "my own");
        assert_eq!(m.place.connect(find("codex").unwrap()).unwrap_err().code, "skill_taken");
        assert_eq!(m.get(".agents/skills/nana-studio/SKILL.md"), "my own");
        assert!(!m.place.home.join(".codex").exists() && store::token(&m.place.data_dir, "codex").is_none());
    }

    #[test]
    fn another_agent_sees_an_address_a_token_and_a_command() {
        let m = mac();
        let a = find("other").unwrap();
        store::save_port(&m.place.data_dir, 5123).unwrap();
        let p = m.place.preview(a).unwrap();
        assert!(p.path.is_empty() && p.change.contains("http://127.0.0.1:5123/mcp") && p.change.contains("nanobanana-studio\" mcp --agent other"));
        assert!(!m.place.connected(a), "not before Connect");
        m.place.connect(a).unwrap();
        assert!(p.change.contains(&store::token(&m.place.data_dir, "other").unwrap()));
        m.place.disconnect(a).unwrap();
        assert!(!m.place.connected(a));
        assert!(!p.change.contains(&store::offer_token(&m.place.data_dir, "other").unwrap()), "a new token after disconnecting");
    }

    #[test]
    fn an_app_that_is_about_to_move_is_not_written_down() {
        for exe in ["/Volumes/Nana Studio/Nana Studio.app/x", "/private/var/folders/a/T/AppTranslocation/B/d/Nana Studio.app/x"] {
            let mut m = mac();
            m.place.exe = exe.into();
            assert_eq!(m.place.connect(find("codex").unwrap()).unwrap_err().code, "app_not_in_applications");
        }
    }

    #[test]
    fn a_released_app_connects_only_from_an_applications_folder() {
        let mut m = mac();
        m.place.must_be_installed = true;
        let codex = find("codex").unwrap();
        for exe in ["/Users/me/Downloads/Nana Studio.app/x", "/Applications Old/Nana Studio.app/x"] {
            m.place.exe = exe.into();
            let e = m.place.connect(codex).unwrap_err();
            assert!(e.code == "app_not_in_applications" && e.message.contains("Applications folder"));
            assert_eq!(m.place.preview(codex).unwrap_err().code, "app_not_in_applications");
        }
        assert!(!m.place.home.join(".codex").exists());
        m.place.exe = m.place.apps[0].join("Nana Studio.app/x");
        m.place.connect(codex).unwrap();
        let real = Place::real(&m.place.data_dir).unwrap();
        assert_eq!(real.apps[0], Path::new("/Applications"));
        assert!(real.apps[1].ends_with("Applications") && real.apps.len() == 2);
    }

    #[test]
    fn after_the_app_moves_each_agent_has_to_be_connected_again() {
        for a in with_files() {
            let mut m = mac();
            m.place.connect(a).unwrap();
            assert!(m.place.connected(a));
            m.place.exe = "/Users/me/Applications/Nana \"2\" Studio.app/x".into();
            assert!(!m.place.connected(a), "{}", a.id);
            m.place.connect(a).unwrap();
            assert!(m.place.connected(a), "{}", a.id);
        }
    }

    #[test]
    fn a_new_version_updates_only_guides_we_wrote_for_connected_agents() {
        let old = format!("{SKILL}\nAn older line.\n");
        let m = mac();
        for id in ["claude_code", "codex"] {
            m.place.connect(find(id).unwrap()).unwrap();
        }
        // As the version before this one left them.
        for dir in [".claude/skills", ".agents/skills"] {
            m.put(&format!("{dir}/nana-studio/SKILL.md"), &old);
            store::save_last_skill(&m.place.data_dir, dir, &old).unwrap();
        }
        let edited = format!("{old}My own line.\n");
        m.put(".agents/skills/nana-studio/SKILL.md", &edited);
        m.place.refresh_skills();
        assert_eq!(m.get(".claude/skills/nana-studio/SKILL.md"), SKILL);
        assert_eq!(m.get(".agents/skills/nana-studio/SKILL.md"), edited, "the person's edit stays");
        assert!(!m.place.home.join(".gemini").exists(), "nobody else gets one");

        // The edit also survives connecting again and disconnecting.
        m.place.connect(find("cursor").unwrap()).unwrap();
        for id in ["cursor", "codex"] {
            m.place.disconnect(find(id).unwrap()).unwrap();
        }
        assert_eq!(m.get(".agents/skills/nana-studio/SKILL.md"), edited);

        // A copy the person deleted does not come back, and a disconnected agent is not touched.
        fs::remove_file(m.place.home.join(".claude/skills/nana-studio/SKILL.md")).unwrap();
        m.place.refresh_skills();
        assert!(!m.place.home.join(".claude/skills/nana-studio/SKILL.md").exists());
    }

    #[test]
    fn the_zip_opens() {
        let m = mac();
        m.place.connect(find("claude_desktop").unwrap()).unwrap();
        let out = std::process::Command::new("/usr/bin/unzip").arg("-p").arg(m.place.zip()).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(String::from_utf8(out.stdout).unwrap(), SKILL);
    }

    #[test]
    fn words_for_people_stay_plain() {
        let m = mac();
        for a in ALL {
            let p = m.place.preview(a).unwrap();
            assert!(!p.note.contains(['\u{2013}', '\u{2014}', '!']), "{}", p.note);
        }
    }
}
