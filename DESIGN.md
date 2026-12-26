# Nana Studio design

Updated 2026-12-24 to match the app as built. This file wins over `docs/design-system.md` and every older spec. The values live in `src/app.css`. If the two disagree, one of them is a bug.

## The idea

**The picture is the interface.** Nana Studio is a place to make pictures and judge them. The app is gray, so the color on screen comes from the pictures. One color belongs to the app: banana yellow.

**Who does what.** Nano Banana makes the pictures. People and agents ask for them. So a job says "Started by Claude Code", never "Made by". There is nowhere to pick an agent, because an agent is not a way of making a picture.

**Two rooms.** Create is for one picture at a time and belongs to the person. The Board is for jobs, whoever started them. Everything else supports those two.

## Rules that do not bend

1. **Yellow means "your move".** It is on the count of things waiting and on the button that moves your work on. On the Board that is Go through all. New job is yellow there only when nothing is waiting for you. Never on a selection, a status, Undo or decoration. The logo is the only other yellow.
2. **One yellow button in each place that has a job to do.** A screen has one, a dialog or the large view has its own. The buttons on Board cards and requests are plain, because Go through all is the yellow one there. Two never sit side by side.
3. **Dark text on yellow, always.** White on yellow cannot be read. The banana in the logo is a drawing, not text.
4. **Nothing is drawn on a picture**, except a try number on a small one. No tint, gradient or badge. Captions go beside or below.
5. **The whole picture is always one click away.** Board cards may crop. The large view and Create never do.
6. **Money is shown before it is spent**, on or beside the button that spends it. That includes Approve on a card, when a large picture follows.
7. **Color never carries meaning alone.** Every state has words.
8. **No guessed progress.** "5 of 12 made" is a fact, so it gets a bar. How long one picture has left is not known, so we say when it started.

## Logo and icon

| Where | Which drawing |
|---|---|
| 256 px and up | `static/mark.svg`: the logo as drawn, a yellow hexagon with the NANA banana in the lower right |
| Under 256 px, so everywhere in the app today | `static/mark-small.svg`: the same hexagon and NANA banana, with the banana bigger |
| App icon | `src-tauri/icons/icon.svg`: a yellow tile with the NANA banana, big, in the lower right. The other sizes are made from it with `npx tauri icon`. |

The white banana on yellow never changes. Inside the app the yellow is a hexagon, in the Dock it fills the tile. The name is written "Nana Studio" in the system font. Do not recolor, tilt, outline or redraw the logo. The banana always has its NANA letters.

**The hexagon is also how the app says "working".** A short line runs around the logo's outline (`src/lib/ui/Hex.svelte`). It is the only turning thing in the app, and it is in the text color, not yellow.

## Color

Neutrals are pure gray, so they do not tint how a picture looks.

| Token | Light | Dark | Use |
|---|---|---|---|
| `--bg` | `#FFFFFF` | `#161616` | Main area and panels |
| `--canvas` | `#F4F4F4` | `#1E1E1E` | Board lanes, the room behind a picture |
| `--card` | `#FFFFFF` | `#282828` | Cards, fields, plain buttons |
| `--sunk` | `#EBEBEB` | `#2C2C2C` | Hover, track of a two-way control, disabled |
| `--sel` | black 8.5% | white 11% | Chosen item in a list or the top bar |
| `--raised` | `#FFFFFF` | `#4A4A4A` | Chosen half of a two-way control |
| `--line` | `#DEDEDE` | `#363636` | Dividers, card and button edges |
| `--line-strong` | `#8A8A8A` | `#7D7D7D` | Edges of fields you type in |
| `--text` | `#171717` | `#F1F1F1` | Text and icons |
| `--muted` | `#5C5C5C` | `#A8A8A8` | Second line of text |
| `--bad` | `#B3261E` | `#FF8A7D` | Something failed, with words |
| `--live` | `#1F8A4C` | `#4CC27F` | The dot beside an agent with jobs running, with words |
| `--yellow` | `#FFBE00` | `#FFBE00` | Your move |
| `--note` | `#222` 86% | `#222` 86% | Behind the message bar and the small notes over a large picture, white text |
| `--on-yellow` | `#1A1400` | `#1A1400` | Text on yellow |
| `--stage` | `#1B1B1B` | `#0E0E0E` | Behind a picture in the large view, in both looks. Everything on it uses the dark values. |

