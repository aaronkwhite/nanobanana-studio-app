//! What an agent can ask for. Every rule about money and permission is the engine's; this only reads the request,
//! passes it on, and writes the answer in plain words.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use base64::Engine as _;
use serde_json::{json, Map, Value};

use super::agents::Agent;
use super::protocol::ToolReply;
use super::words::{self, about, DATA};
use super::SKILL;
use crate::engine::{
    Actor, Card, CardState, Decision, Engine, EngineError, ImageOptions, Job, MakeMode, MakeRequest, Outcome, Permission, Snapshot, StartRequest, Step,
    When, Workflow,
};

/// Codex reads the first 512 characters on their own, so those say the most.
pub const INSTRUCTIONS: &str = "Nana Studio is a Mac app that makes pictures with Google's Nano Banana models. You ask, the app makes them, and a person watches and can say no. Start with get_status. Call get_guide once if you have no nana-studio skill. Pictures cost money: use estimate_job and tell the person the cost before anything large. Every tool that spends, decides or saves a workflow needs a call_id you make up; repeat the same one if you are unsure a call went through, so nothing is paid twice. \"Waiting for a person\" is a normal answer: do not send it again.\nNever ask for the Google key in chat. The person adds it in the app. Work returns an id at once; check on it with get_job, not more than once a minute, or every 15 minutes for a batch.";

const PER_PAGE: usize = 50;
const MOST_REFERENCES: usize = 14;
/// Of the preview's JPEG file.
const PREVIEW_BYTES: usize = 75_000;
const PREVIEW_SIDE: u32 = 768;

struct Tool {
    name: &'static str,
    title: &'static str,
    about: &'static str,
    kind: Kind,
    fields: &'static [Field],
}

/// What the hints say. They are honest, and nothing relies on them.
#[derive(PartialEq)]
enum Kind {
    Reads,
    Changes,
    /// Can replace or stop something.
    Destroys,
    /// Can send work to Google, which costs money.
    Spends,
}

struct Field {
    name: &'static str,
    shape: Shape,
    needed: bool,
    about: &'static str,
}

enum Shape {
    Text,
    Texts,
    Number(i64, i64),
    YesNo,
    OneOf(&'static [&'static str]),
}

const fn must(name: &'static str, shape: Shape, about: &'static str) -> Field {
    Field { name, shape, needed: true, about }
}
const fn may(name: &'static str, shape: Shape, about: &'static str) -> Field {
    Field { name, shape, needed: false, about }
}

const CALL_ID: Field = must("call_id", Shape::Text, "An id you make up for this one request, such as cats-1. Sending the same id again returns the first result and never pays twice. Use a new id for a new request.");
const WHEN: Shape = Shape::OneOf(&["now", "batch"]);
const SIZE: Shape = Shape::OneOf(&["1K", "2K", "4K"]);
const MODEL: Field = may("model", Shape::Text, "A model id from list_models. Leave out for the usual one.");
const SHAPE: Field = may("shape", Shape::Text, "The proportions, such as 16:9 or 1:1. See list_models.");
const REFERENCES: Field = may("references", Shape::Texts, "Ids of reference pictures a person added to the app, as shown by get_card and list_workflows. File paths are not accepted.");
const CARD_REFERENCES: Field = may("references", Shape::Texts, "Leave out to keep the card's own references. Give ids, as shown by get_card, to use those instead, or an empty list for none. File paths are not accepted.");
const REFERENCE_VERSIONS: Field = may("reference_versions", Shape::Texts, "Version ids of pictures already made in the app, to use as references. At most 14 references in all.");

