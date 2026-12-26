# Star Map

Star Map is the live page of Ikarus. It shows your agents as a small space scene in the browser. Each agent is a light, and in the **Planet** view it circles its planet. Actions fly across the page as bright lights with a tail. Agents waiting for you glow. You also answer open questions from the remote [decision board](../../docs/board.md) there, on your phone or on your computer. The page itself still shows the name Ikarus.

In Decisions, your browser sends answers directly to the board. The page needs a browser with WebGL 2, and the Rust server embeds the page.

## Try the Rust viewer locally

To run a local viewer, build `cargo build --locked --bin ikarus` from the repository root. Start a shell with a disposable directory and run these commands.

```sh
export IKARUS_HOST=pine
export IKARUS_STATE_DIR="$(mktemp -d)"
export IKARUS_PUBLISH_DIR="$IKARUS_STATE_DIR"
target/debug/ikarus collect
target/debug/ikarus serve ikarus --port 0
```

Open the printed loopback address. Run `target/debug/ikarus collect --continuous` for updates. A missing Orca source gives a partial snapshot. Set `IKARUS_SLOPMEISTER` to the absolute path of the installed `slop` binary for progress and recent completions. For offline replay, `target/debug/ikarus collect --recording FILE` takes an absolute path to a JSON inventory with worktrees, runs, messages and optional bots and history. Use a disposable home with synthetic launcher and transcript files as in [the recorded test](../../fixtures/ikarus/collect.mjs). Replay refuses a send target and continuous mode.

For two machines, use `IKARUS_SEND_TARGET=user@host` with continuous collection, the existing sender identity and `IKARUS_KNOWN_HOSTS` pointing to the pinned host file. The forced command `ikarus receive DIRECTORY HOST` accepts `snapshot` or `snapshot-stream` from SSH. Give the viewer and receiver the same comma-separated `IKARUS_SENDERS`. The viewer listens on loopback port 8790 unless `--port` or `IKARUS_PORT` selects another port. Set `IKARUS_VIEWER_URL` on the receiver to its loopback HTTP address. Set `IKARUS_ORIGIN` for the private HTTPS site and `IKARUS_BOARD_ORIGIN` for Decisions. Change settings at startup without a rebuild.

When a sender supports reveal, open Agents, select a connected worker and choose **Open in Orca**. The viewer and receiver check the latest snapshot. The sender checks that the terminal is still connected before asking Orca to show it. A stale snapshot or a bot cannot trigger the switch.

To check a running Rust viewer, use the reviewed checkout that supplied its web files. Set `IKARUS_PORT` to the printed loopback port or set `IKARUS_ORIGIN` to the private HTTPS address. Run `node host/ikarus/manage.mjs doctor --embedded` from the repository root. Expect `Ikarus viewer health, runtime content and integrity match`. If it fails, check the address and build before switching viewers.

The viewer checks its embedded files at startup. The doctor compares the served page, scripts, styles and question renderer with your local files, including the compressed responses. The revision in `/api/version` is the first 40 hex digits of the content hash. It changes with the web files. Use the signed build record to verify the binary and Git commit. The older `doctor <commit>` command checks a Node service.

## How it fits together

The Star Map has three parts:

- A **collector** on each machine that runs agents. It reads the local Orca terminal list, the coordination runs, the bot list, the inbox and the native session files of the agents, then writes one small snapshot with only the facts that may leave the machine.
- A **receiver** on the viewer's machine. A second machine sends its snapshots there over SSH with a key that can do nothing else.
- A **viewer**, the web server that turns the snapshots into a live feed for the page. It listens on loopback, and Tailscale HTTPS (the private address that only your own devices can reach) puts it on port 8444.

With one machine, the collector and the viewer run side by side and nothing crosses the network. With two machines, the Linux host runs the viewer and the Mac runs a collector that sends to it. The Mac collector is the only remote sender, because a launchd template starts it at login.