**Dark mode** is its own set of values, not an inversion. Surfaces get lighter as they come closer. Shadows are stronger, and see-through surfaces get a light top edge so they still separate. It follows the Mac, and Settings can fix it to light or dark.

Text is at least 4.5 to 1 against what is behind it. Field edges and icons that carry meaning are at least 3 to 1.

## See-through surfaces

Transparency tells you something floats. If it does not float, it is solid.

| Surface | How |
|---|---|
| Top bar | No bar of its own and no line under it. On Create the picture's colors run up behind it to the top of the window, with no edge or shade between them. Elsewhere it is the page's own background. |
| On Create: the picture list, the tries, the prompt box, status and failure notes | `.glass.float` over the picture's own colors |
| In the large view: the row of actions and the box you write in | `.glass.float` over the dark stage |
| Menus and the dialogs: New job, Export, Settings | `.glass.float` over the screen |
| Board lanes, cards, workflows, the details panel | Solid, always |

Glass is `--glass` with a 28 px blur and 1.7 saturation, a 1 px `--glass-edge`, a light top edge and `--shadow`. Where there is a lot to read (menus, New job, notes over a picture, the prompt box while you type) it is `--glass-strong`.

**The room takes the picture's light.** On Create, a very soft, blurred copy of the picture fills the space behind it, at 14% in light and 55% in dark (`--ambient`). More than that turns the light room gray. In dark, a very bright picture is held at `--cap` (#5e5e5e) across the whole room, never in a band, so the top bar stays readable. It is the only colored background in the app, and it always comes from the user's own picture.

**Reduce Transparency** makes every surface solid and turns the room's color off. The Mac's web view does not pass this setting on, so the app asks the Mac and sets `data-solid`. **Increase Contrast** makes every line `--line-strong`.

## Type

The system font everywhere. It is a Mac app and should read like one.

| Role | Size and line | Weight |
|---|---|---|
| The question on an empty Create | 28 / 34 | 650 |
| Picture name in the large view, dialog title | 20 / 24 | 650 |
| Section heading | 15 / 21 | 600 |
| What you type in the prompt box | 15 / 22 | 400 |
| List title, lane heading, field label, card name | 13 / 18 | 600 |
| A long request, in the large view | 15 / 24 | 400 |
| Body, buttons | 13 / 18 | 400, buttons 500, yellow buttons 600 |
| Smallest allowed: counts, key hints | 12 / 16 | 400 to 600 |

Prices, counts and times use figures of equal width, so they do not jitter. Sentence case everywhere. No all-capitals labels, no wide letter spacing. Monospaced text only for the exact change made to an agent's settings file.

## Space and shape

- Steps: 4, 8, 12, 16, 24, 32. Screen padding 20, or 12 in a small window. Floating panels keep 12 from the edge and from each other.
- Corners: buttons and fields 7, small pictures 5 to 8, list rows 9, cards 10, lanes 12, floating things 14. A large picture has square corners, because it is the work.
- Shadows only on things that float.
- Smallest window 960 by 640. Under 1100 wide the side panels and lanes get narrower and the prompt box drops words from its buttons. All five lanes stay in view.
- The top bar is 52 px high and drags the window. It keeps 96 px at the left clear for the window buttons, which sit on the bar's middle line, and the large view keeps 88.

## Screens

**Top bar**, on every screen except the large view. Logo, Create, Board with the count of things waiting, Workflows. On the right: your agents, today's spending, Pause all, Settings.

- Agents opens a list with one line each: "2 jobs running", "1 waiting for you". Choosing one shows its jobs on the Board. The dot means something is being made now.
- Today opens the day's estimate against the limit, what you and your agents spent, what is at Google as a batch, and what approving everything that waits would add. At $0 the bar is empty.
- Paused or offline, a strip under the bar says so on every screen. When it is paused, Resume is in the strip.