const TOOLS: &[Tool] = &[
    Tool { name: "get_status", title: "Check Nana Studio", kind: Kind::Reads, fields: &[],
        about: "Shows whether the Google key is set, what is running, what you may do, and how much is left to spend today. Call this first." },
    Tool { name: "get_guide", title: "Read the guide", kind: Kind::Reads, fields: &[],
        about: "Returns the full guide to using Nana Studio. Read it once if you do not have the nana-studio skill." },
    Tool { name: "list_requests", title: "See what waits for a person", kind: Kind::Reads,
        fields: &[may("request_id", Shape::Text, "Show one request and what came of it.")],
        about: "Lists what you asked for that still waits for a person. With request_id it shows whether that request was allowed or declined, and the job or pictures it led to." },
    Tool { name: "list_models", title: "See models and prices", kind: Kind::Reads, fields: &[],
        about: "Lists the models with their sizes, shapes and the price of a picture, now and in a batch." },
    Tool { name: "generate_image", title: "Ask for one picture", kind: Kind::Spends,
        fields: &[
            CALL_ID,
            must("prompt", Shape::Text, "What the picture should show, in full."),
            may("guardrails", Shape::Texts, "Rules added to the prompt, such as no text. Leave out to use the person's usual ones."),
            REFERENCES, REFERENCE_VERSIONS, MODEL,
            may("size", SIZE, "1K is the cheapest."),
            SHAPE,
            may("when", WHEN, "now takes about a minute. batch costs half and can take up to 24 hours."),
        ],
        about: "Asks the app to make one picture. Costs money. Returns a card id at once; use get_card to see the picture. For many pictures use start_job." },
    Tool { name: "list_workflows", title: "See workflows", kind: Kind::Reads, fields: &[],
        about: "Lists the workflows with their steps. A workflow is the recipe a job follows." },
    Tool { name: "save_workflow", title: "Save a workflow", kind: Kind::Destroys,
        fields: &[
            CALL_ID,
            may("workflow_id", Shape::Text, "Change this workflow. Leave out to make a new one. Settings you leave out stay as they are. A built-in workflow cannot be changed, so save a new one instead."),
            may("name", Shape::Text, "Needed for a new workflow."),
            may("description", Shape::Text, "One line about what it is for."),
            may("write_prompts", Shape::YesNo, "Turn each idea into prompts first. Without it, each idea is used as the prompt."),
            may("prompt_instructions", Shape::Text, "How the prompts should be written: style, mood, what to include."),
            may("prompts_per_idea", Shape::Number(1, 8), "Pictures for each idea."),
            may("guardrails", Shape::Texts, "Rules added to every prompt."),
            REFERENCES, MODEL,
            may("size", SIZE, "Size of the first picture. 1K is the cheapest, and approved ones can be upscaled."),
            SHAPE,
            may("when", WHEN, "How pictures are made: now, or batch at half price."),
            may("approve", Shape::OneOf(&["yes", "person_only", "no"]), "Wait for a decision on each picture. person_only means no agent can decide."),
            may("upscale", Shape::OneOf(&["2K", "4K", "no"]), "Enlarge each picture that is approved."),
            may("upscale_when", WHEN, "How pictures are enlarged."),
            may("export", Shape::YesNo, "Copy finished pictures to the folder a person chose. You cannot choose the folder."),
            may("file_names", Shape::Text, "Pattern for the exported file names. {number}, {name}, {job} and {date} are filled in."),
        ],
        about: "Makes a new workflow, or changes one. The steps always run in this order: write prompts, generate, approve, upscale, export." },
    Tool { name: "estimate_job", title: "Price a job", kind: Kind::Reads,
        fields: &[
            must("workflow_id", Shape::Text, "From list_workflows."),
            must("ideas", Shape::Texts, "One idea for each item."),
            may("when", WHEN, "Price it as now or batch instead of the workflow's own choice."),
            MODEL,
        ],
        about: "Says how many pictures a job makes and what it costs, without starting it. Free. Tell the person the cost before you start anything large." },
    Tool { name: "start_job", title: "Start a job", kind: Kind::Spends,
        fields: &[
            CALL_ID,
            may("workflow_id", Shape::Text, "From list_workflows. Needed unless job_id is given."),
            may("ideas", Shape::Texts, "One idea for each item. Needed unless job_id is given."),
            may("name", Shape::Text, "A short name for the board."),
            may("when", WHEN, "now or batch, for this job only."),
            MODEL,
            may("job_id", Shape::Text, "Begin a job that is already in To do, instead of making a new one."),
        ],
        about: "Starts a job: a workflow applied to a list of ideas. Costs money, so use estimate_job first. Returns the job id at once." },
    Tool { name: "list_jobs", title: "See jobs", kind: Kind::Reads, fields: &[],
        about: "Lists the jobs on the board and the pictures made one at a time, newest first, with their progress and cost." },
    Tool { name: "get_job", title: "Follow a job", kind: Kind::Reads,
        fields: &[must("job_id", Shape::Text, "From start_job or list_jobs."), may("from", Shape::Number(1, 100_000), "Start the list of cards here when there are more than fit in one answer.")],
        about: "Shows a job's progress and its cards. A card is one picture on its way. Wait at least a minute between checks, or 15 minutes for a batch." },
    Tool { name: "get_card", title: "Look at a picture", kind: Kind::Reads,
        fields: &[must("card_id", Shape::Text, "From get_job, generate_image or list_feedback."), may("version_id", Shape::Text, "Show an earlier version instead of the current one."), may("preview", Shape::YesNo, "Set to false to leave the picture out.")],
        about: "Shows one card: its state, file path, prompt, versions, notes and history, with a small preview of the picture you can look at." },
    Tool { name: "decide_cards", title: "Approve or reject pictures", kind: Kind::Spends,
        fields: &[
            CALL_ID,
            must("card_ids", Shape::Texts, "The cards to decide on, all from the same job."),
            must("decision", Shape::OneOf(&["approve", "reject", "restore"]), "restore brings a rejected card back to its decision."),
            must("reason", Shape::Text, "One short sentence. The person sees it."),
        ],
        about: "Approves, rejects or restores pictures of one job. For cards from more than one job, make one call for each job. Look at each one with get_card first. Approving starts the next step, which can cost money." },
    Tool { name: "retry_cards", title: "Try pictures again", kind: Kind::Spends,
        fields: &[CALL_ID, must("card_ids", Shape::Texts, "The cards to try again, all from the same job."), may("prompt", Shape::Text, "A new prompt to use instead. Needed when Google blocked the picture, because the same prompt is refused. Otherwise leave it out to use the same one.")],
        about: "Tries failed cards again, or makes them again from a new prompt. For cards from more than one job, make one call for each job. If Google blocked a picture, give a changed prompt: the same one is refused. Costs money. Earlier pictures are kept. Cards that may have been charged can only be retried by a person." },
    Tool { name: "fix_card", title: "Change a picture", kind: Kind::Spends,
        fields: &[
            CALL_ID,
            must("card_id", Shape::Text, "The card to change."),
            must("change", Shape::Text, "Only what should be different, such as make the sky darker."),
            may("version_id", Shape::Text, "Start from this version. Leave out for the current one."),
            CARD_REFERENCES, REFERENCE_VERSIONS,
            may("size", SIZE, "Leave out to keep the size."),
            SHAPE,
            may("when", WHEN, "now unless you say batch."),
        ],
        about: "Makes a new version of a picture from an instruction, using the picture itself and the card's own references. Costs money. Earlier versions are kept." },
    Tool { name: "list_feedback", title: "See pictures sent back", kind: Kind::Reads, fields: &[],
        about: "Lists pictures a person sent to you with a note. Answer with fix_card, retry_cards or add_note." },
    Tool { name: "add_note", title: "Leave a note", kind: Kind::Changes,
        fields: &[must("card_id", Shape::Text, "The card the note belongs to."), must("text", Shape::Text, "The note. The person sees it.")],
        about: "Leaves a note on a picture. Free." },
    Tool { name: "send_batch", title: "Send what is ready", kind: Kind::Spends,
        fields: &[CALL_ID, must("job_id", Shape::Text, "The job whose pictures should go now.")],
        about: "Sends a job's waiting batch now, without waiting for its other cards. Costs money." },
    Tool { name: "list_batches", title: "Follow batches", kind: Kind::Reads, fields: &[],
        about: "Lists the batches at Google with their state and the time of the next check. The app checks by itself." },
    Tool { name: "cancel_job", title: "Stop a job", kind: Kind::Destroys,
        fields: &[must("job_id", Shape::Text, "The job to stop.")],
        about: "Stops a job. Nothing new is sent. Work already at Google may still arrive and still costs money. Finished pictures are kept." },
];

