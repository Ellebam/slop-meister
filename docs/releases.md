# Releases

## Upgrading to 1.0.0

Slopmeister now runs as a single Rust binary, `slop`. This release retires the public Python toolchain, including `bin/slopmeister` and `task tools`. To build from the reviewed `v1.0.0` checkout, run `cargo build --locked --release -p slop`. Check that `target/release/slop --version` prints `slop 1.0.0`.

Installed standing bots can use masked tier-one `op run` lookups and configured `slop action` reads from their registered homes in Claude, Codex, agy and OpenCode. These features default to off. In your private `~/.config/slop/config.toml`, set `onepassword = true` under `[features]` for [1Password](https://github.com/Ellebam/slop-meister/blob/v1.0.0/docs/1password-access.md) and add `service_actions = true` for [service reads](https://github.com/Ellebam/slop-meister/blob/v1.0.0/docs/service-actions.md). Writes and tier-two requests also need `home_assistant = true`, a worker and approval.

Sessions load shorter rules. `slop check` enforces [byte limits](https://github.com/Ellebam/slop-meister/blob/v1.0.0/docs/budgets.md) on instructions. Each worker keeps the delivery checks selected at launch. [Proof receipts](https://github.com/Ellebam/slop-meister/blob/v1.0.0/docs/testing-rust.md#prove-a-delivery) tie independent test results to the candidate under review. End reviews run alongside CI on the same commit. For live progress and time estimates in Ikarus, set `IKARUS_SLOPMEISTER` to the absolute path of the installed `slop` binary. The collector runs `slop spine-timing` to read current and past session times.

Follow the [build and verification guide](https://github.com/Ellebam/slop-meister/blob/v1.0.0/CONTRIBUTING.md#rust-candidate) to test a candidate. For pull requests from this repository, CI builds a static Linux x86-64 binary. In an isolated Linux environment, verify the reviewed test merge, then use the installer to check the digest and signed build attestation before switching. On an Apple silicon Mac, build the same revision locally. The Mac build has no workflow attestation.

For a first Rust install on Linux or Mac, select the binary before installing hooks. Use a verified Linux binary or your local release build. If either link path below is already in use, stop and check the existing installation before making changes.

1. Use the binary’s lowercase SHA-256 digest for `<digest>`. Copy the binary to `~/.local/share/slop/releases/<digest>/slop` in a new private directory and set its mode to `0755`.
2. In `~/.local/share/slop`, create a symbolic link named `current` pointing to `releases/<digest>`. Create `~/.local/bin` if needed and link `slop` there to `../share/slop/current/slop`. Put `~/.local/bin` first on `PATH` and confirm that `slop --version` prints `slop 1.0.0`.

On each workstation, run `slop render`, `slop render --check` and `task home:diff`. Follow [home install](https://github.com/Ellebam/slop-meister/blob/v1.0.0/docs/home-install.md) to install only the entries you reviewed. Run `slop install drift` and `slop doctor`. Preview retired wrappers with `slop install clean`. Start fresh sessions and leave running sessions on their pinned versions.

If you host the decision board, Grove or Ikarus, back up your data and configuration before switching services to `slop serve`. Follow the [Linux host guide](https://github.com/Ellebam/slop-meister/blob/v1.0.0/host/README.md) to test each service privately before restoring traffic. If a check fails, restore the previous verified release and its matching configuration.

## Upgrading to 0.17.0

This release focuses on macOS setup and upgrade fixes across home install, doctor checks, Codex plugin hooks, bot names and worker launches.

Named install groups replace the long entry list in [home install](https://github.com/Ellebam/slop-meister/blob/v0.17.0/docs/home-install.md). Run `task home:install -- core policy bots` for the common setup, and add `services` or `orca` when you use them. Repeat installs skip unchanged files without creating new backups, custom bots without job files stay untouched, and macOS `launchd` reloads wait for the old service to exit before calling `bootstrap`. Run `claude` once during fresh setup to finish its first-time prompts.

`bin/slopmeister workstation doctor` reads its tool list from `src/workstation-tools.toml`, separates optional tools from required ones, and reports dedicated `session-permissions` and `context-meter` rows. When a Codex plugin that you approved before changes, Slopmeister now approves its changed and new hooks again during `task home:install`, at Codex launches and in `host-meter`. Harmful code in an update to such a plugin would run without your review. Plugins you never approved and hooks you turned off stay untouched. See [Codex plugin hook warnings](https://github.com/Ellebam/slop-meister/blob/v0.17.0/docs/codex-plugin-hooks.md) for how to stop this for a plugin.

Bot helpers support display names with spaces and custom IDs. Slow worker starts accept `SLOPMEISTER_LAUNCH_WAIT_SECONDS` to raise the startup wait and `plot-session --confirm` to record a worker that finished starting after the launcher returned, see [launcher recovery](https://github.com/Ellebam/slop-meister/blob/v0.17.0/docs/launcher-recovery.md). Worker restarts clear stale terminals and recover missing listeners cleanly. `browser-login` keeps its own tab and handles JavaScript dialogs. Type checks now cover both Linux and macOS targets.

To update, pull `v0.17.0`, run `task tools`, review `task home:diff`, reinstall your chosen groups, run `bin/slopmeister workstation doctor` and start fresh sessions. Full permission stays off by default.

## Upgrading to 0.16.0

You can keep your Slopmeister clone in any folder. To update installed commands, open your main checkout and repeat the [home install](https://github.com/Ellebam/slop-meister/blob/v0.16.0/docs/home-install.md) for the entries you use. If you move the checkout later, run `task home:install -- .slopmeister/checkout` from the new folder.

If a slot release stops after removing `.slot.env` but leaves `.git`, rerun the logged `slot:down` command with the slot number and without `--force`. It checks that the saved slot belongs to the same workspace. Edited or staged files and active workers still stop removal.

In Ikarus Decisions, you can see your answer above the phone keyboard and tap a screenshot to enlarge it. Screenshots appear before the question details. When Ikarus reconnects after an update, it waits for a pause in typing and for pending answers to settle before it reloads. Your draft returns in the same tab.

Agent cards show token totals by tool when counts are available. Progress bars use checklists and timing from earlier sessions. The live view also shows activity from child sessions and reviewers.

If you run Ikarus, [update the viewer and collectors](https://github.com/Ellebam/slop-meister/blob/v0.16.0/host/README.md#ikarus) together. [Mac sender instructions](https://github.com/Ellebam/slop-meister/blob/v0.16.0/docs/agent-hosts.md#ikarus-on-one-machine-or-two) cover the separate Mac install. Full permission stays off by default.

## Upgrading to 0.15.0

This release fixes the restricted Claude review limitation in 0.14.0. The reviewer now gets the deny rules and classifier guidance from the checkout that runs the review. It keeps Claude’s built-in rules and skips home hooks. Full permission remains off by default.

Workers report browser startup errors, check for listeners that exited and keep track of work across compactions. [Automatic worker recovery](https://github.com/Ellebam/slop-meister/blob/v0.15.0/docs/host-meter.md) is optional. Only a named install enables or updates it. A full install leaves it off or on as you set it.

Review results keep file locations and limit repeated rounds. Board questions can carry up to four screenshots for compatible clients. Use `groom` for a whole-vault audit. Jira and Confluence permission checks now use the read entries. Writes still require approval.

Pull the release, run `task tools`, inspect `task home:diff` and [reinstall your chosen entries](https://github.com/Ellebam/slop-meister/blob/v0.15.0/docs/home-install.md). Start fresh sessions.

## Upgrading to 0.14.0

Onboarding sets up plots before bots, handles either order and flags missing jobs (#17). Installs preserve added bot instructions and custom Orca themes.

One optional answer gives Claude chats, bots and selected worker plots full permission (#18). It removes Claude’s built-in soft refusals. [Permissions and undo](https://github.com/Ellebam/slop-meister/blob/v0.14.0/docs/permissions.md) explain what still refuses.

The doctor reports linked data folders and profile repairs (#16). Browser starts keep separate tabs. Bots launch workers and watch saved rosters without shell expansion. Launches correct incompatible models. Workers can release claims and remove their inbox. Tests isolate accounts and handle slow starts. See [Codex hook warnings](https://github.com/Ellebam/slop-meister/blob/v0.14.0/docs/codex-plugin-hooks.md).

**Known limits.** Restricted Claude review keeps built-ins but ignores home denies. The marked `op` wrapper still refused value reads in tests. Theme tests used a simulated Mac.

To update, pull, run `task tools`, review `task home:diff`, [reinstall](https://github.com/Ellebam/slop-meister/blob/v0.14.0/docs/home-install.md) and start fresh sessions. Full permission defaults to off.

## Upgrading to 0.13.0

Onboarding now opens the first agent browser, so agents can use a browser before a task needs one. The [workstation skill](https://github.com/Ellebam/slop-meister/blob/v0.13.0/src/skills/workstation/SKILL.md#first-agent-browser) links the [browser step](https://github.com/Ellebam/slop-meister/blob/v0.13.0/docs/agent-hosts.md#open-the-first-agent-browser). It opens and closes one page in a separate Chrome profile and signs in to nothing.

The doctor's result `page-tool` is now `agent-browser`. It covers Google Chrome, the page tool and an agent profile. It stays `ok` while nobody set up the page tool or a profile. Once one of them exists, each missing part is a `problem` with its fix.

Run `task home:diff`, then the common install command of the [home install guide](https://github.com/Ellebam/slop-meister/blob/v0.13.0/docs/home-install.md), and run `bin/slopmeister workstation doctor`. Follow the browser step unless `agent-browser` says that a profile is ready.

## Upgrading to 0.12.0

This release adds Ikarus, a live page of your agent sessions, and moves the answering of remote board questions into it. It also adds a local decision board that needs no other machine.

[Ikarus](https://github.com/Ellebam/slop-meister/blob/v0.12.0/host/ikarus/README.md) shows each agent as a light in a small space scene. Its Decisions view lists the remote board's open questions, and you answer them there on your computer or phone. Ikarus runs on Linux. A second machine can send its sessions to it only when that machine is a Mac, see [agent hosts](https://github.com/Ellebam/slop-meister/blob/v0.12.0/docs/agent-hosts.md#ikarus-on-one-machine-or-two).

The local board runs on `127.0.0.1` with its own page. Start it with `task board:start`. Sessions use it when `~/.config/slopmeister/board.json` sets `"mode": "local"`, or when the hosts file names no `board` machine, see [decision board](https://github.com/Ellebam/slop-meister/blob/v0.12.0/docs/board.md#modes).

The remote board no longer serves an answer page. Its address shows only a pointer to Ikarus, and the form routes `/answer/<number>` and `/remove/<number>` are gone. Ikarus uses the [board data routes](https://github.com/Ellebam/slop-meister/blob/v0.12.0/docs/board-data.md), which accept only the Ikarus addresses the board's settings list. [Board answers](https://github.com/Ellebam/slop-meister/blob/v0.12.0/docs/board-answers.md) explains what a verified answer orders.

If you run a remote board from 0.11.0, upgrade in this order.

1. Add the group `ikarus` to the hosts file, add port 8444 to your tailnet policy as `host/tailnet-policy.example.json` shows, and deploy Ikarus as the [host guide](https://github.com/Ellebam/slop-meister/blob/v0.12.0/host/README.md#ikarus) describes.
2. Set `decision_board_ikarus_origin` to the HTTPS address of Ikarus and run `task host:board:deploy` again. Open questions and stored answers stay.
3. Run `task home:diff`, then the common install command of the [home install guide](https://github.com/Ellebam/slop-meister/blob/v0.12.0/docs/home-install.md), and start fresh workers.

Tests cover the local and remote board, the data routes, the Ikarus deploy refusals and the Ikarus page in Chromium, where one test answers a question against the real board.

A question was answered in Ikarus against a local board on one Linux machine, also while a Mac sent its sessions to that Ikarus over SSH. The Ikarus deploy to a real host and the Mac start at login were not checked. In `task test:live`, the smoke with two real sessions, the Claude session passed. The Codex session failed some runs on 0.11.0 and on this release alike, each time on a different part of the opening message format.

## Older releases

Find 0.11.0 and earlier in [the previous release notes](https://github.com/Ellebam/slop-meister/blob/v0.17.0/docs/releases.md#upgrading-to-0110).

## Publishing

The version comes from the workspace in [Cargo.toml](../Cargo.toml). Check the lockfile, release notes and the output of `cargo run --locked -p slop -- --version` together. The [candidate workflow](../.github/workflows/slop.yml) checks dependencies, builds the static Linux binary and verifies installation and digest refusals. Eligible pull requests produce a signed build attestation.

A merge does not create a tag or release. Follow the [candidate verification procedure](../CONTRIBUTING.md#rust-candidate) and obtain explicit release authorization before publishing. The upgrade instructions above describe their named versions only.