**Create, before a picture.** "What do you want to make?", the prompt box, and a row of pictures from the Board to use as a reference. Your pictures are in the list on the left, with names.

**Create, with a picture.** The picture gets the room. Three panels float around it and never cover it.

- **Your pictures**, left. 248 px with names, grouped by day, or a 68 px strip of small pictures. It shows names while no picture is open and shrinks when one is, until the person chooses.
- **The tries**, right, 308 px (248 in a small window). The prompt, guardrails and references, then every try with what was asked, when, and what it cost, with notes in between. Add a note at the bottom, beside the total. It can be hidden, and then a button in the corner brings it back.
- **The prompt box**, bottom, at most 840 px. The words first, then the choices: change this try or edit the prompt, reference, guardrails, shape, size, model. The last row has the reason for the price, Now and Batch with both prices, Another try with its price, and Make it with its price. The room above it is measured, so a long prompt makes the picture smaller and does not cover it.
- After the first picture the box asks "What should change?", because that is nearly always the next step. Make it stays off until there are words. Another try sends the same words once more.
- While a try is being made, the last picture stays behind it, blurred, with "Making try 4" and what was asked. With no picture yet, an empty frame holds the shape. The next change can be typed, and sent once the picture is there.
- Download, Copy and Export lie on the picture, in its own top right corner. They are the only things that may cover it.
- A failure says what happened. The box keeps what was asked, still as a change to the same try, so Make it never sends something else. Edit it goes to the box. Try again, with its cost, is there only if the same words can work. When Google blocked the picture they have to change, so it is not.
- Stopped at a limit: a note says which one, with Go ahead and the cost.

**First launch.** One screen: what the app does, a field for the Google key, where the key is kept, and a link to get one.

**Board.** Five lanes, always in this order and always all in view: To do, Making, Needs you, Enlarging, Done. **A card is a job**, not a picture. A job stands in the lane of whatever needs a person first.

- Above the lanes: Everyone, You and each agent, to show only their jobs. Then batches with their sent and next check times (or Stopping, after Cancel batch), and New job.
- The widths are 200, 224, the rest, 200, 200. In a small window 132, 144, the rest, 132, 132, and cards in the narrow lanes drop their pictures.
- **Needs you** gets the most room. It has three groups, always in this order, and a filter when there is more than one: "Agents are asking", "Pictures to judge", "Stopped". Go through all opens everything that waits, in that order, in the large view.
- A request says who, how many pictures, the most it can cost, which limit it crosses, everything the agent wrote that would be sent (its prompt, change, ideas, reason, and any guardrails you did not set) and shows the pictures it is about. A long one is cut to two lines with "Read all of it". Then Decline, and Allow once with the most it can cost.
- One picture waiting: its name under the job's name, then Reject, and Approve with its price. More than one: a large picture and two small ones, and "Review 3 pictures", which opens them large.
- Stopped at a limit: the card says which one, with "Go ahead" and the cost. At a daily limit it also says that it goes on tomorrow. Only a person can press it.
- Something went wrong: the card says what, with Drop it and Try again and the cost. Pictures that may have been charged are never tried again together with ones that only failed; the card counts them apart. A picture Google blocked has Edit prompt, which opens it large with its prompt ready to change, and the new try stays in the job.
- "Export pictures" is in the menu of a job, for every picture in it that was not turned down.
- Cancel job, Delete job and deleting a workflow ask once more in the same menu, with one sentence on what is kept. Cancelled pictures can be brought back from the menu.
- Making shows the newest picture, what is being made, "5 of 12 made" with a bar, and the cost so far.
- Job names take up to two lines on a card, then an ellipsis. The full name shows on hover.
- Done is compact: a small picture, the name, what was saved, the cost.
- A To do card starts with its button or by dragging it to Making. That is the only drag between lanes, because every other lane reflects something that really happened.
- Before the first job, each lane says in one sentence what it is for.

**New job.** One picture on each line, a workflow with its steps in one sentence, a model, Now or Batch. Then the count, the cost, and the cost if everything is approved. Add to To do, or Start now.

