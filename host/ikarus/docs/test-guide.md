# Test guide for the Star Map

These scenarios show that the Star Map draws real agent work without leaking private data, without slowing the agents down and without losing actions after a pause. Scenarios that open the page check the picture and the feed in Live mode. Demo shows invented data and proves only its own button.

## Set up a fresh checkout

Follow the [contributor setup](../../../CONTRIBUTING.md#set-up) for Node, Task and Rust. Then, from the repository root:

```sh
npm --prefix host ci --ignore-scripts
(cd host && npx --no-install playwright install chromium)
```

Use Cargo with the Rust toolchain pinned at the repository root. The browser suite builds `slop` and opens its embedded pages.

Each browser scenario starts its own server on a free loopback port and closes it again. None of them reads Orca, real session files, credentials or an outside service. When Chromium is missing system libraries, that is a setup problem to fix, not a scenario to skip. Run the scenarios on Linux, as CI does.

## Scenarios

### Embedded viewer, collection and receiver

```sh
cargo test --locked -p slop --test ikarus
node --test host/ikarus/browser.test.mjs
```

The tests replay a synthetic inventory with Rust timing data, compare the snapshot with the Node projection and send two snapshots over one connection. In Chromium, open Agents, select the garden worker and choose Open in Orca. The test sender confirms the exact handle. An old file, a bot, a removed sender and a request from another origin must fail. On a paired Mac, also verify that the real Orca window selects the connected test terminal and stays put after it disconnects.

### Source privacy: only allowed facts leave the machine

```sh
node --test host/ikarus/child-procs.test.mjs host/ikarus/native-children.test.mjs host/ikarus/token-use.test.mjs host/ikarus/progress-cache.test.mjs host/ikarus/progress-history.test.mjs
node --test host/ikarus/activity.test.mjs host/ikarus/native-reader.test.mjs host/ikarus/facts.test.mjs host/ikarus/progress.test.mjs host/ikarus/history.test.mjs host/ikarus/snapshot.test.mjs host/ikarus/stream-sender.test.mjs host/ikarus/source.test.mjs host/ikarus/stream.test.mjs host/ikarus/hosting.test.mjs host/ikarus/metadata.test.mjs
```

Expect every case to pass with none skipped. A synthetic command reaches the real state endpoint with its source id, actor, machine and status, while its private command and output text is absent. Child actions carry no arguments. Repeated usage records count once, and an unavailable source adds no made-up total. Vault and web records lose their note paths, diffs and queries. The reader keeps a half-written line for later, skips an oversized record and sends the backlog after a pause.

### Continuous delivery: slow collection and failed sends lose nothing

```sh
node --test host/ikarus/collector-lanes.test.mjs host/ikarus/stale-feed.test.mjs host/ikarus/world.test.mjs host/ikarus/world-format.test.mjs host/ikarus/bars.test.mjs host/ikarus/live-counts.test.mjs
```

Expect every case to pass. A slow collection finishes before the receiver sees any input. A failed send leaves the saved place in each file unchanged and retries the same snapshot. A machine that stops sending turns stale instead of showing old work as current.

### Browser: a live snapshot becomes flights, an Agents row and a card

```sh
node --test host/ikarus/token-card.test.mjs host/ikarus/browser.test.mjs host/ikarus/browser-controls.test.mjs host/ikarus/chrome-ui.test.mjs host/ikarus/ui-state-unit.test.mjs host/ikarus/ui-state.test.mjs host/ikarus/polish-ui.test.mjs host/ikarus/config-page.test.mjs host/ikarus/mobile-links.test.mjs host/ikarus/needs.test.mjs host/ikarus/settings.test.mjs host/ikarus/macs.test.mjs host/ikarus/show-card.test.mjs host/ikarus/phone-page.test.mjs
```

Expect every case to pass on desktop (1440 by 900 and 1280 by 800), phone (393 by 852 and 390 by 844), landscape phone and tall desktop viewports. The synthetic snapshots go through the real store, server and stream. The page reads `Live` with `2 of 3 hosts`, flies one light per event and opens the matching card from the Agents panel. On a worker card, the total matches the counts by tool. A card without counts omits the section. The page still starts when `/api/config` is slow. On a phone the scene draws again after the browser took its graphics context, and a page that was away refreshes by itself.

### Loading: many connections and a missing script

```sh
cargo test --locked -p slop --test ikarus many_connections
node --test host/ikarus/load-page.test.mjs
```

Expect every case to pass. The first file tests the real server. It opens 62 connections, then sends a request on each, and gets 62 complete answers. Two pages load completely with ten page streams and four sender streams open. Clients sending nothing delay nobody and lose their place after five seconds. Connections above the limit of 128 close at once. An answer above the limit of 20 waits at most five seconds. The second file opens the real page in Chromium at 390 and 1440 pixels wide, holding back one script. After ten seconds the page says it could not load completely. Choosing Try again loads it. To check by hand, block `app.mjs` in the network tools of the browser and reload.

### Agents keep their places in Orbit and Commander

```sh
node --test host/ikarus/orbit.test.mjs host/ikarus/orbit-bots.test.mjs host/ikarus/boss.test.mjs host/ikarus/orbit-page.test.mjs host/ikarus/routes.test.mjs
```

Expect every case to pass. Each agent keeps its orbit after a reload. In Commander, you stand over the dispatcher, the bots stand in one row sorted by name and each worker hangs in the column of its bot. A crew of nine wraps into two columns. A worker without a manager stands beside the dispatcher. When the view changes, each agent that glides takes 0.7 to 1 second, some after a short wait. Between Planet and Commander, every planet, computer and service travels in sight, and nothing fades out or passes through the heart of the fleet.

### Rings: computers, CI and outside services

```sh
node --test host/ikarus/rings.test.mjs host/ikarus/rings-page.test.mjs
```

Expect every case to pass. The first file calculates the places without a browser for fleets from zero to 12 planets. Every object stays on its ring at every window shape, and the planets turn once in 12 minutes. In Commander, no outside service stands on the Vault, a computer or a planet. The second file opens the page in Chromium. Demo runs at six window sizes from 390 by 844 to 1920 by 1080 and follows a whole turn. Every object stays in the window and the camera stays still. In Live, the test taps three computers. It taps one with numbers, the one that runs CI and one without data that must read unknown. With reduced motion, the planets stand still. When the data gets 70 seconds old, the computers turn into dashed outlines although the server sends nothing new.

To check by hand, open the page on a computer and on a phone. Resize the window or turn the phone. The rings glide to the new form in about a second. Tap a computer and compare its CPU and memory with the computer itself. Stop its collector and expect unknown within about a minute.

### Machine: agents round their computer

```sh
node --test host/ikarus/machine-view.test.mjs host/ikarus/machine-page.test.mjs
```

Expect every case to pass. The first file calculates the places without a browser for one, two, three and five computers in every window shape. No two rounds meet, and all computers fit a phone. Agents take calm ways between the three views, also when the view changes again on the way. The second file opens the real page with more than thirty invented agents on one, two and five computers at 390 and 1440 pixels. No name and no mark covers an agent. A computer without agents and one without an answer stay visible. It also checks the button, the saved choice after a reload, the Agents list grouped by computer, Demo, Replay, reduced motion, a round where all agents wait, a reload with Auto off and a turned phone.

### Flying lights: strong at every size

```sh
node --test host/ikarus/lights-page.test.mjs
```

Expect every case to pass. The test opens the real page with 36 invented agents on nine planets. It runs at 390 pixels wide with screen density 2 and 1, and at 1440 pixels. It draws each flying light alone, reading pixels at normal camera distance and 2.5 times as far. Cases cover model requests, file changes, commands, web work, messages and answers. A case fails if a head or tail is thinner than its minimum page pixel width. It also fails if a tail loses legend colour where several lights share a path or cross. By hand, open the page, press Demo and zoom out. Lights keep bright heads and visible tails, with names readable in front.

### Labels and camera: waiting marks first, calm camera

```sh
node --test host/ikarus/labels.test.mjs host/ikarus/pick.test.mjs host/ikarus/board-page.test.mjs host/ikarus/camera-page.test.mjs host/ikarus/mobile-labels.test.mjs host/ikarus/panel-recenter.test.mjs host/ikarus/layout-panel.test.mjs
```

Expect every case to pass. The first test file draws 36 agents on a phone and on a wide window and fails if any agent name appears on the map. In the Planet view, the marks of waiting agents get their place before planet labels. Labels never cover each other and keep clear of agents, computers and planets while there is room. In a full picture, a mark may cover other agents or a planet, but it never covers the block of a computer or a service. On a 390 by 844 phone viewport, the Agents panel keeps its scroll place after a card closes. A panel that opens or closes moves only the camera, and the user's view stays until Auto takes it back.

### Decisions: you answer the board inside the Star Map

```sh
node --test host/ikarus/decisions-reload.test.mjs host/ikarus/decisions-release.test.mjs host/ikarus/decisions-page.test.mjs host/ikarus/decisions-answers.test.mjs host/ikarus/decisions-rules.test.mjs host/ikarus/decisions-flip.test.mjs
CI=true node --test host/ikarus/decisions-real-board.test.mjs
```

Expect every case to pass. The first command uses invented questions and a stand-in board on a second loopback address. The viewer names the board only in `/api/config` and in its content security policy, and refuses every POST with 405. Each answer type sends the board's form fields on a desktop and a phone viewport, and a `<script>` tag in a question shows as text. A second press after a send answers nothing. A simulated phone keyboard leaves the answer visible. Screenshots appear above the details, and a release change restores the draft without submitting it.

At 390 by 844 with touch and at 1440 by 900, try both light and dark browser settings. Select an option, type a note and press **Super cryptic** twice. Only the fixed reply may leave. Interrupt the first request and reopen the question. Check that the draft and selection remain, then retry. An approval question must receive no action. While a quick reply is pending, Z can still undo a separate held answer and an update must wait.

With three questions, two of them with a draft and one with four screenshots, swipe sideways at phone size and press the left and right arrow keys at desktop size. Expect the questions and the enlarged screenshots to stop at both ends, the drafts to stay and the board to receive no answer. Scroll, move the slider, scroll a wide table and move the cursor in the note. None of them may change the question. Turn on reduced motion and expect no sliding.

The second command starts the real decision board from this checkout with disposable state. Check that pickup after **Super cryptic** returns the fixed note with both `choice` and `option` null. The local board serves both screenshots and clears them after the answer. Expect the line `the board stored all types (mac and phone), removed Q9, and refused non-operators`.

The OpenDIL test starts a disposable Rust board. Check that the local page shows the rating question and decodes its private PNG at desktop and phone widths. Set 7, press Send and expect the owner to pick up 7 once. In Decisions, press Undo after Send. The board must still show an open question and the draft and slider must both show 7. Move the slider to 8 and back to 7. Press the title to unlock Send and send again. Hologram uses the same document in Holodeck without a board request. Run `cargo test --locked -p slop --test serve` for invalid documents and pickup through the Rust client.

### Bot images and colours

```sh
node --test host/ikarus/icon.test.mjs host/ikarus/frames.test.mjs
```

Expect every case to pass and one line `frames: <n> ms per frame for eight bots with two rings each`. The time is only reported, so no case fails on it. A missing, linked, oversized or non-PNG image means no image. The viewer serves a bot's image at `/api/icon?id=…` and keeps the bytes out of `/api/state`. Bots in `IKARUS_COLOURS` get their own colour, and other bots take the spare colours.

### Operations: release integrity and limited rights

```sh
node --test host/ikarus/manage.test.mjs
cargo test --locked -p slop --test ikarus
```

Expect every case to pass. Follow the [local viewer check](../README.md#try-the-rust-viewer-locally) with the matching checkout. The embedded doctor must also reject a proxy that serves a changed script, plain or compressed, with a matching version report. The browser retries failed checks and reloads once after a verified change. The Node release check still refuses a changed file. The receiver checks the sender and refuses stale or unauthorized requests.

### The whole host gate

```sh
task host:test
task check
```

Expect both to pass. `task host:test` checks the syntax of every `.mjs` file in `host/ikarus/` and runs every test of it, so it covers the scenarios above in one go.

## Checks on a real deployment

These need a deployed host and a real phone, so the tests above cannot prove them:

- Compare the running binary with the verified release and inspect the viewer and collector service status.
- Open the page on a real phone with at least a dozen agents. The map draws no agent names, even when you tap an agent, and every waiting agent shows a mark that says only what it needs. Tap an agent to find its name on its card, and check that the Agents panel lists every agent and drags smoothly.
- With a Mac collector, read `/api/state` and confirm each machine names the released revision and sends events younger than one minute.
- With a remote board, answer one test question in Decisions on the phone and one on the computer, then read both with the board's pickup command.
- Run `node host/ikarus/measure.mjs --local-feed --headed` on a desktop and note the median and worst delay.