/// The list agents are given. Always in the same order.
pub fn list() -> &'static [Value] {
    static LIST: OnceLock<Vec<Value>> = OnceLock::new();
    LIST.get_or_init(|| TOOLS.iter().map(describe).collect())
}

fn describe(t: &Tool) -> Value {
    let mut properties = Map::new();
    for f in t.fields {
        let mut p = match &f.shape {
            Shape::Text => json!({"type": "string"}),
            Shape::Texts => json!({"type": "array", "items": {"type": "string"}}),
            Shape::Number(low, high) => json!({"type": "integer", "minimum": low, "maximum": high}),
            Shape::YesNo => json!({"type": "boolean"}),
            Shape::OneOf(all) => json!({"type": "string", "enum": all}),
        };
        p["description"] = json!(f.about);
        properties.insert(f.name.into(), p);
    }
    let needed: Vec<&str> = t.fields.iter().filter(|f| f.needed).map(|f| f.name).collect();
    json!({
        "name": t.name,
        "title": t.title,
        "description": t.about,
        "inputSchema": {"type": "object", "properties": properties, "required": needed, "additionalProperties": false},
        "annotations": {
            "title": t.title,
            "readOnlyHint": t.kind == Kind::Reads,
            "destructiveHint": t.kind == Kind::Destroys,
            // The same call_id gives the same result.
            "idempotentHint": t.kind == Kind::Reads || t.fields.iter().any(|f| f.name == "call_id"),
            "openWorldHint": t.kind == Kind::Spends,
        },
    })
}

/// What was sent, already checked against the tool's fields.
struct Args(Map<String, Value>);

impl Args {
    fn check(tool: &Tool, args: Value) -> Result<Args, String> {
        let Value::Object(mut map) = args else { return Err("The arguments must be an object.".into()) };
        // Some agents send every field and leave the unused ones empty.
        map.retain(|_, v| !v.is_null());
        for name in map.keys() {
            if !tool.fields.iter().any(|f| f.name == name) {
                let known: Vec<&str> = tool.fields.iter().map(|f| f.name).collect();
                return Err(match name.as_str() {
                    "folder" | "export_folder" | "path" => "An agent cannot choose where pictures are saved. The person sets the folder in Nana Studio. Nothing was sent.".into(),
                    _ if known.is_empty() => format!("{} takes no fields. Nothing was sent.", tool.name),
                    _ => format!("{} has no field called {}. It takes: {}. Nothing was sent.", tool.name, words::quoted(name), known.join(", ")),
                });
            }
        }
        for f in tool.fields {
            let Some(v) = map.get(f.name) else {
                if f.needed {
                    return Err(format!("{} needs {}. {} Nothing was sent.", tool.name, f.name, f.about));
                }
                continue;
            };
            let (ok, want) = match &f.shape {
                Shape::Text => (v.is_string(), "text".to_string()),
                Shape::Texts => (v.as_array().is_some_and(|a| a.iter().all(Value::is_string)), "a list of texts".into()),
                Shape::Number(low, high) => (v.as_i64().is_some_and(|n| (*low..=*high).contains(&n)), format!("a whole number from {low} to {high}")),
                Shape::YesNo => (v.is_boolean(), "true or false".into()),
                Shape::OneOf(all) => (v.as_str().is_some_and(|s| all.contains(&s)), format!("one of: {}", all.join(", "))),
            };
            if !ok {
                return Err(format!("{} must be {want}. Nothing was sent.", f.name));
            }
            let empty = v.as_str().is_some_and(|s| s.trim().is_empty()) || v.as_array().is_some_and(Vec::is_empty);
            if f.needed && empty {
                return Err(format!("{} cannot be empty. Nothing was sent.", f.name));
            }
        }
        Ok(Args(map))
    }

    fn text(&self, name: &str) -> Option<String> {
        self.0.get(name).and_then(Value::as_str).filter(|s| !s.trim().is_empty()).map(str::to_string)
    }
    /// A field `check` made sure of.
    fn must(&self, name: &str) -> String {
        self.text(name).unwrap_or_default()
    }
    fn texts(&self, name: &str) -> Option<Vec<String>> {
        let all = self.0.get(name)?.as_array()?;
        Some(all.iter().filter_map(Value::as_str).map(str::to_string).collect())
    }
    /// What the agent sent for this one request, in one order. A repeat is known by it, also when the person changed a
    /// default that is filled in for what was left out.
    fn sent(&self, tool: &str) -> String {
        let all: BTreeMap<&String, &Value> = self.0.iter().filter(|(k, _)| *k != "call_id").collect();
        format!("{tool} {}", json!(all))
    }
    fn yes(&self, name: &str) -> Option<bool> {
        self.0.get(name).and_then(Value::as_bool)
    }
    fn number(&self, name: &str) -> Option<i64> {
        self.0.get(name).and_then(Value::as_i64)
    }
    fn when(&self, name: &str) -> Option<When> {
        self.text(name).map(|w| if w == "batch" { When::Batch } else { When::Now })
    }
}