**Large view.** Takes the whole window. The picture on a dark stage in both looks, then the actions, then a strip of small pictures of everything else you opened it with, each with a word on its state.

- The actions are the ones the owner asked for, in this order: Fix, Another try with its price, Back to the prompt, Back to the agent (when one started it), Note, Use as reference. Then a button for Show in Finder. Download, Copy and Export are in the bar at the top, before Zoom in and Hide details.
- **Clicking the picture** zooms in where you clicked, up to full size and at least twice as large as it fits. Clicking again goes back. Zoomed in, holding and moving the mouse moves the picture. **Clicking beside the picture** closes, and so do Escape and the X. With a text field open, clicking beside it does nothing, so no words are lost. The second half of a double click never counts.
- Details on the right, 340 px: name and state, prompt, guardrails, tries and notes, and History with costs, closed until asked for. They can be hidden. The decision stays, in a bar at the bottom.
- The decision is at the lower right with one sentence on what approving does and costs. After it, the next waiting thing opens. After the last one the view closes.
- An agent's request opens here too, with its whole text and pictures, until when it is open, and Decline and Allow once.

**Taking a picture out.** The same everywhere, and it never costs anything.

- **Download** saves the picture on screen to Downloads at once, as it was made, under its own name. **Copy** puts it on the clipboard. Nothing is ever written over: a second one gets a number.
- **Export** is a window, 560 wide, for several pictures or another file type. All are chosen at first, in three columns with a yellow check. Then the file type (As made, PNG, JPEG), one name with the resulting file names under it, and the folder. From a picture it holds that picture's tries, from a job the chosen try of each picture.
- **Right click** on any finished picture: Download, Copy, Export, then Use as reference, Open large, Show in Finder.
- **Drag** any finished picture out into Finder or another app, except while it is zoomed in. It goes as a copy, under its own name.
- Afterwards a glass bar with a check, 66 px from the top, says "Saved to Downloads" with Show in Finder, or "Picture copied".

**Workflows.** A list on the left. On the right the workflow is drawn in the same five lanes as the Board, one step in each, with its number, main settings and cost, so it is clear where a job will go. An empty lane has a dashed button to add its step. Under it one sentence adds up the cost, then the chosen step's settings, then the jobs on it now. Built-in ones are duplicated to be changed, so their settings are plain words, not fields.

**Settings.** A dialog over the screen you are on, 820 by 640 or as much as fits, never a screen of its own. The X, Escape, a click outside and Command comma close it, and you are where you were. A list on the left: General, Google, Agents, Limits, Notifications. The page's name and the X stay in place while the page scrolls. The name of each setting is on the left and the control on the right. About is the last part of General: version, Buy Me a Coffee and the fine print. Limits show what was spent today beside them. Connecting an agent shows the exact lines to be added and to which file, before anything is written.

## Motion

Motion shows where something came from or went. Leave it out everywhere else.

| Moment | What happens | Time |
|---|---|---|
| Open or close a picture | The picture itself grows into the large view, and shrinks back to its place | 260 ms |
| Show or hide a panel on Create | The picture grows or shrinks into the room it gets | 260 ms |
| Next or previous picture | Comes in 24 px from that side | 160 ms |
| A picture is ready | The blur clears and it fades in, in the space already held for it | 400 ms |
| The room changes light | The old color fades into the new | 500 ms |
| A job changes lane | The card glides there and the others close the gap, all in one step | 280 ms |
| The progress bar | Grows by one picture | 300 ms |
| Menu | Slides 6 px from its button, down or up, whichever has room | 160 ms |
| New job and Export windows | Rises 10 px while the screen dims | 200 ms |
| Message bar | Rises 8 px, or comes down 8 px at the top when a picture was saved or copied | 180 ms |
| Change screen | Fades. No sliding. | 120 ms |
| Hover, press | Color 130 to 150 ms. A held button goes to 97% size in 100 ms. | |
| Work happening now | The line around the hexagon, one turn in 1.5 seconds | loops |

