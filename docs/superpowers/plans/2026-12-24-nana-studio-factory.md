# Nana Studio factory: build plan

Goal: one Mac app that makes pictures with Nano Banana (one at a time or in jobs), a board that shows every job, and a local server so any agent on this Mac can run it.

Spec: `docs/superpowers/specs/2026-12-24-nana-studio-factory-design.md`. Where this plan and the spec differ, this plan wins (the board and Create were redrawn after the spec was written; the spec is being updated).

## Decisions that apply everywhere

- **Nano Banana makes the pictures. Agents only ask for them.** Text says "Started by Codex", never "Made by Codex". The app never assigns work to an agent.
- Words on screen and in tool replies: job, picture, workflow, agent, batch, try/version. Costs are estimates: "about $0.03". No em or en dashes, no exclamation marks.
- Shared types: `src-tauri/src/engine/types.rs`, mirrored in `src/lib/types/engine.ts`. Do not rename fields.
- Tests never call Google. No key is ever printed, logged or returned.
- Nothing is committed. The owner decides when.
- `pocketbase/` and `static/images/nana-studio-logo-*` are not touched.

## Parts

| Part | Files | Owner |
|---|---|---|
| Engine | `src-tauri/src/engine/**`, `db.rs`, `lib.rs`, `commands.rs`, `Cargo.toml`, `tauri.conf.json` | engine |
| Agent server, connector, setup, skill | `src-tauri/src/mcp/**`, `main.rs`, `skill/**` | agents |
| Screens, look, icon | `src/**`, `static/**`, `src-tauri/icons/**`, `DESIGN.md` | screens |

The old `jobs` commands, `src-tauri/src/commands/**`, and the old screens are replaced and removed. The old database tables and rows stay.

## Engine

`pub struct Engine` (cheap to clone, `Arc` inside, no Tauri types in its logic) with an injected notifier `Arc<dyn Fn(Notice) + Send + Sync>`. `Notice::Changed` becomes the Tauri event `changed`; other notices become Mac notifications.

Public methods. Every one that acts takes `actor: &Actor`. All errors are `EngineError { code: &'static str, message: String }`, and the message is a plain sentence fit to show a person.

| Method | Returns |
|---|---|
| `snapshot()` | `Snapshot` |
| `get_card(card_id)` | `Card` with history |
| `make_picture(actor, call_id: Option<&str>, MakeRequest)` | `Outcome<Card>` |
| `select_version(actor, card_id, version_id)` | `Card` |
| `estimate(StartRequest)` | `Estimate` |
| `start_job(actor, call_id, StartRequest)` | `Outcome<Job>` |
| `begin_job(actor, job_id)`, `cancel_job(actor, job_id)` | `Outcome<Job>` |
| `delete_job(job_id)` | `()` person only, refused while work is at Google |
| `decide(actor, call_id, card_ids, Decision, reason: Option<&str>)` | `Outcome<Vec<Card>>` |
| `undo(card_ids)` | `Vec<Card>` within the 8 second hold |
| `retry_cards(actor, call_id, card_ids, prompt: Option<&str>)` | `Outcome<Vec<Card>>` |
| `add_note(actor, card_id, text, to_agent: bool)`, `take_back(card_id)` | `Card` |
| `list_feedback(agent_name)` | `Vec<Card>` |
| `save_workflow(actor, Workflow)` (empty id = new), `duplicate_workflow(workflow_id)`, `delete_workflow(workflow_id)` | `Outcome<Workflow>` / `Workflow` / `()` |
| `answer_request(request_id, allow: bool)` | `()` runs exactly what was asked |
| `get_request(id)` | request with state `waiting`, `allowed`, `declined`, `expired` and its result |
| `add_references(paths)`, `reference_from_version(version_id)` | `Vec<Reference>` / `Reference` |
| `send_batch_now(actor, call_id, job_id)`, `check_batch(batch_id)`, `cancel_batch(actor, batch_id)` | |
| `settings()`, `save_settings(Settings)`, `set_paused(bool)` | |
| `key_status()`, `save_key(&str, confirm)`, `delete_key(confirm)` (refuse with `batch_running` while a batch is unfinished), `test_key()` | |
| `touch_agent(id)` | records last active |

Tauri commands have the same names and argument names, act as `Actor::You`, and unwrap `Outcome`. Extra commands: `show_in_finder(version_id)`, `save_copy(version_id, dest)`, `copy_image(version_id)`, `open_link(which)`, and from the agents part `connect_preview(id)`, `connect_agent(id)`, `disconnect_agent(id)`.

Behaviour that must hold, each with a test:

1. An attempt row is saved as `sending` before any request. A live request that ends without a clear answer is `unclear`, never resent by itself, and only a person can retry it.
2. A batch is saved with our id as its display name before sending. After a crash or timeout the app looks it up at Google by that name.
3. The picture file is written (temporary name, then rename) before the row says ready. At launch, files without a ready row are matched back.
4. A batch result that is missing, blocked or not understood fails that card with a reason. Results are matched by key, never by order.
5. Batches are checked after 1, 2, 4, 8 minutes, then every 15, and once at launch. A batch step sends once every card that could still reach it has arrived or dropped out.
6. A decision is held 8 seconds in the engine (the screens offer Undo for 6) before the next step starts. Undo inside that time leaves no trace at Google.
7. Limits: the highest estimate is reserved in one database transaction before sending. Two agents cannot both spend the last dollar. A model with no known price is refused.
8. Permissions: Allow, Ask, Never as in the spec. Ask returns `WaitingForPerson`. Same `call_id` returns the first result. An agent can never retry an unclear card, answer its own request, change settings, or approve a step marked `person_only`.
9. Paused: nothing new is sent, by anyone, also after a restart. Work already at Google still gets collected.
10. At most 4 live requests at once. 429 and 503 before acceptance back off and try again up to 3 times; those are clear answers, not `unclear`.
11. Column of a job: any request, failure, unclear or decision waiting = needs_you; else any card at generate or before that is working = making; else upscale or export = enlarging; not begun = todo; otherwise done.

Google: models, sizes, shapes and prices in one table (`engine/catalog.rs`). Image `gemini-nano-banana-3` (default) and `gemini-nano-banana-2.1`; upscale `gemini-nano-banana-3` with `imageConfig.task = UPSCALE` and only the image; prompts `gemini-3.5-flash-lite` with JSON output. `generationConfig.imageConfig.imageSize` and `aspectRatio`. Accept a batch's state and results in every place Google's documentation shows them.

In debug builds only: `NANA_DATA_DIR` moves all data, `NANA_GOOGLE_URL` points at a fake Google, and with either one set the key lives in memory, never the Keychain. `scripts/fake-google.mjs` is that fake: live, batch, upscale, prompt writing, plus prompts containing `FAIL_SAFETY`, `FAIL_DROP`, `FAIL_429` and `FAIL_MISSING`.

Files: pictures in `<image folder>/Originals/<version id>.<ext>`, thumbnails in the data folder, exports in `<image folder>/<job name>/`. An export never overwrites.

### Added after the plan review

- One engine per data folder, by an exclusive lock taken before recovery.
- The engine owner also does the join in `lib.rs`: fills `Snapshot.agents`, starts and stops the agent server with the setting, turns notices into notifications and the Dock count, registers the connect commands, and opens the asset scope for thumbnails, references and folders holding versions only.
- A picture with a missing or different key at Google is kept, not ended. The key that sent it can still collect it.
- Work stopped by a limit is `needs_you` with a step other than `approve`. The screens offer Go ahead, which is `retry_cards`.
- A stored approval remembers which version it was for, and does nothing if that changed.
- A refused key or missing credit stops sending once, for everyone, and keeps the work waiting.
- Quitting asks first only while live requests are out or a picture is unsaved. The Mac stays awake only while live requests are out.
- A remembered `call_id` counts for 24 hours.
- The live check also sends one batched upscale, because Google does not document it.

## Agent server

- MCP over HTTP on `127.0.0.1` inside the app, on only while agents are enabled. Bearer token per connection, Host and Origin checked. Protocol 2026-07-28 and the earlier versions clients still send.
- Connector: the app's own binary started with `mcp --agent <id>` speaks stdio and passes messages to the server. It reads its token from a 0600 file in the data folder. If the app is closed it answers every call with "Open Nana Studio" as a normal tool error, and connects once it opens.
- Setup for Claude Code, Claude Desktop, Codex (shared with ChatGPT for Mac), Antigravity, Gemini CLI, Cursor, VS Code, Devin Desktop, OpenCode, and "another agent". Preview shows the exact change. It merges into the agent's file, keeps a backup, and touches nothing else. Disconnect removes only our entry. Tests use temporary home folders; the owner's real config is never touched while building.
- Tools as listed in the spec, with "run" renamed to "job": `get_status get_guide list_requests list_models generate_image list_workflows save_workflow estimate_job start_job list_jobs get_job get_card decide_cards retry_cards fix_card list_feedback add_note send_batch list_batches cancel_job`.
- Skill: `skill/SKILL.md`, plain, no Claude-only features.

## Screens

Create (picture first), Board, Workflows, Settings, large view, New job, first launch. Light, dark and match the Mac. Sidebar uses the Mac's own translucent material. See `DESIGN.md`.

## Finish

1. `cargo test`, `npm run check`, `npm run test:run`, `npm run build` all pass.
2. The app runs against the fake Google: one picture, a change, a job from ideas to export, a batch, an over-limit request, a restart in the middle.
3. A real MCP client goes through the connector and runs a job end to end.
4. A separate reviewer reads the whole change. Real problems are fixed.
5. Release build made. The one live check with real money (under $0.25) waits for the owner's go.