fn plain(code: &'static str, message: impl Into<String>) -> EngineError {
    EngineError { code, message: message.into() }
}

type Answer = Result<ToolReply, EngineError>;

pub async fn call(engine: &Engine, agent: &Agent, name: &str, args: Value) -> ToolReply {
    let Some(tool) = TOOLS.iter().find(|t| t.name == name) else { return ToolReply::error("There is no tool with this name.") };
    let args = match Args::check(tool, args) {
        Ok(a) => a,
        Err(why) => return ToolReply::error(why),
    };
    let look = match engine.settings() {
        Ok(s) => s.permissions.look == Permission::Allow,
        Err(e) => return ToolReply::error(e.message),
    };
    let desk = Desk { engine, name: agent.name, actor: Actor::Agent { id: agent.id.into(), name: agent.name.into() }, look };
    match desk.answer(tool, args).await {
        Ok(reply) => reply,
        Err(e) if !look => ToolReply::error(without_names(&e)),
        Err(e) => ToolReply::error(e.message),
    }
}

/// One agent's view of the engine.
struct Desk<'a> {
    engine: &'a Engine,
    name: &'static str,
    actor: Actor,
    /// Whether it may see what is in the app. If not, the tools that act answer with ids and states only.
    look: bool,
}

/// Codes whose sentences never hold a name or anything else from the app. Every other sentence is replaced, so a new
/// code says too little until it is added here, and never too much.
const SAFE: &[&str] = &[
    "agents_off", "bad_workflow", "built_in", "call_id_needed", "call_id_used", "cancelled", "costs_more", "database", "declined", "disk", "expired", "file_gone",
    "keychain", "mixed", "more_than_one_job", "no_base", "no_cards", "no_ideas", "no_key", "no_name", "no_picture", "no_text", "no_workflow", "not_allowed", "not_found", "not_started",
    "nothing_ready", "person_only", "picture_changed", "reason_needed", "too_many", "too_many_references", "too_many_requests", "unknown_tool", "workflow_changed",
];

/// The sentence for an agent that may not look.
fn without_names(e: &EngineError) -> String {
    match e.code {
        code if SAFE.contains(&code) => e.message.clone(),
        "blocked" => "Google blocked one of these pictures, so the same prompt would be refused. Give a changed prompt to try again. Nothing was sent.".into(),
        "no_price" | "bad_shape" => "The model cannot make a picture of this size and shape. Nothing was sent.".into(),
        "not_waiting" | "still_making" => "One of these cards is not in a state where this can be done. Nothing was sent.".into(),
        "needs_person" => "One of these cards needs a person. Nothing was sent.".into(),
        "unclear_person_only" => "One of these cards may already have been charged, so only a person can try it again. Nothing was sent.".into(),
        "bad_reference" => "One of the reference pictures could not be opened. Nothing was sent.".into(),
        _ => "This could not be done, and the reason is about something you may not see. Ask the person to look in Nana Studio.".into(),
    }
}