- Arriving and moving use `--ease-out`, `cubic-bezier(.2, 0, 0, 1)`. Color uses `--ease`, `cubic-bezier(.4, 0, .2, 1)`.
- Only position, size by `transform`, opacity, color and that one blur are animated. Never width, height or margins.
- Pictures do nothing on hover. Their color is being judged.
- Moving around, closing and typing never wait for motion.
- **Reduce Motion:** everything goes straight to its end state and the hexagon holds still. The words beside it carry the meaning.

## Decisions are safe

Approving can spend money, so these rules are part of the design.

1. **One press decides one picture.** Holding a key does nothing more. The second half of a double click is ignored.
2. **Only what you can see.** In the large view a decision counts once that picture is on screen.
3. **No surprise targets.** After a click on the board, another decision waits until the pointer moves or 600 ms pass, because a new card may have slid under it.
4. **Undo is true.** Undo is offered for 6 seconds and the engine holds the next step for 8, so the button never lies.
5. **A changed price stops the press.** If approving an older try turns out to cost something else, nothing is approved until the new price has been shown and Approve is pressed again.
6. **What waits is not replaced.** Another try is off while a request waits at a limit.
7. **While paused**, decisions are kept and nothing is sent.
8. **When we do not know if Google charged**, we say so, and only a person can try again.

## Keys

| Key | Does |
|---|---|
| Command 1, 2, 3 | Create, Board, Workflows |
| Command comma | Open or close Settings |
| Command N, Shift Command N | New picture, new job |
| Return, Shift Return | In the prompt box: make it, new line |
| Command Return | Send a change or a note, start the job |
| Command Z | Undo the last decision. In a text field, typing only. |
| Arrows | Move between tries, or between pictures in the large view. Zoomed in, they move around the picture. |
| A, R, F, N | Approve, reject, change, add a note, in the large view |
| Z | Zoom in, or fit |
| V, held | The try before |
| Command S, C, E | Download, copy or export the picture on Create, in the large view or in its menu. Chosen text is copied before the picture. |
| Escape | Close Settings or another dialog, the menu, then the open field, then the large view |

Single letters do nothing while typing or with another key held, and Settings can turn them off.

## Accessibility

- Everything works from the keyboard. The large view and dialogs keep focus inside, and closing returns it to where it was. When a button goes away or turns off, focus moves to the nearest area around it that has `data-home`, which names what to focus there (`src/lib/ui/focus.ts`).
- The focus ring is 2 px with a 2 px gap in the text color, white on the dark stage. It shows once someone moves with Tab, or with arrows in a menu, and goes away at the next click. Text fields always show it.
- Buttons on cards say which picture they mean: "Approve BWO Nymph".
- The large view opens with focus on the name, which reads out its state and position.
- Messages are announced. Click areas are at least 28 px high, normally 32. The exceptions are the small remove buttons on references and guardrails, at 20.

## Words

- Say what happened, then what to do. "Google blocked this picture. Change the prompt to try again."
- The words are: picture, try (each picture made for one prompt, numbered), job, workflow, agent, batch, reference, guardrail. Not version, asset, run, pipeline or entity.
- Costs are estimates, so they say "about". Never promise speed.
- "Guardrails" comes with "Google may not always follow them."
- No exclamation marks, banana jokes, "magic", "AI-powered" or "oops". No em or en dashes.
- Icons are Lucide, 16 px, stroke 1.75, in the color of the words beside them, and only where they add something.

## What to avoid

Glass on things that do not float. Glow, neon, pink or purple. Blue-gray neutrals. Sparkle and wand icons. Colored tiles behind icons. Rows of three matching boxes. Status pills in five colors. Small capital labels. Confetti. Stock art in empty screens. A chat window as the main way in.

## Checking a change

1. Look at it at 1440 by 900 and 960 by 640, light and dark, at full size. `npm run dev` runs every screen on sample data. The Test data button at the top switches the state and the look.
2. Do the task with the keyboard only, in the built app. The Mac's web view treats Tab differently from Chrome.
3. Turn on Reduce Motion and Reduce Transparency and do it again.
4. Try 0, 1 and 200 pictures, tall pictures and very long names.
5. Read every word aloud once.
