//! The one shape shared by the engine, the screens and the agent tools.
//! `src/lib/types/engine.ts` mirrors this file. Change both together.
use serde::{Deserialize, Serialize};

/// Who asked for something. Nano Banana always makes the picture; an agent only asks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Actor {
    You,
    Agent { id: String, name: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum When {
    Now,
    Batch,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImageOptions {
    pub model: String,
    /// "1K" | "2K" | "4K"
    pub size: String,
    /// "16:9" | "1:1" | "4:5" | "9:16" and the others in `ModelInfo.shapes`
    pub shape: String,
    pub when: When,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Step {
    WritePrompts { instructions: String, per_idea: u8 },
    Generate { guardrails: Vec<String>, options: ImageOptions, references: Vec<String> },
    Approve { person_only: bool },
    Upscale { size: String, when: When },
    Export { folder: Option<String>, name_pattern: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Workflow {
    pub id: String,
    pub name: String,
    pub description: String,
    pub steps: Vec<Step>,
    pub built_in: bool,
    pub made_by: Actor,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    /// Shown on the board.
    Board,
    /// One picture worked on in Create. Its card's versions are the tries.
    Create,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Column {
    Todo,
    Making,
    NeedsYou,
    Enlarging,
    Done,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    pub name: String,
    pub kind: JobKind,
    pub workflow_id: Option<String>,
    pub workflow_name: String,
    pub steps: Vec<Step>,
    pub started_by: Actor,
    pub column: Column,
    /// One plain line: "Making Zebra Midge", "Batch sent 9:31. Next check 10:01."
    pub say: String,
    pub total: u32,
    pub made: u32,
    pub cost_so_far: f64,
    pub cost_max: f64,
    pub created_at: String,
    pub finished_at: Option<String>,
    pub cards: Vec<Card>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CardState {
    Waiting,
    Working,
    NeedsYou,
    NeedsAgent,
    Failed,
    /// The connection dropped before Google answered. It may have been charged.
    Unclear,
    Rejected,
    Cancelled,
    Done,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Card {
    pub id: String,
    pub job_id: String,
    pub name: String,
    pub idea: String,
    pub prompt: String,
    pub guardrails: Vec<String>,
    pub options: ImageOptions,
    pub references: Vec<Reference>,
    pub state: CardState,
    /// The kind of the step it is on: "write_prompts", "generate", "approve", "upscale", "export".
    pub step: String,
    pub say: String,
    pub error: Option<String>,
    /// The version everything acts on. Set even while a newer one is being made.
    pub current: Option<String>,
    pub versions: Vec<Version>,
    pub notes: Vec<Note>,
    pub with_agent: Option<WithAgent>,
    /// What approving will cost, when the state is needs_you. For a card held at a limit, the price of the step it is
    /// held at. For a failed or unclear one, what trying again costs.
    /// None on a failed card means Google blocked it, and the same prompt will not be tried again as it is.
    pub next_cost: Option<f64>,
    /// What follows a new picture by itself, without anyone being asked again: enlarging, in a workflow with no approval.
    pub follow_cost: f64,
    /// Filled by get_card only. Empty in the snapshot.
    pub history: Vec<Event>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VersionState {
    Making,
    Ready,
    Failed,
    Unclear,
}

/// One paid request for a picture, and the picture it returned.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Version {
    pub id: String,
    pub number: u32,
    /// "image" or "upscale"
    pub kind: String,
    /// What was asked for this version: the prompt, or the change.
    pub ask: String,
    pub state: VersionState,
    pub error: Option<String>,
    pub path: Option<String>,
    /// JPEG, longest side 720.
    pub thumb: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub options: ImageOptions,
    pub cost: f64,
    pub batch_id: Option<String>,
    pub asked_by: Actor,
    /// The version a change was made from. None for a new prompt.
    pub base: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Reference {
    pub id: String,
    pub name: String,
    pub path: String,
    pub thumb: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Note {
    pub id: String,
    pub by: Actor,
    pub text: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WithAgent {
    pub name: String,
    pub since: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    pub at: String,
    pub by: Actor,
    pub text: String,
    pub cost: Option<f64>,
}

/// An agent wants to do something that needs a person's yes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Request {
    pub id: String,
    pub agent: String,
    /// "make_picture" | "start_job" | "decide" | "save_workflow" | "cancel_job" ...
    pub action: String,
    /// Title for the card: the job or picture name.
    pub title: String,
    /// "Codex wants to start this: 24 pictures, up to $1.78. That is over the $1 it can spend without asking."
    pub text: String,
    pub max_cost: f64,
    /// The pictures it is about.
    pub card_ids: Vec<String>,
    pub created_at: String,
    pub expires_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Batch {
    pub id: String,
    /// "image" or "upscale"
    pub kind: String,
    /// "sending" | "at_google" | "saving" | "done" | "failed" | "cancelled" | "unclear"
    pub state: String,
    /// Google was asked to stop it and has not answered yet.
    pub stopping: bool,
    /// Google's own word for its state, for display.
    pub google_state: Option<String>,
    pub count: u32,
    pub saved: u32,
    pub names: Vec<String>,
    pub job_ids: Vec<String>,
    pub sent_at: Option<String>,
    pub last_checked: Option<String>,
    pub next_check: Option<String>,
    pub cost: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    Allow,
    Ask,
    Never,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Permissions {
    pub look: Permission,
    pub make: Permission,
    pub start: Permission,
    pub approve: Permission,
    pub edit_workflow: Permission,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Limits {
    pub agent_start: f64,
    pub agents_day: f64,
    pub everyone_day: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Notify {
    pub needs_you: bool,
    pub agent_asks: bool,
    pub finished: bool,
    pub limit: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    /// "auto" | "light" | "dark"
    pub appearance: String,
    pub image_folder: String,
    pub shortcuts: bool,
    pub defaults: ImageOptions,
    pub default_guardrails: Vec<String>,
    pub agents_enabled: bool,
    pub permissions: Permissions,
    pub limits: Limits,
    pub notify: Notify,
    pub paused: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentConnection {
    /// "claude_code", "codex", ... one row per supported agent, connected or not.
    pub id: String,
    pub name: String,
    pub connected: bool,
    pub installed: bool,
    pub last_active: Option<String>,
    pub running: u32,
    pub waiting: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SizePrice {
    pub size: String,
    pub now: f64,
    pub batch: f64,
}

/// What each picture sent along costs: a reference, or the one being changed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReferencePrice {
    pub now: f64,
    pub batch: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
    pub can_upscale: bool,
    pub shapes: Vec<String>,
    pub prices: Vec<SizePrice>,
    pub reference: ReferencePrice,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Spend {
    pub today: f64,
    pub agents_today: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeyStatus {
    pub has_key: bool,
    pub last_worked: Option<String>,
}

/// Everything the screens need. Reloaded when the "changed" event arrives.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    /// Board jobs: all unfinished, plus the latest 50 finished. Create jobs: the latest 40.
    pub jobs: Vec<Job>,
    pub workflows: Vec<Workflow>,
    pub requests: Vec<Request>,
    pub batches: Vec<Batch>,
    pub agents: Vec<AgentConnection>,
    pub settings: Settings,
    pub spend: Spend,
    pub key: KeyStatus,
    pub models: Vec<ModelInfo>,
    pub offline: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MakeMode {
    /// `text` is a whole prompt.
    New,
    /// `text` is a change to `base_version`, which is sent as a reference.
    Change,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MakeRequest {
    /// None starts a new Create picture. Some adds a version to that card (Create or board).
    pub card_id: Option<String>,
    pub mode: MakeMode,
    pub base_version: Option<String>,
    pub text: String,
    pub guardrails: Vec<String>,
    /// Reference ids, at most 14.
    pub references: Vec<String>,
    pub options: ImageOptions,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StartRequest {
    pub name: Option<String>,
    pub workflow_id: String,
    pub ideas: Vec<String>,
    /// Both override the workflow's image steps for this job only.
    pub when: Option<When>,
    pub model: Option<String>,
    /// false leaves it in To do.
    pub start: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Estimate {
    pub pictures: u32,
    pub until_approval: f64,
    pub if_all_approved: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Approve,
    Reject,
    Restore,
}

/// What an engine call that may need a person's yes returns.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Outcome<T> {
    Done { value: T },
    WaitingForPerson { request: Request },
}