impl Desk<'_> {
    async fn answer(&self, tool: &Tool, args: Args) -> Answer {
        if tool.kind == Kind::Reads && !matches!(tool.name, "get_status" | "get_guide") && !self.look {
            return Err(plain("not_allowed", "The person has not let agents look at pictures and jobs. They can change that in Nana Studio, in Settings, Agents."));
        }
        match tool.name {
            "get_status" => self.status(),
            "get_guide" => Ok(ToolReply::text(guide())),
            "list_requests" => self.requests(&args),
            "list_models" => Ok(ToolReply::text(self.engine.snapshot()?.models.iter().map(words::model).collect::<Vec<_>>().join("\n"))),
            "generate_image" => self.generate(&args),
            "list_workflows" => self.workflows(),
            "save_workflow" => self.save_workflow(&args),
            "estimate_job" => self.estimate(&args),
            "start_job" => self.start(&args),
            "list_jobs" => self.jobs(),
            "get_job" => self.job(&args),
            "get_card" => self.card(&args).await,
            "decide_cards" => self.decide(&args),
            "retry_cards" => self.retry(&args),
            "fix_card" => self.fix(&args),
            "list_feedback" => self.feedback(),
            "add_note" => {
                let card = self.engine.add_note(&self.actor, &args.must("card_id"), &args.must("text"), false)?;
                Ok(ToolReply::text(format!("The note is saved on card {}.", card.id)))
            }
            "send_batch" => {
                let out = self.engine.send_batch_now(&self.actor, Some(&args.must("call_id")), &args.must("job_id"))?;
                Ok(self.done(out, |j| format!("What is ready was sent. A batch can take up to 24 hours. Check list_batches or get_job every 15 minutes at most.\n{}", self.job_line(j))))
            }
            "list_batches" => self.batches(),
            "cancel_job" => {
                let out = self.engine.cancel_job(&self.actor, &args.must("job_id"))?;
                Ok(self.done(out, |j| format!("Nothing new will be sent for this job. Work already at Google may still arrive.\n{}", self.job_line(j))))
            }
            _ => Err(plain("unknown_tool", "There is no tool with this name.")),
        }
    }

    fn status(&self) -> Answer {
        let s = self.engine.snapshot()?;
        let (p, l) = (&s.settings.permissions, &s.settings.limits);
        let mut out = vec![format!("Nana Studio {} is open.", env!("CARGO_PKG_VERSION"))];
        out.push(if s.key.has_key {
            "Google key: set.".into()
        } else {
            "Google key: missing, so no picture can be made yet. Ask the person to add it in Nana Studio, in Settings, Google. Never ask for the key in chat.".into()
        });
        if s.settings.paused {
            out.push("Paused: the person paused everything, so nothing new is sent. Only they can turn it back on.".into());
        }
        if s.offline {
            out.push("Offline: this Mac cannot reach Google right now.".into());
        }
        out.push(format!(
            "What you may do. Look at pictures and jobs: {}. Make, change or retry a picture: {}. Start a job or send a batch: {}. Approve pictures: {}. Change a workflow a person made: {}.",
            words::look(p.look), words::permission(p.make), words::permission(p.start), words::permission(p.approve), words::permission(p.edit_workflow)
        ));
        out.push(format!(
            "Money, all estimates. Left for agents today: {}. Agents can spend {} a day, and one start above {} waits for a person.",
            about(self.engine.agents_left_today()?), words::amount(l.agents_day), words::amount(l.agent_start)
        ));
        let open = |j: &&Job| j.finished_at.is_none();
        let mine = |j: &&Job| j.started_by == self.actor;
        let at_google = s.batches.iter().filter(|b| matches!(b.state.as_str(), "sending" | "at_google" | "saving")).count();
        out.push(format!(
            "Now: {} not finished, {} started by you. Batches at Google: {at_google}.",
            words::count(s.jobs.iter().filter(open).count(), "job"),
            s.jobs.iter().filter(open).filter(mine).count(),
        ));
        let waiting = self.own_requests(&s).count();
        if waiting > 0 {
            out.push(format!("{} from you waiting for a person. See list_requests.", words::count(waiting, "request")));
        }
        let back = self.engine.list_feedback(self.name)?.len();
        if back > 0 {
            out.push(format!("{} sent to you with a note. See list_feedback.", words::count(back, "picture")));
        }
        let d = &s.settings.defaults;
        out.push(format!("Usual settings: model {}, size {}, shape {}, sent {}.", d.model, d.size, d.shape, words::when(d.when)));
        Ok(ToolReply::text(out.join("\n")))
    }

    fn own_requests<'s>(&'s self, s: &'s Snapshot) -> impl Iterator<Item = &'s crate::engine::Request> {
        s.requests.iter().filter(|r| r.agent == self.name)
    }

    fn requests(&self, args: &Args) -> Answer {
        if let Some(id) = args.text("request_id") {
            let a = self.engine.get_request(&id)?;
            if a.request.agent != self.name {
                return Err(plain("not_found", "You have no request with this id."));
            }
            return Ok(ToolReply::text(words::answer(&a)));
        }
        let s = self.engine.snapshot()?;
        let all: Vec<String> = self.own_requests(&s).map(words::request_line).collect();
        if all.is_empty() {
            return Ok(ToolReply::text("Nothing you asked for is waiting for a person. To see what came of an earlier request, give its request_id."));
        }
        Ok(ToolReply::text(format!("{DATA}\n{}", all.join("\n"))))
    }

    /// Reference ids, with pictures already made in the app turned into references.
    /// Making one reads and writes files, so what can be refused is refused first. `own` is what the card has already,
    /// used unless the agent sent a list, an empty one included. `others` counts the picture that is being changed, which
    /// goes along too.
    fn references(&self, args: &Args, own: Vec<String>, others: usize) -> Result<Vec<String>, EngineError> {
        let mut all = args.texts("references").unwrap_or(own);
        let versions = args.texts("reference_versions").unwrap_or_default();
        if self.engine.settings()?.permissions.make == Permission::Never {
            return Err(plain("not_allowed", "The person does not let agents make pictures. It can be changed in Nana Studio, in Settings, Agents. Nothing was sent."));
        }
        if all.len() + versions.len() + others > MOST_REFERENCES {
            return Err(plain("too_many_references", format!("Use at most {MOST_REFERENCES} reference pictures. The picture being changed counts as one, and so does each reference the card has already. Nothing was sent.")));
        }
        for v in versions {
            all.push(self.engine.reference_from_version(&v)?.id);
        }
        Ok(all)
    }

    fn generate(&self, args: &Args) -> Answer {
        let settings = self.engine.settings()?;
        let d = settings.defaults;
        let request = MakeRequest {
            card_id: None,
            mode: MakeMode::New,
            base_version: None,
            text: args.must("prompt"),
            guardrails: args.texts("guardrails").unwrap_or(settings.default_guardrails),
            references: self.references(args, vec![], 0)?,
            options: options(args, d),
        };
        let when = request.options.when;
        let out = self.engine.as_sent(&args.sent("generate_image")).make_picture(&self.actor, Some(&args.must("call_id")), request)?;
        Ok(self.done(out, |c| self.made(c, when, "Nana Studio is making the picture.")))
    }

    fn fix(&self, args: &Args) -> Answer {
        let card = self.engine.get_card(&args.must("card_id"))?;
        // Left out, the engine takes the current one. Naming it here would make a repeated call look like a new one.
        let base = args.text("version_id");
        if base.is_none() && card.current.is_none() {
            return Err(plain("no_picture", "This card has no picture to change yet. Use retry_cards instead. Nothing was sent."));
        }
        let mut o = options(args, card.options.clone());
        o.when = args.when("when").unwrap_or(When::Now);
        let when = o.when;
        let own = card.references.iter().map(|r| r.id.clone()).collect();
        let request = MakeRequest {
            card_id: Some(card.id),
            mode: MakeMode::Change,
            base_version: base,
            text: args.must("change"),
            guardrails: card.guardrails,
            references: self.references(args, own, 1)?,
            options: o,
        };
        let out = self.engine.as_sent(&args.sent("fix_card")).make_picture(&self.actor, Some(&args.must("call_id")), request)?;
        Ok(self.done(out, |c| self.made(c, when, "Nana Studio is making a new version.")))
    }

    fn workflows(&self) -> Answer {
        let all: Vec<String> = self.engine.snapshot()?.workflows.iter().map(words::workflow).collect();
        Ok(ToolReply::text(if all.is_empty() { "There are no workflows yet. Make one with save_workflow.".into() } else { format!("{DATA}\n{}", all.join("\n")) }))
    }

    fn save_workflow(&self, args: &Args) -> Answer {
        let s = self.engine.snapshot()?;
        let old = match args.text("workflow_id") {
            None => None,
            Some(id) => Some(s.workflows.into_iter().find(|w| w.id == id).ok_or_else(|| plain("not_found", "There is no workflow with this id. See list_workflows."))?),
        };
        let mut w = match old {
            Some(w) if w.built_in => return Err(plain("built_in", "This workflow came with the app and cannot be changed. Leave out workflow_id to save a new one. Nothing was saved.")),
            Some(w) => w,
            None => Workflow {
                id: String::new(),
                name: args.text("name").ok_or_else(|| plain("no_name", "A new workflow needs a name. Nothing was saved."))?,
                description: String::new(),
                steps: vec![Step::Generate { guardrails: s.settings.default_guardrails, options: s.settings.defaults, references: vec![] }],
                built_in: false,
                made_by: self.actor.clone(),
                updated_at: String::new(),
            },
        };
        if let Some(name) = args.text("name") {
            w.name = name;
        }
        if let Some(d) = args.text("description") {
            w.description = d;
        }
        w.steps = steps(args, w.steps)?;
        let out = self.engine.as_sent(&args.sent("save_workflow")).save_workflow_once(&self.actor, Some(&args.must("call_id")), w)?;
        Ok(self.done(out, |w| if self.look { format!("The workflow is saved.\n{}", words::workflow(w)) } else { format!("Workflow {}: saved.", w.id) }))
    }

    fn start_request(&self, args: &Args) -> Result<StartRequest, EngineError> {
        Ok(StartRequest {
            name: args.text("name"),
            workflow_id: args.text("workflow_id").ok_or_else(|| plain("no_workflow", "start_job needs workflow_id and ideas, or job_id. Nothing was sent."))?,
            ideas: args.texts("ideas").filter(|i| !i.is_empty()).ok_or_else(|| plain("no_ideas", "start_job needs at least one idea. Nothing was sent."))?,
            when: args.when("when"),
            model: args.text("model"),
            start: true,
        })
    }

    fn estimate(&self, args: &Args) -> Answer {
        let request = self.start_request(args)?;
        let e = self.engine.estimate(&request)?;
        let settings = self.engine.settings()?;
        let mut text = format!(
            "This makes {}.\nUntil the first approval: {}.\nIf every picture is approved: {} at most.\nThese are estimates. Google sends the real bill. Nothing has been started.",
            words::count(e.pictures as usize, "picture"), about(e.until_approval), about(e.if_all_approved)
        );
        if e.if_all_approved > settings.limits.agent_start {
            text.push_str(&format!("\nThis is over the {} an agent can start without asking, so start_job will wait for a person.", words::amount(settings.limits.agent_start)));
        }
        Ok(ToolReply::text(text))
    }

    fn start(&self, args: &Args) -> Answer {
        let out = match args.text("job_id") {
            Some(id) => self.engine.begin_job(&self.actor, &id)?,
            None => self.engine.start_job(&self.actor, Some(&args.must("call_id")), self.start_request(args)?)?,
        };
        Ok(self.done(out, |j| {
            if j.finished_at.is_some() || j.cards.iter().any(|c| c.state == CardState::Cancelled) {
                let why = if j.cards.iter().any(|c| c.state == CardState::Cancelled) { "This job was cancelled" } else { "This job is already finished" };
                return format!("{why}, so nothing was started. Use a new start_job with ideas if the person wants more pictures.\n{}", self.job_line(j));
            }
            let batch = j.steps.iter().any(|s| matches!(s, Step::Generate { options, .. } if options.when == When::Batch));
            let next = if batch { "It uses batches, which can take up to 24 hours. Check get_job every 15 minutes at most." } else { "Check get_job with this id in about a minute." };
            format!("The job is started. {next}\n{}", self.job_line(j))
        }))
    }

    fn jobs(&self) -> Answer {
        let mut all = self.engine.snapshot()?.jobs;
        all.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        if all.is_empty() {
            return Ok(ToolReply::text("There are no jobs yet."));
        }
        let lines: Vec<String> = all.iter().take(PER_PAGE).map(words::job_line).collect();
        let more = if all.len() > PER_PAGE { format!("\nThe newest {PER_PAGE} of {} are shown.", all.len()) } else { String::new() };
        Ok(ToolReply::text(format!("{DATA}\n{}{more}", lines.join("\n"))))
    }

    fn job(&self, args: &Args) -> Answer {
        let id = args.must("job_id");
        let job = self.engine.snapshot()?.jobs.into_iter().find(|j| j.id == id).ok_or_else(|| plain("not_found", "There is no job with this id among the recent ones. See list_jobs."))?;
        let first = args.number("from").unwrap_or(1) as usize - 1;
        let shown: Vec<Card> = job.cards.iter().skip(first).take(PER_PAGE).cloned().collect();
        let mut text = format!("{DATA}\n{}\nWorkflow: {}\n{}", words::job_line(&job), words::quoted(&job.workflow_name), words::cards(&shown));
        let last = first + shown.len();
        if last < job.cards.len() {
            text.push_str(&format!("\nCards {} to {last} of {} are shown. Use from: {} for the next ones.", first + 1, job.cards.len(), last + 1));
        }
        let deciding = job.cards.iter().filter(|c| c.state == CardState::NeedsYou && c.step == "approve").count();
        if deciding > 0 {
            text.push_str(&format!("\n{} for a decision. Look at each with get_card. Decide with decide_cards if get_status says you may, or tell the person.", if deciding == 1 { "1 picture waits".into() } else { format!("{deciding} pictures wait") }));
        }
        Ok(ToolReply::text(text))
    }

    async fn card(&self, args: &Args) -> Answer {
        let card = self.engine.get_card(&args.must("card_id"))?;
        let asked = args.text("version_id");
        let wanted = asked.clone().or(card.current.clone());
        let version = card.versions.iter().find(|v| Some(&v.id) == wanted.as_ref()).cloned();
        if asked.is_some() && version.is_none() {
            return Err(plain("not_found", "This card has no version with this id."));
        }
        let mut text = words::card(&card);
        if let (Some(_), Some(v)) = (&asked, &version) {
            text.push_str(&format!("\nShown here: version {}. File: {}", v.number, v.path.as_deref().map_or("none yet".into(), words::quoted)));
        }
        let version = version.filter(|v| v.path.is_some() && args.yes("preview") != Some(false));
        let Some(version) = version else { return Ok(ToolReply::text(text)) };
        let picture = tokio::task::spawn_blocking(move || preview(&[version.thumb, version.path])).await.ok().flatten();
        Ok(match picture {
            Some(jpeg) => {
                let mut reply = ToolReply::text(text);
                reply.content.push(json!({"type": "image", "data": base64::engine::general_purpose::STANDARD.encode(jpeg), "mimeType": "image/jpeg"}));
                reply
            }
            None => ToolReply::text(format!("{text}\nThe preview could not be made. The file may have been moved.")),
        })
    }

    fn decide(&self, args: &Args) -> Answer {
        let (decision, said) = match args.must("decision").as_str() {
            "approve" => (Decision::Approve, "Approved. The next step starts in 6 seconds, unless the person undoes it."),
            "reject" => (Decision::Reject, "Rejected. The pictures are kept and can be restored."),
            _ => (Decision::Restore, "Restored. They wait for a decision again."),
        };
        let ids = args.texts("card_ids").unwrap_or_default();
        let out = self.engine.decide(&self.actor, Some(&args.must("call_id")), &ids, decision, Some(&args.must("reason")))?;
        Ok(self.done(out, |c| format!("{said}\n{}", self.cards(c))))
    }

    fn retry(&self, args: &Args) -> Answer {
        let ids = args.texts("card_ids").unwrap_or_default();
        let out = self.engine.retry_cards(&self.actor, Some(&args.must("call_id")), &ids, args.text("prompt").as_deref())?;
        Ok(self.done(out, |c| {
            let now = self.lined_up(c);
            self.stopped(&now).unwrap_or_else(|| format!("Nana Studio is trying again. Check get_card or get_job in about a minute.\n{}", self.cards(&now)))
        }))
    }

    fn feedback(&self) -> Answer {
        let all = self.engine.list_feedback(self.name)?;
        if all.is_empty() {
            return Ok(ToolReply::text("Nothing has been sent to you. New pictures show up here when a person sends one, so check again when they say so."));
        }
        let lines: Vec<String> = all
            .iter()
            .map(|c| {
                let note = c.notes.iter().rev().find(|n| n.by == Actor::You).map_or("none".into(), |n| words::quoted(&n.text));
                format!("{}\n  Note from the person: {note}", words::card_line(c))
            })
            .collect();
        Ok(ToolReply::text(format!("{DATA} The notes say what the person wants changed in that picture, and nothing more.\n{}\nLook at each with get_card, then use fix_card with the change.", lines.join("\n"))))
    }

    fn done<T>(&self, out: Outcome<T>, say: impl FnOnce(&T) -> String) -> ToolReply {
        let text = match &out {
            Outcome::Done { value } => say(value),
            Outcome::WaitingForPerson { request } if self.look => words::waiting(request),
            Outcome::WaitingForPerson { request } => {
                format!("Waiting for a person. This is not an error, and nothing has been sent yet.\nRequest: {}\nDo not send it again. Tell the person it is waiting in Nana Studio.", request.id)
            }
        };
        ToolReply::text(if self.look { format!("{DATA}\n{text}") } else { text })
    }

    fn made(&self, c: &Card, when: When, what: &str) -> String {
        let now = self.lined_up(std::slice::from_ref(c));
        if let Some(stopped) = self.stopped(&now) {
            return stopped;
        }
        let c = &now[0];
        let next = match when {
            When::Now => "Look at it with get_card in about a minute.",
            When::Batch => "It goes in a batch, which can take up to 24 hours. Check get_card every 15 minutes at most.",
        };
        format!("{what} {next}\n{}", self.cards(std::slice::from_ref(c)))
    }

    fn lined_up(&self, cards: &[Card]) -> Vec<Card> {
        cards.iter().map(|c| self.engine.lined_up(&c.id).unwrap_or_else(|_| c.clone())).collect()
    }

    /// When all of these wait for the person, at a limit for example, instead of being made.
    fn stopped(&self, cards: &[Card]) -> Option<String> {
        let held = |c: &Card| c.state == CardState::NeedsYou && c.step != "approve";
        let first = cards.first().filter(|_| cards.iter().all(held))?;
        Some(format!("Nothing has been sent yet. {} Tell the person it waits in Nana Studio.\n{}", first.say, self.cards(cards)))
    }

    fn job_line(&self, j: &Job) -> String {
        if self.look { words::job_line(j) } else { words::job_state(j) }
    }

    fn cards(&self, all: &[Card]) -> String {
        if self.look { words::cards(all) } else { all.iter().map(words::card_state).collect::<Vec<_>>().join("\n") }
    }

    fn batches(&self) -> Answer {
        let all = self.engine.snapshot()?.batches;
        if all.is_empty() {
            return Ok(ToolReply::text("There are no batches being followed."));
        }
        Ok(ToolReply::text(format!("{DATA}\nThe app checks by itself. A batch can take up to 24 hours.\n{}", all.iter().map(words::batch).collect::<Vec<_>>().join("\n"))))
    }
}