See [the host guide](../README.md#the-star-map) for service boundaries and [agent hosts](../../docs/agent-hosts.md) for the machine list.

## The page

Drag an empty place to turn the scene, Shift-drag to move it and use the wheel or a pinch to zoom. A click or a tap on an object opens its card, and Escape or **Show all** takes you back. With **Auto** on, the camera frames the whole fleet and then rests until the scene changes. It goes back to the full view after ten seconds without input.

The map draws no agent names, not even for an agent you tap. Tap or click an agent to find its name on its card, or open the **Agents** panel that lists every agent. A waiting agent shows a mark on the map that says only what it needs, such as "approval" or "question". When many agents wait close together, some marks may not fit. Planets, computers, services, the Vault, the heart of the fleet and "You" keep their labels, and the **Labels** button switches these labels on and off while waiting marks stay. With **Labels** off, a planet, a computer or a service still shows its name while its card is open.

To follow one agent, open its card and choose **Focus**. Press its name at the bottom, touch the scene or press Escape to stop.

**Replay** shows the actions of the last 30 seconds again. Drag the slider or use the arrow keys. The states and counters stay live. Choose **Exit replay** or press Escape to return. The page saves nothing of it.

**Group** chooses how the scene is arranged:

- **Planet** arranges the Star Map in three rings with the heart of the fleet in the middle. The inner ring holds your own things, which are you, the Vault and your computers. The next ring holds the planets, which turn together slowly once in 12 minutes. The outer ring holds the outside services Claude, GPT, Gemini, GitHub and Web. It has no line. Only the planets turn. Each agent circles its planet on its own orbit, and a thin line shows that orbit. The session id picks that orbit, so the agent keeps its place after a reload. The clock sets the angle, so a reload or a second device shows the same picture. A bot that manages workers sits with them on their planet. A bot without workers and the dispatcher stay in the bot corner.
- **Machine** groups all agents round the computer they run on. Each computer stands large in the middle of its agents. The agents go round it slowly in one or more lanes. More agents need more lanes, so the size of the round shows how much runs on that computer. Agents of one planet stand together. The piece of the lane under them has the colour of their planet, and the planet name stands beside it. The map has five planet colours. With more than five planets, two can share a colour, and the name tells them apart. A thin line leads to the name of a planet whose agents all stand in an inner lane. A name without room is left out. Under the round stand the name of the computer, whether it is up, its CPU and memory use, and the signs of its own CI jobs. A computer that gives no answer says unknown. A computer without agents stays visible. The planets step back. You, the heart and the Vault stand in one row behind the computers, and the outside services stand around them. An agent without a tracked task has no progress bar in this view. The Labels button also hides the names of the planets.
- **Commander** draws the reporting chain as a tree, with you on top, the dispatcher below you, the manager bots in one row and the workers of each bot in a column under it. A worker without a manager reports to you. Below the tree, the floor repeats the order of the rings, from your own things through the planets to the outside services. Nothing turns there.

Tap a computer to open its card. The card shows whether the computer is up, its CPU and memory use, the agents that run there and, on the computer that runs your own CI, the jobs by result. Under the name of that computer, each CI job has a small sign for queued, running, passed or failed. Each sign has its own form so you can read it without colour. A GitHub event, such as a push or a finished CI run, flies as a light from GitHub to the agent it belongs to. Without a matching agent, it appears as a short note at GitHub.

Anything without fresh data appears as a dashed outline with the word unknown. It never looks healthy and never reads zero. A computer counts as fresh for 60 seconds. A service and the CI list count as fresh for 120 seconds. [Computers, CI and GitHub](../../docs/ikarus-live-data.md) describes the data format. With reduced motion, the planets stand still.

**Agents** lists every agent as text, with its state, its progress bar and its time in the current step, the agents that need you first. The bar of a ticket is the share of the steps finished on the way to acceptance. The bar of a freeform session is the ticked share of its checklist. It ends with **Done today**, the tasks finished since your local midnight. On a phone the panels open as bottom sheets you can drag up. The counters at the top show the agents that need you, the share of known work done, the agents working now and the open Decisions.

A bot shows its own image in a frame of its own colour, and every other agent shows the glyph of its tool. With reduced motion turned on in your system, nothing flies.

### Throw things

In the Planet view, pull or throw any planet, computer, agent, outside service, the Vault or You. Let go and its own centre catches it: an agent swings round its planet, everything else on its own orbit round the heart. It is back in its orbit after 7 to 9 seconds. The others leave their course a little and swing back. In the full view it stays inside the picture. Throw fast to send it farther, or catch it in flight. With reduced motion, it glides straight back. Pulling and throwing works only in the Planet view. In Machine and Commander, a pull turns the view instead.

A short pull makes only a small curve beside the thing's place. A farther throw swings all the way around the planet or the heart in the middle of the map. A thing in your hand falls back when you switch windows, even with the mouse button still down. **Show all** and the Home key also release it and bring back the whole view.

A planet takes its agents along. Pull the line of the inner ring to move You, the Vault and the computers together. On a phone, rest a finger on the line first.

The heart stays in the middle. Pull it or an empty place to turn the view. On a keyboard, focus the picture. M picks a thing, the arrow keys pull it, and Enter, Space or Escape lets go. The page saves nothing of it, and every thing comes home.

### Live and Demo

**Live** is the default. The badge next to the title reads Loading until a machine has sent, then Live. It turns amber with **Reconnecting** when the feed drops. It reads Paused when newer pages took every place, until you press a key or touch the page. The line under it shows how many machines send and how many actions arrive per minute. An event that arrives more than a minute late counts as history and does not fly.

**Demo** loads an invented fleet, so you can try the controls without any agents. Demo opens no feed and the page marks its data as invented.

The picture in the [project README](../../README.md) is a plain screenshot of this demo, with the scene turned a little by hand. To make it again, open `?demo` in a desktop window of 1920 x 1080 at scale 2, drag the scene until you like the angle and take a screenshot. The lights differ each time, so take several.

### What each state means

Each agent shows one state. Only a prompt, or a question from an agent that no manager in view looks after, calls you.

| Card word | What you see | What it means |
|---|---|---|
| `working` | Bright light, bolts and outward rings | Orca says that the agent is in a turn. This holds for bots too |
| `needs you · question`, `plan answer` or `acceptance` | Tremble, need colour, beacon | The agent asks you something or waits at a prompt, and no manager in view answers for it |
| `needs you · approval` | Tremble, red, beacon | A Claude Code permission prompt waits for you |
| `waits for manager` | Faint light | A worker asks its manager, and the manager answers |
| `disconnected`, `orphaned` | Faint light | The terminal is gone or left behind, and the agent leaves the counts |
| `stale · <last state>` | Its last picture | The machine sent nothing fresh, so the state is unknown |
| `idle` | Faint light | The agent does not work and asks nothing |

A fact that the feed does not carry reads `unknown`, never an invented value.

## Decisions

The **Decisions** chip counts the open questions on the remote decision board and opens them. You answer a question there, or remove it, and the page sends your answer straight to the board. No question text, token or answer goes through the server of the Star Map. The board knows you by your Tailscale connection and records whether you answered on the phone or on the computer.

Tap **Super cryptic** to send “Super cryptic, did not understand anything.” immediately. This sends only that note, even if you selected an option or wrote a draft. It approves no action. You cannot undo this reply. If it fails, reopen the question to see your draft and try again. For an ordinary answer, tap **Undo** or press **Z** during the five-second wait.

Swipe sideways on the question text to see the next or the previous question. On a computer, press the left or right arrow key while you work in Decisions. Both stop at the first and the last question. J, K and the two buttons go round. Your draft stays, and a flip never sends anything. Text fields, the number control and wide tables keep their own swipes and arrow keys.

Tap a screenshot above the question details to see it full size, with its position such as `2 of 4`. Swipe sideways or press the left or right arrow key to see the others. Tap again or press Escape to return. On a phone, the answer field moves above the keyboard as you type.

When the live feed reconnects to an updated server, the Star Map checks the release and reloads once. It waits while an answer is pending, while a failed send needs attention and for two seconds after you stop typing. It saves open drafts in this tab for the update and restores them when the board replies. If the tab cannot save them, the page stays open.

Decisions needs two settings that point at each other. `IKARUS_BOARD_ORIGIN` tells the page where the board is, and the board's `ikarus_origins` list names the addresses of the Star Map it accepts answers from. Without `IKARUS_BOARD_ORIGIN` the page shows no Decisions. When Decisions cannot reach the board, it says so, and chat is the way to answer. A local board on `127.0.0.1` has its own page. It feeds only a Star Map on the same machine that its `ikarus_origins` lists, because a hosted Star Map needs an HTTPS board. The [board answers](../../docs/board-answers.md) and [board data](../../docs/board-data.md) documents describe what the board accepts.

## Settings

The code names no machine, account or bot. Each process reads its names from the environment and stops at start when a value is missing or wrong. Set these values in the environment of the service that uses them.

| Setting | What it holds |
|---|---|
| `IKARUS_HOST` | This machine's name, a lowercase letter followed by up to 30 lowercase letters, digits or hyphens. Every process needs it |
| `IKARUS_SENDERS` | The machines that send to this viewer, separated by commas. Empty means this machine alone |
| `IKARUS_LABELS` | A JSON object from machine name to the label the page shows, such as `{"mac":"Mac"}` |
| `IKARUS_SEND_TARGET`, `IKARUS_SEND_HOST_KEY_ALIAS` | `user@host` and the known-hosts alias that make a collector send to a viewer. Without them the collector writes its snapshot on its own machine |
| `IKARUS_ORIGIN` | The viewer's own HTTPS address |
| `IKARUS_BOARD_ORIGIN` | The remote decision board's HTTPS address, for Decisions |
| `IKARUS_DISPATCHER` | The name of your dispatcher bot, if you have one |
| `IKARUS_COLOURS`, `IKARUS_OVERSEES` | Optional JSON objects, from bot name to colour index and from bot name to the planets it looks after |
| `IKARUS_PLANETS` | Optional JSON object mapping planet keys to display names (1 to 40 characters), such as `{"garden":"The Garden"}`. Display names replace matching planet and repository names and the planet prefix of a session. Open **Exact names** on the agent card or under **Done today** to copy the originals. Unlisted planets show their key. The service stops at start if two names are the same or differ only in capitals, or if a name is another listed planet's key. |
| `IKARUS_SLOPMEISTER` | The absolute path to `slop`, for the progress bars, Done today and the questions for one more review |

The viewer listens on loopback port 8790 unless `IKARUS_PORT` says otherwise.

## Where the facts come from

**Actions** come from the native session files of the sessions the launcher started. Each Claude Code tool call becomes a fixed kind: a command, a file read, a file edit, an external tool, a subagent or a model call. Codex records give commands, file changes, web use and model calls in the same kinds. Antigravity records, child sessions and reviewer processes can also supply actions. OpenCode sessions give none yet. A tool that fits no kind reads `tool`, and its name stays on the machine.

**State** comes from Orca, which reports each agent as working, waiting or done. The Rust collector sends it. The Node collector here does not, so with it no agent reads working. When a read of the agent list fails, the last list counts for up to 90 seconds. Whether an agent asks you something comes from the session file. A turn asks you when its last answer ends with a question mark or carries a plan or halt label. The collector keeps none of its text. A Claude Code permission prompt comes from the small signal file Ikarus writes while the prompt waits. A done session leaves the scene unless it asks you something or waits for a permission. It also stays while its question for one more review is open on the decision board. The Rust collector asks the board every 15 seconds, and only for sessions whose gates show a second review of one stage since the last delivery. It keeps only which sessions have such a question.

**Bots** come from `orca bot list` and `orca bot chats`. On the Mac, a bot's Orca avatar is shrunk to a small PNG.

**Progress** uses checklists, the gates in the launcher state and timing from the session records. The furthest step counts. The Rust collector runs `spine-timing --since` of the program in `IKARUS_SLOPMEISTER` with a UTC timestamp once a minute for the steps and the recent completions and joins them by session number. The Node collector here also runs its `spine-timing --live` for estimates. The command reads local session records so that removing a finished workspace leaves its times available. Only spine tasks count as finished tasks, freeform sessions do not. A task also stays uncounted when its launch session ended before the asked time and the session after it has no launch text. When a session file could not be read in time or at all, `--since` ends with an error and the page keeps its last good reading for five minutes. It hides names when private rules are missing or invalid. The Node collector caches typical durations in the owner-only file `progress-medians.json`. A freeform session can show a bar without a tracked ticket. The page shows no estimates.

**Token use** on an agent card adds up the counts that the agent's tool provides. For a worker, totals cover sessions in its worktree, including earlier runs. For a bot, they cover its latest session. The collector reads live activity first, so counts can take time to catch up. Missing counts stay off the card.

Whatever the collector cannot see stays unknown, such as the effect of a shell command or the target of an SSH command.

## What leaves a machine

Only fixed activity words, the state words and counts above, times, source references, reported outcomes and chosen session metadata leave a machine. A bot's image is the one picture that does.

Message bodies and subjects, terminal output, command arguments, file contents, diffs, private note names and web queries never leave. A vault read shows as a native event reference, never as a note path.

Every device that can reach the address of the Star Map can see this metadata. No extra account is needed, so keep the address on your own tailnet. The Star Map refuses Tailscale Funnel, the public kind of address.

## Safety and limits

The collectors run outside the web server, as the agent account. The Mac sends with its own SSH key, limited by `authorized_keys` to one forced command and one source address, and never falls back to another key or the SSH agent. The receiver cannot pick a destination or run its input. The viewer runs as its own unprivileged account with a read-only snapshot folder and a filesystem sandbox.

The browser side only serves GET routes, checks the Host and Origin headers, serves files from a fixed list, shows every name as text and sends a content security policy that allows connections only to the viewer and the board. Question text is shown as text or as Markdown with HTML escaped and links to http and https only.

Fixed limits keep one busy machine from starving another. A snapshot holds at most 1,000 events in 512 KiB, the viewer keeps three minutes of events per machine, and it cuts a stream that blocks for two seconds. It accepts 128 connections besides the open streams and works on 20 answers at a time. Further requests wait up to five seconds for their turn.

A paused collector keeps its place in each session file and sends the backlog later. A failed send tries the same snapshot again. When something is lost anyway, such as a replaced file, the page marks the gap.

The goal is that 95 percent of actions fly within five seconds. To measure it on a desktop, run `node host/ikarus/measure.mjs --local-feed --headed` from the repository root. It prints the median, the 95th percentile and the worst delay.

## Checks

```sh
task host:test
```

This checks the syntax of every `.mjs` file in `host/ikarus/`, verifies that the served files there match `assets/web/ikarus/` byte for byte, and runs the Rust tests, the Node tests and the browser tests in Chromium, on desktop and phone viewports. One test starts the real decision board from this checkout, answers a question on the Decisions page and reads the stored answer back. The [test guide](docs/test-guide.md) lists what each group of tests proves and the checks you run by hand.

Use the [deployment checks](docs/test-guide.md#checks-on-a-real-deployment) to verify a running host.
