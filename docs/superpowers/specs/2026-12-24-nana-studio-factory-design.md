# Nana Studio: image generator and factory

Date: 2026-12-24
Status: being built. The owner said to go ahead on 2026-12-24. Screens call a run a "job", an image a "picture" and an upscale "enlarging". `docs/superpowers/plans/2026-12-24-nana-studio-factory.md` has the exact names used in code.

Items marked **(my call)** were filled in by Claude and not decided by the owner.

## What it is and why

Nana Studio is a Mac app that makes images with Google's Nano Banana models. Today it is a batch form whose generation path is broken. It becomes two things:

1. A place to make one image right now.
2. A factory: the user defines a workflow, starts a run, and watches cards move across a board.

A person and their agents get the same controls. An agent connects through a local MCP server, and a skill teaches it how to set up and use the app.

## The first workflow

The first release is built around one real job, "Ideas to export":

1. The user or an agent pastes a list of ideas, one per line.
2. Each idea becomes one or more image prompts.
3. Each prompt becomes an image.
4. Someone approves or rejects each image.
5. Approved images are upscaled.
6. The finished files are saved to a folder.

It ships as a built-in workflow that users can duplicate and change.

## Goals

- One image from a prompt, live or in batch, with optional guardrails and reference images.
- Any image can be opened large, noted, fixed, sent back to an agent, or used as a reference for the next one.
- Batch is offered everywhere an image is made or upscaled, and every batch can be followed from sent to saved.
- User-defined workflows made from an ordered list of steps.
- A board that shows every card, where it is, and what needs a person.
- Agents can do what a person can on images, workflows and runs, within the permissions and limits the person sets.
- All major agents that run on the Mac are supported, not only Claude.
- A paid result is never lost, and nothing is paid for twice without someone asking.
- The estimated cost is visible before anything is sent.

## Not in this version

- One instruction applied to a whole folder of images. References on Create and on a workflow step cover changing existing pictures. **(my call)**
- Video, credits, accounts, Stripe, PocketBase or the KIE API. The `feature/kie-api-commercialization` branch is not merged.
- A node canvas, branching or loops in workflows.
- A public web API. Agents connect on the same Mac only.
- Running while the app is closed.
- 8K output. Google's pages disagree on whether this API accepts it.
- Importing old jobs. The owner's database has none and no published release was found. The old tables stay untouched.

## What would make it a failure

- An agent loop spends money the user did not expect.
- A card sits in "working" forever.
- The app reports success for an image that was not saved.
- Setting up an agent means editing config files by hand.

## Approaches

**A. Everything inside the app (chosen, my call).** The Rust side owns the workflow engine, the database, calls to Google and the MCP server. The screens and the agent tools call the same functions. Boofer already works this way on the same stack, so its MCP server is a tested starting point. Trade-off: agents can only work while the app is open.

**B. A separate background engine.** A small always-on program does the work, and the app and agents both talk to it. It works with the app closed, but adds a second program to install, update, sign and debug. The engine in A is kept free of screen code so this stays possible.

**C. A local Node server like Bench.** Quickest to copy from Bench, but it would replace the working Tauri and Rust base, and it is harder to hand to other users.

## How it works

### Words

