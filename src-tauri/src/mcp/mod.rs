//! The agent side of Nana Studio: a local MCP server, the connector agents start, and the setup that connects them.
//!
//! For lib.rs and commands.rs (all plain functions, safe to call from any thread, none need a Tokio runtime):
//!
//! - `mcp::start(engine, data_dir) -> ServerHandle` while `settings.agents_enabled` is true. Keep the handle; drop it or
//!   call `.stop()` when agents are turned off. It never panics: `handle.error` says why if it could not listen.
//!   It answers on a socket in `<data_dir>/agents`, so call it only after `Engine::open`, which locks the data folder.
//! - `mcp::refresh_skills(&data_dir)` once at launch, after `Engine::open`, whether or not agents are on.
//! - `mcp::connections(&engine, &data_dir) -> Vec<AgentConnection>` fills `Snapshot.agents`.
//! - Tauri commands `connect_preview(id)`, `connect_agent(id)`, `disconnect_agent(id)` pass straight through to the
//!   functions of the same name.
//!
//! main.rs handles `nanobanana-studio mcp --agent <id>` with `mcp::connector::run` before Tauri starts, so lib.rs needs
//! `pub mod mcp;`.

pub mod agents;
mod config_edit;
pub mod connector;
mod protocol;
mod server;
mod store;
mod tools;
mod words;

pub use agents::{connect_agent, connect_preview, connections, disconnect_agent, refresh_skills, ConnectPreview};
pub use server::{start, ServerHandle};

/// The name agents see the server under. Letters only: Gemini CLI splits tool names at the first underscore.
pub const SERVER_NAME: &str = "nanastudio";
pub const SKILL: &str = include_str!("../../../skill/SKILL.md");