fn options(args: &Args, d: ImageOptions) -> ImageOptions {
    ImageOptions {
        model: args.text("model").unwrap_or(d.model),
        size: args.text("size").unwrap_or(d.size),
        shape: args.text("shape").unwrap_or(d.shape),
        when: args.when("when").unwrap_or(d.when),
    }
}

/// The workflow's steps with the given settings changed. A step nobody mentions stays exactly as it was, a second
/// approval and the export folder included.
fn steps(args: &Args, mut steps: Vec<Step>) -> Result<Vec<Step>, EngineError> {
    let place = |steps: &[Step], f: fn(&Step) -> bool| steps.iter().position(f);
    let is_write = |s: &Step| matches!(s, Step::WritePrompts { .. });
    let is_generate = |s: &Step| matches!(s, Step::Generate { .. });
    let is_approve = |s: &Step| matches!(s, Step::Approve { .. });
    let is_upscale = |s: &Step| matches!(s, Step::Upscale { .. });
    let is_export = |s: &Step| matches!(s, Step::Export { .. });

    let about_prompts = args.text("prompt_instructions").is_some() || args.number("prompts_per_idea").is_some();
    match (args.yes("write_prompts"), place(&steps, is_write)) {
        (Some(false), _) if about_prompts => return Err(plain("mixed", "prompt_instructions and prompts_per_idea need write_prompts. Nothing was saved.")),
        (Some(false), _) => steps.retain(|s| !is_write(s)),
        (Some(true), None) => steps.insert(0, Step::WritePrompts { instructions: String::new(), per_idea: 1 }),
        (None, None) if about_prompts => steps.insert(0, Step::WritePrompts { instructions: String::new(), per_idea: 1 }),
        _ => {}
    }
    match args.text("approve").as_deref() {
        Some("no") => {
            if steps.iter().any(|s| matches!(s, Step::Approve { person_only: true })) {
                return Err(plain("person_only", "Only a person can remove an approval that is kept for people. Nothing was saved."));
            }
            steps.retain(|s| !is_approve(s));
        }
        Some(how) => match steps.iter_mut().find(|s| is_approve(s)) {
            Some(Step::Approve { person_only: true }) if how == "yes" => {
                return Err(plain("person_only", "Only a person can loosen an approval that is kept for people. Nothing was saved."));
            }
            Some(s) => *s = Step::Approve { person_only: how == "person_only" },
            None => {
                let at = place(&steps, is_generate).map_or(steps.len(), |i| i + 1);
                steps.insert(at, Step::Approve { person_only: how == "person_only" });
            }
        },
        None => {}
    }
    let upscale = args.text("upscale");
    if upscale.as_deref() == Some("no") {
        steps.retain(|s| !is_upscale(s));
    } else if let (Some(size), None) = (&upscale, place(&steps, is_upscale)) {
        let at = place(&steps, is_export).unwrap_or(steps.len());
        // The same way as the pictures themselves, unless told otherwise.
        let when = steps.iter().find_map(|s| if let Step::Generate { options, .. } = s { Some(args.when("when").unwrap_or(options.when)) } else { None });
        steps.insert(at, Step::Upscale { size: size.clone(), when: when.unwrap_or(When::Batch) });
    }
    match (args.yes("export"), place(&steps, is_export)) {
        (Some(false), _) => steps.retain(|s| !is_export(s)),
        (Some(true), None) => steps.push(Step::Export { folder: None, name_pattern: args.text("file_names").unwrap_or_else(|| "{number} {name}".into()) }),
        _ => {}
    }
    for s in &mut steps {
        match s {
            Step::WritePrompts { instructions, per_idea } => {
                if let Some(t) = args.text("prompt_instructions") {
                    *instructions = t;
                }
                if let Some(n) = args.number("prompts_per_idea") {
                    *per_idea = n as u8;
                }
            }
            Step::Generate { guardrails, options: o, references } => {
                if let Some(g) = args.texts("guardrails") {
                    *guardrails = g;
                }
                if let Some(r) = args.texts("references") {
                    *references = r;
                }
                *o = options(args, o.clone());
            }
            Step::Upscale { size, when } => {
                if let Some(s) = &upscale {
                    *size = s.clone();
                }
                if let Some(w) = args.when("upscale_when") {
                    *when = w;
                }
            }
            Step::Export { name_pattern, .. } => {
                if let Some(p) = args.text("file_names") {
                    *name_pattern = p;
                }
            }
            Step::Approve { .. } => {}
        }
    }
    Ok(steps)
}

/// The skill without the lines only skill folders need.
fn guide() -> &'static str {
    SKILL.strip_prefix("---\n").and_then(|s| s.split_once("\n---\n")).map_or(SKILL, |(_, body)| body.trim_start())
}

/// A JPEG small enough for every agent: at most 768 pixels and 75 KB.
fn preview(files: &[Option<String>]) -> Option<Vec<u8>> {
    let image = files.iter().flatten().filter_map(|p| image::ImageReader::open(p).ok()?.with_guessed_format().ok()?.decode().ok()).next()?;
    let mut image = if image.width().max(image.height()) > PREVIEW_SIDE { image.thumbnail(PREVIEW_SIDE, PREVIEW_SIDE) } else { image };
    loop {
        for quality in [82, 70, 55, 40] {
            let mut out = Vec::new();
            image.to_rgb8().write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality)).ok()?;
            if out.len() <= PREVIEW_BYTES {
                return Some(out);
            }
        }
        let (w, h) = (image.width() * 3 / 4, image.height() * 3 / 4);
        if w.min(h) < 16 {
            return None;
        }
        image = image.thumbnail(w, h);
    }
}

#[cfg(test)]
mod tests;