- **Workflow:** a named, ordered list of steps.
- **Run:** one use of a workflow on a list of ideas. It keeps its own copy of the steps, so editing the workflow later does not change it.
- **Card:** one image on its way through a run.
- **Attempt:** one paid request: a prompt, an image or an upscale. Remaking adds an attempt and keeps the earlier image.
- **Guardrails:** rules added to every prompt, such as "no text, no people". They are set on Create or on a workflow's Generate step. Google's API has no separate field for them that we found, so they are sent as part of the prompt and are not guaranteed. **(my reading of the owner's word)**
- **Version:** an image made from an earlier one. Versions are kept in order, so nothing is lost while iterating.
- **Note:** text attached to an image, for yourself or for an agent.
- **Batch:** one group of attempts sent to Google together, with its own ID.

### Steps

| Step | What it does | Settings |
|---|---|---|
| Write prompts | Turns each idea into image prompts using a text model | Instructions, prompts per idea (1 to 8) |
| Generate | Makes an image from the card's prompt | Guardrails, model, size, shape, reference images, now or batch |
| Approve | Waits for a decision | Who can approve: follow the agent permissions, or only a person |
| Upscale | Enlarges the image without changing it | 2K or 4K, now or batch |
| Export | Copies the final file to a folder | Folder, file name pattern |

Rules, checked when a workflow is saved:

- It has exactly one Generate step.
- Write prompts, if used, comes first. Without it, each idea is used as the prompt.
- Approve, Upscale and Export come after Generate. Upscale is used at most once.
- Export, if used, comes last.

A card is created for each idea when the run starts, so a failed prompt has a card to show it. When an idea gets more than one prompt, the extra cards are added then. A run on images skips Write prompts and creates one card per image.

The built-in workflow follows the agent permissions. Whether an agent can approve comes from the permissions under "What agents can do". A workflow can be stricter than those permissions, never looser.

### Card states

A card has a current step and one state: `waiting`, `working`, `needs_you`, `needs_agent`, `failed`, `rejected`, `cancelled` or `done`. The run's status is worked out from its cards. The one thing stored on the run is whether someone asked it to stop. A run with both finished and failed cards shows both counts.

- A failed card keeps its reason and can be retried from the step that failed.
- An image Google blocks for safety is `failed`, with that reason.
- A result that is missing or not understood is `failed`, never skipped.
- Rejecting keeps the image. Restoring returns the card to the approval step where it was rejected.
- Any card that is not working can be remade. The new image becomes the current one, later steps start over, and it needs approval again. Export adds a new file and never overwrites one. **(my call)**
- Cancelling stops new work at once and asks Google to cancel what was sent. A card already sent stays `working`, marked "stopping", until Google answers. If a paid image still arrives, it is kept on the cancelled card and goes no further.
- A cancelled card can be resumed. **(my call)**

### Looking, fixing and reusing

Clicking any image, on any screen, opens it large over the app. Escape closes it and the arrow keys move between images. From there a person can:

- Approve or reject it, when it is waiting for approval.
- **Fix it:** say what should change. The current image is sent as a reference with that instruction, and the result is the next version.
- **Edit the prompt:** open Create with the same prompt, guardrails, references and settings filled in.
- **Use it as a reference:** open Create with the image attached and an empty prompt. Any generated image can be used, up to Google's limit of 14 per request (at most 10 of objects and 4 of characters).
- **Add a note**, which stays with the image.
- **Send it to an agent** with a note. The card becomes `needs_agent` and shows "With Codex since 9:40", with the agent's name. An agent sees it the next time it checks, because the app cannot wake an agent up. A person can take it back at any time.

A fix made on a card stays on that card and needs approval again. An image made in Create stands alone.

### Now or batch

- **Now** sends one request per image, at most 4 at a time. **(my call)**
- **Batch** costs half. Google aims to finish within 24 hours, and a batch that has not finished after 48 hours expires.
- A batch step sends once every card in the run that could still reach it has arrived or dropped out. Failed, rejected and cancelled cards count as dropped out. If one comes back, it goes in a later batch. "Send what's ready" sends earlier.
- Every place that makes or upscales an image offers both, with both prices.
- After a decision, the next step is held for 6 seconds so it can be undone. This includes a live upscale, the last decision that would release a batch, and export. The Rust engine holds it, not the screen.
- The Start a run dialog begins with the workflow's own choice of now or batch. Changing it applies to Generate and Upscale in that run only.
- Defaults: workflows use batch for Generate and Upscale. Create and fixes use now. **(my call)**
- Prompt writing always runs now. It costs little, and batching it could add a day of waiting. **(my call)**
- A batch can hold a single image and still costs half.

**Following a batch.** The Board has a Batches list. Each entry shows what is in it, when it was sent, its state at Google, when it was last checked and when it will be checked next, with "Check now" and "Cancel". It stays listed until every image is saved or has a reason why not. Batches sent from Create, a workflow, a fix or an agent all appear there and use the same tracking.

### Never paying twice

1. Before any request, the app saves an attempt with its own ID and the state `sending`. For a batch it also saves the batch ID and its list of cards.
2. The batch ID is the batch's display name at Google. Google's name for it is saved as soon as it is returned.
3. If the app crashes or times out while sending a batch, it looks for that ID in Google's batch list and keeps looking on the normal timer. Not finding it does not prove it was never sent, so the cards become "May have been charged" and are not sent again automatically.
4. A live request that ends without a clear answer is treated the same way.
5. Only a person can retry a card marked "May have been charged". Agents are refused. **(my call)**
6. An image file is named by its attempt ID and written before the card is updated. At launch, the app matches any such file to its attempt, so a crash between the two loses nothing.
7. If a file cannot be saved, a batch result is downloaded again later. A live result is held in memory and the user is asked to free space or pick another folder.
8. The app checks that it can write to the image folder before sending anything.
9. The key cannot be replaced while a batch is running, unless the user confirms that its results may be lost.
10. Every tool that spends money (`start_run`, `generate_image`, `fix_card`, `retry_cards`, `send_batch`) and `decide_cards` requires an ID chosen by the agent for that call. Repeating one returns the original run instead of starting another.
11. Cancel reports what Google answered. A run with work still at Google cannot be deleted.

The Rust side checks batches on a timer, not the screen: after 1, 2, 4 and 8 minutes, then every 15 minutes, and once at launch. This is the pattern Bench uses.

### Google requests

- Default image model: `gemini-nano-banana-3`. Also offered: `gemini-nano-banana-2.1`. Upscale always uses `gemini-nano-banana-3`, the only model that supports it.
- Prompt writing uses `gemini-3.5-flash-lite`, asking for structured JSON.
- Size and shape are sent as `generationConfig.imageConfig.imageSize` and `aspectRatio`, not written into the prompt.
- Upscale sends `imageConfig.task = UPSCALE` and the image only. Google rejects the request if it includes text or a shape.
- Models, sizes, shapes and prices live in one Rust table that the screens and agent tools both read.

Prices per image from Google's pricing page, read 2026-12-24:

| Size | Now | Batch |
|---|---|---|
| 1K | $0.0336 | $0.0168 |
| 2K | $0.0504 | $0.0252 |
| 4K | $0.113 | $0.0567 |

Prompt writing and image inputs are charged by the token and add a small amount. Generating at 1K and upscaling only approved images means rejected ones cost only the 1K price.

Google's own pages disagree on where a batch's state and result file appear in the response. The live test in phase 1 settles it. The real response, with private values removed, becomes a test fixture.

### Data

One database migration adds `workflows`, `runs`, `cards`, `attempts`, `batches` and `events`. Workflow steps are stored as JSON and checked in Rust. Each attempt stores its model, settings, estimated cost, who started it (person or agent) and its file path. A single image is a run with one Generate step and one card, so there is only one path through the code.

The Gemini key moves from the database to the Mac's Keychain. The old copy is deleted only after the Keychain copy has been read back. The bundle identifier and data folder stay as they are.

### Screens

`DESIGN.md` describes every screen, state, key and motion as built. In short:

- **Create** is picture first: the picture fills the room, the prompt box floats at the bottom, the tries stand on the right.
- **Board** has five lanes: To do, Making, Needs you, Enlarging, Done. A card is a job. Requests from agents are cards in Needs you. The owner approved this layout on 2026-12-24.
- **Large view, Workflows, New job, Settings and first launch** are in `DESIGN.md`.
- Nano Banana makes the pictures. Agents only ask for them and follow the work, so the app says "Started by" and has no agent picker.

**History:** each card keeps who did what, when, and what it cost. Agents must give a short reason when they approve or reject.

**Pause all** stops new requests from everyone and stays on after a restart. Turning off agent access in Settings stops only agents.

**Notifications:** one Mac notification per job that needs a person or has finished, one when an agent asks for permission, one when a limit is reached, and a count on the Dock icon. Never one per picture.

### What agents can do

Each action is set to Allow, Ask or Never. Three presets fill the table. **(my call, the owner picks the default)**

| Action | Careful | Balanced (proposed default) | Hands-off |
|---|---|---|---|
| Look at images, leave notes | Allow | Allow | Allow |
| Make, fix or retry an image | Ask | Allow | Allow |
| Start a run or send a batch, up to the limit | Ask | Allow | Allow |
| Approve images | Never | Ask | Allow |
| Change a workflow a person made | Never | Ask | Allow |
| Delete runs or workflows | Never | Never | Never |

Rejecting, restoring and making a new workflow follow "Make, fix or retry". An agent can cancel work it started, and must ask to cancel anyone else's.

No setting lets an agent: read or change the key, change permissions or limits, answer its own request, undo Pause all, retry a card marked "May have been charged", loosen a step that only a person can approve, choose the export folder, overwrite or permanently delete files, or use a file on the Mac as a reference unless a person added it.

**When the answer is Ask:**

1. The tool returns at once with `waiting_for_person`, a request ID and the highest cost. This is a normal result, not an error.
2. The person sees the request in the app and as a Mac notification.
3. If allowed, the app runs exactly what was asked. The agent does not send it again.
4. A request expires after 7 days. Asking for the same thing again returns the same request. Something declined stays declined for 24 hours. An agent can have 10 waiting at most.

**Limits:**

| Limit | Default | When reached |
|---|---|---|
| One start by an agent | $1 | It becomes a request |
| One run started by an agent | The highest cost shown when it started | Its cards need a person |
| All agents, each day | $5 | Agents wait for a person |
| Everyone, each day | $20 | A person confirms to go over |

The highest estimate is set aside in one database step before a request is sent, so two agents cannot both spend the last dollar. Work with an unclear result stays counted. A model with no known price is refused. Days end at midnight on the Mac. Work held by a daily limit goes on by itself the next day, inside that day's limit, and the card says so. Work that waited in line past midnight is counted again on the new day. Totals are labeled as estimates, because Google sends the real bill and its own cap can lag by about 10 minutes.

### Agents

Any agent that runs on this Mac can connect. Named setup is provided for Claude Code, Claude Desktop, Codex and ChatGPT for Mac (they share one setup), Antigravity, Gemini CLI, Cursor (now also called Grok Build), VS Code and Copilot, Devin Desktop (formerly Windsurf) and OpenCode. "Another agent" shows the address, a token and the command. Web and cloud agents, such as ChatGPT on the web and claude.ai, cannot reach an app on the Mac.

**One server, two ways in.** The app runs one MCP server on `127.0.0.1`, off until the user turns it on. A small connector program ships inside the app and passes messages to that server. Named agents use the connector, because every one of them supports it. It keeps the token out of the agent's config file and can answer "Open Nana Studio" when the app is closed. Other clients can use the address directly.

**Connecting** happens in Settings. The user presses Connect, sees the exact change, and the app adds it to the agent's existing config without replacing anything else. It also installs the skill and says if the agent needs a restart. Each connection has its own name and token, a last active time, and Disconnect.

**Protection.** Every request needs a token, and the Host and Origin headers are checked. Boofer's listener has no token and does not check Host, so those parts are new. Which Origin values editors send has to be recorded in testing before the rule is fixed.

**Rules for every tool, so that all agents can use them:**

- Answer in well under 30 seconds. Copilot's documented default stops there.
- Everything important is in plain text. Pictures and structured data are extras.
- `get_card` gives the ID, state and full file path as text, then one preview of at most 768 px and about 75 KB.
- Inputs are flat objects, checked by the app. Names use letters, digits and underscores, under 40 characters. The server is called `nanastudio`.
- Tools say truthfully whether they only read or can destroy. Safety never depends on that.
- Notes, prompts and file names are returned as labeled data, not instructions.
- Both the 2026-07-28 MCP version and the earlier ones are supported.

| Tool | Purpose |
|---|---|
| `get_status` | Is the key set, what is running, what the agent may do, how much is left |
| `get_guide` | How to use the app, for agents without skills |
| `list_requests` | What is waiting for a person, or one request by ID |
| `list_models` | Models, sizes, shapes, prices |
| `generate_image` | Make one image, now or in batch, with guardrails and references |
| `list_workflows`, `save_workflow` | Manage workflows |
| `estimate_run`, `start_run` | Price a run, then start it |
| `list_runs`, `get_run` | See progress and cards |
| `get_card` | Details, file path and a small preview the agent can look at |
| `decide_cards` | Approve, reject or restore |
| `retry_cards` | Retry, or remake with a new prompt |
| `fix_card` | Make a new version from an instruction, now or in batch |
| `list_feedback`, `add_note` | Images sent to an agent with notes, and replies |
| `send_batch`, `list_batches` | Send what's ready, and follow batches |
| `cancel_run` | Stop a run |

- Tools that start work return an ID straight away. The agent then asks for progress.
- These rules guard against mistakes, not against a hostile program with full access to the Mac.
- The daily agent limit covers any request in a run an agent started, and any request an agent caused by approving, fixing, retrying or sending a batch in someone else's run.
- The number of images is ideas times prompts per idea. Every count and cost uses it.
- `estimate_run` returns two numbers: the cost up to the first approval, and the most it could cost if everything is approved.
- The app cannot wake an agent. An agent sees new work the next time it checks. For Codex, Claude Code and Cursor, "Send to agent" can also open the agent with a message ready to send.

**Skill.** One plain `SKILL.md` for every agent, with no features that only Claude understands. It covers setup (open the app, ask the user to add their key, check `get_status`) and use (single images, designing a workflow, starting and following a run, reviewing images, picking up images sent back with notes, waiting for a person, handling failures, saying the cost before large runs). Connect installs it to `~/.agents/skills/nana-studio/`, which most of these agents read, to `~/.claude/skills/nana-studio/` for Claude Code, and to the agent's own folder where neither is read. Claude Desktop gets a ZIP.

## Build order

Each phase gets its own plan and leaves the app working.

1. **Generation that works.** Engine, data, Keychain, Google requests, batch checking, recovery. Ends with one live image, one live upscale and one two-image batch, which should cost under $0.25 in total. The owner approves that spend first.
2. **Create.** Logo, icon and the look in `DESIGN.md`, the Create screen, the large image view, notes, fixes and references.
3. **Factory.** Workflow steps, the built-in workflow, editor, board and Batches list.
4. **Agents.** MCP server, connector, permissions, requests, limits, Settings, skill. Ends with Claude Code, Codex and Antigravity each running "Ideas to export" using only the skill, with a person approving, and a connection check for every other named agent.

## Testing

- Step rules, card states and cost estimates are tested as plain functions.
- Google calls are tested against a local fake server, including errors, blocked images, missing results, timeouts and a crash between sending and saving.
- Every agent tool is tested through the real MCP server, directly and through the connector.
- For each named agent, by hand: connect, list tools, call one, look at a preview, disconnect. Also with the app closed, and after an app update.
- Limits are tested with two agents spending at the same time.
- Screens are checked in the running app, light and dark.
- Tests never call Google. Live checks are run by hand, with approval.

## Left to the builder

Module layout, table columns, exact tool arguments, retry timing for network errors, preview size and file name pattern syntax.
