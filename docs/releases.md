# Releases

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

## Upgrading to 0.11.0

This release adds Hypergrowth, Swarm mode, the council and the Antigravity CLI (agy) as an optional third tool, and renders the Orca bot homes.

Night mode is retired. A plot that still sets `target.night_mode` or `target.cheap_tier` no longer loads, and the message names the replacement. A bot holds the [Hypergrowth](https://github.com/Ellebam/slop-meister/blob/v0.11.0/src/skills/plot-session/hypergrowth.md) grant, and the plot key `[hypergrowth] acceptance` sets when it accepts work. [Swarm mode](https://github.com/Ellebam/slop-meister/blob/v0.11.0/src/skills/plot-session/swarm-mode.md) uses a light model tier only where a plot sets `target.light_tier = "on"`. The [council](https://github.com/Ellebam/slop-meister/blob/v0.11.0/src/skills/council/SKILL.md) grades one subject with each tool's default model.

The bot examples moved from `examples/bots/` to job files in `plots/home/orca/bots/`, and render writes each bot's `SOUL.md` and settings, see [Orca bots](https://github.com/Ellebam/slop-meister/blob/v0.11.0/docs/orca.md#bots). [agy](https://github.com/Ellebam/slop-meister/blob/v0.11.0/docs/agy.md) runs as a worker only in a plot with `target.unattended = true`. As reviewer or council member it runs read-only in every plot and never spends paid AI credits.

`bin/slopmeister quality` now also checks each commit since `origin/main`, the branch name and, with `--pr-text`, the pull request text. The vault adds [`adopt`](https://github.com/Ellebam/slop-meister/blob/v0.11.0/docs/vault-version-control.md) for notes another host changed.

Run `task home:diff`, then the common install command of the [home install guide](https://github.com/Ellebam/slop-meister/blob/v0.11.0/docs/home-install.md), and start fresh workers.

Tests cover the agy launch refusals and its guard, the rendered bot homes, the council members and the branch range check. The bot mail route between two machines was checked. A real agy worker and a real Orca bot on a clean machine were not checked. `task test:live`, the smoke with two real sessions, passed for this release.

## Older releases

Find 0.10.0 and earlier in [the previous release notes](https://github.com/Ellebam/slop-meister/blob/v0.14.0/docs/releases.md#upgrading-to-0100).

## Publishing

Write a section headed `## Upgrading to X.Y.Z` in this file. Open with the reader’s outcome, name the visible changes and finish with any action needed to upgrade. Aim for 150 words or fewer. The publisher uses the text up to the next level-two heading verbatim. Use links that work on the GitHub release page. A missing, repeated or empty section stops a new release before tag creation.

Set `project.version` in [pyproject.toml](../pyproject.toml) to the next `X.Y.Z` version. Run `uv lock` and include the lockfile update in the same commit. Use three nonnegative integers without leading zeroes or a prerelease suffix. Keep the version unchanged for commits that do not need a release. The first version is `0.1.0`.

The [check workflow](../.github/workflows/check.yml) publishes a normal GitHub release with the matching authored notes after a push to `main` passes lint, quality, portable tests and all four [host checks](../host/README.md#check-without-deployment). It creates `vX.Y.Z` at the exact commit those jobs tested. It does not publish a package or deploy services. Native and live workstation tests remain separate.

The workflow token is read-only by default. Only the release job gets `contents: write`. Pull requests cannot run that job. Publication runs one job at a time per repository and does not cancel an active publisher. The publisher checks the event, branch, checked-out commit and version before contacting GitHub. It never prints CLI response bodies or credentials.

Tags are permanent version identities. The publisher never moves or deletes one. An existing normal release is skipped when its named tag exists as a direct commit reference. The tag determines the commit, even when release metadata names a branch. A missing tag, draft, prerelease, annotated tag or mismatched tag name stops publication for inspection.

If a run creates the tag but fails before publishing, rerun the failed job from that workflow run. It reuses the tag only at the same tested commit. A manual `check` workflow dispatch on `main` also runs every gate before publication. If `main` has advanced past an unpublished tag, recover the original run instead of moving the tag. A failed GitHub request stops the job. Inspect the Actions log, restore access or service availability, then retry. GitHub can refuse an older commit when its workflow files differ from the current default branch. Keep the tag fixed and choose a new version on current `main` if that prevents recovery.

The [release tests](../tests/integration/release) run the publisher against a local GitHub CLI stand-in. They cover the exact release body, missing or empty notes, the first release, unchanged versions, interrupted publication, conflicting tags, invalid versions, event restrictions and API failures without remote writes.
