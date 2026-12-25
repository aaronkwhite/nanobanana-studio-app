# Nana Studio

Nana Studio is a Mac app for making pictures with Google's Nano Banana models. Make one picture and keep changing it until it is right, or hand over a list of ideas and get a picture for each. Batches cost half.

Agents on your Mac, such as Claude Code or Codex, can use it too. They ask for pictures and follow the work. Nano Banana makes the pictures, and you set what agents may do and spend.

You need your own Google key. Google charges you directly for what you make.

## What you can do

**Create** is for one picture at a time.

- Write a prompt, then choose the model, shape and size (1K, 2K or 4K).
- Say what should change to get a new try. Earlier tries are kept.
- Add up to 14 reference pictures, from your Mac or from pictures already in the app.
- Set guardrails, such as "No text". They are added to every prompt, and Google may not always follow them.

**The Board** is for jobs. A job runs a workflow on a list of ideas, one per line. Each job is a card that moves through To do, Making, Needs you, Enlarging and Done. You can open any picture large, approve or reject it, ask for a change, or leave a note.

**Workflows** are the recipes for jobs. The steps are:

1. Write prompts from each idea (1 to 8 per idea).
2. Make the picture.
3. Approve.
4. Enlarge to 2K or 4K.
5. Save to a folder.

Only step 2 is required. Two workflows come with the app, "Ideas to export" and "Quick drafts". Duplicate one to change it.

**Now or batch.** "Now" sends the request right away at full price. "Batch" costs half, and Google can take up to 24 hours. The app checks on batches by itself while it is open. A batch Google has not finished after 48 hours expires.

## Connect an agent

1. Open Nana Studio and go to Settings, Agents.
2. Turn on agent access. It is off until you do.
3. Press Connect next to your agent. The app shows the exact change to the agent's settings file before making it.
4. Press Add it, then restart the agent.

There is a Connect button for Claude Code, Claude Desktop, Codex (this also connects ChatGPT for Mac), Antigravity, Gemini CLI, Cursor, VS Code with Copilot, Devin Desktop and OpenCode. For anything else that speaks MCP, "Another agent" gives you an address, a token and a command.

Connecting also installs a [skill](skill/SKILL.md) that teaches the agent how to use the app. Claude Desktop needs one more step: upload the skill's ZIP file in Claude's settings. The Connect screen shows where the file is.

Then ask your agent for something like:

> Use Nana Studio to make a picture for each of these ideas. Tell me the cost before you start.

Agents can price and start jobs, ask for single pictures and changes, look at results, leave notes and save workflows. Nana Studio has to be open. Agents on the web cannot reach it.

### What agents may do

Each action is set to Allow, Ask or Never. Ask means the request waits on the Board until you answer. These are the settings you start with:

| Action | Setting |
|---|---|
| Look at pictures and leave notes | Allow |
| Make, change or retry a picture | Allow |
| Start a job or send a batch | Allow, within the limits below |
| Approve pictures | Ask |
| Change a workflow you made | Ask |

The app gives agents no way to read your key, delete jobs, or change these settings.

These rules cover what agents do through Nana Studio. An agent that can also run commands on your Mac has the same access to your files as you do, including this app's own, so only give that kind of access to agents you trust.

## Cost and limits

The app shows an estimate before anything is sent. These are Google's prices per picture, read on 2026-12-24. Both models, Nano Banana 3 and Nano Banana 2.1, cost the same.

| Size | Now | Batch |
|---|---|---|
| 1K | $0.0336 | $0.0168 |
| 2K | $0.0504 | $0.0252 |
| 4K | $0.113 | $0.0567 |

Writing prompts adds a small amount, and so does each picture sent along with a request. To spend less, make pictures at 1K and enlarge only the ones you approve.

You can change these limits in Settings:

| Limit | Starts at | When it is reached |
|---|---|---|
| One start by an agent | $1 | The agent has to ask you |
| All agents, each day | $5 | Agents' work waits for you or for the next day |
| Everyone, each day | $20 | All new work waits for you or for the next day |

Work stopped by a limit moves to Needs you, where you can press Go ahead. Work stopped by a daily limit goes on by itself the next day, within that day's limit. "Pause all" on the Board stops new requests from everyone.

The limits use the app's own estimates, and Google sends the real bill. For a second safeguard, set a spending cap on your Google project.

If the connection drops before Google answers, the picture is marked as possibly charged. The app does not send it again by itself, and only you can retry it.

## Your key and your pictures

- **Key:** in your Mac's Keychain. Get one from [Google AI Studio](https://aistudio.google.com/apikey).
- **Pictures:** in `Originals`, inside the picture folder set in Settings, General.
- **Exports:** in a folder named after the job, inside the picture folder, unless the workflow names another folder. An export never overwrites a file.
- **Everything else:** jobs, workflows, small previews and copies of your reference pictures are in `~/Library/Application Support/com.nanobanana.studio`.

Your prompts and reference pictures are sent to Google to make the pictures.

## Install

You build the app from source. You need:

- A Mac with the Xcode Command Line Tools (`xcode-select --install`)
- [Node.js](https://nodejs.org/) 20.19 or later in version 20, or 22.12 or later
- [Rust](https://rustup.rs/) 1.89 or later

```bash
git clone https://github.com/aaronkwhite/nanobanana-studio-app.git
cd nanobanana-studio-app
npm install
npm run tauri build
```

The app is written to `src-tauri/target/release/bundle/macos/`. Move it to your Applications folder before you connect an agent, because the agent's settings point to where the app is.

Open it, paste your Google key and press Save key.

## Development

```bash
npm run tauri dev    # the whole app
npm run dev          # only the screens, in a browser
```

`npm run dev` serves the screens at `http://localhost:5173` on sample data. It needs no key and sends nothing to Google. The purple Test data button at the lower left switches between everything at once, first run, no jobs, paused, no connection, agents off and a failed start. In `npm run tauri dev` the same button switches between your real data and the sample data. Neither is in the built app.

- `http://localhost:5173/?empty` shows the first launch.
- `http://localhost:5173/?theme=dark` shows dark mode.

Checks:

```bash
npm run check                    # types
npm run test:run                 # screen tests
(cd src-tauri && cargo test)     # Rust tests
```

Read [DESIGN.md](DESIGN.md) before changing how anything looks or reads.

## Project layout

The app is built with Tauri 2, SvelteKit, Svelte 5, Rust and SQLite.

```
src/
  lib/screens/      Create, Board, Workflows, Settings and the large view
  lib/ui/           Small shared controls and motion
  lib/app/          App state and calls to the engine
  lib/dev/          The stand-in engine for npm run dev
  lib/types/        Types that mirror the Rust ones
  app.css           Colors, type and spacing
src-tauri/src/
  engine/           Jobs, batches, limits, files and calls to Google
  engine/catalog.rs Models, sizes, shapes and prices
  mcp/              The agent server, its tools, and setup for each agent
  commands.rs       What the screens can ask the engine to do
  mac.rs            Mac parts: Copy picture, links, the quit question
  db.rs             Database setup and migrations
skill/SKILL.md      The guide agents read
scripts/            Development checks
docs/               Plans, specs and reviews
```

The [design spec](docs/superpowers/specs/2026-12-24-nana-studio-factory-design.md) and [build plan](docs/superpowers/plans/2026-12-24-nana-studio-factory.md) explain how the app works and why. Where they differ, the plan wins.

## Support

If Nana Studio saves you time, you can [buy me a coffee](https://www.buymeacoffee.com/aaronkwhite).

## License

MIT
