# Releases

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

## Upgrading to 0.10.0

This release brings the core up to date and adds optional [Orca bots](https://github.com/Ellebam/slop-meister/blob/v0.10.0/docs/orca.md#bots). A dispatcher bot takes your orders for all agent work, and a manager bot runs the worker waves of a group of plots. Copy the templates in [examples/bots](https://github.com/Ellebam/slop-meister/blob/v0.10.0/examples/bots/dispatcher.md) into Orca's bot settings, and name the machine that runs them in the `bots` group of the [hosts file](https://github.com/Ellebam/slop-meister/blob/v0.10.0/docs/agent-hosts.md#the-hosts-file). The settings example matches the denies of `dist/claude/settings.json`, so add any further denies of your own. Workers accept a relay only from their own manager or from the fixed name `bot:Dispatcher`. The session manager role is removed. `--manager` no longer exists, and `--managed-by` takes an Orca bot as `bot:<name>`.

Sessions, and now the Codex diff check, ask first. A plot opts in to bypass mode with `target.unattended = true`, as [plot shape](https://github.com/Ellebam/slop-meister/blob/v0.10.0/docs/plot-shape.md) describes. Its sessions, except the standing dispatcher, proof sessions and weekly housekeeping, also get the standing Night mode grant, unless the plot declares `night_mode = "off"`. The launcher refuses a tool argument that chooses the permission mode, and a redispatch refuses a workspace whose unattended mode or standing grant now differs from its launch. The deny list now holds only the three secret classes and workflow denies such as `AskUserQuestion`. A production deploy, a delete, a security setting and terminal input reach the selected reviewer in an ask-first session, see [permissions](https://github.com/Ellebam/slop-meister/blob/v0.10.0/docs/permissions.md). `src/permissions.toml` is now the one source of command rules. The separate GitHub and native rule files are removed, so move your own edits of them into it. The operator's Home Assistant tap approves every service write in both modes, and Codex no longer sets its own approval for service actions.

Workspace removal no longer refuses untracked or ignored files. Uncommitted tracked changes still need `--force`, also when Git's assume-unchanged or skip-worktree flag hides them, and so does staged submodule work or a submodule commit or stash that no remote branch holds. Removal refuses a nested repository that names its own Git filter command, and the workspace itself only without `--force`. `spine-timing` links tickets only for the GitHub owner that `SLOPMEISTER_GITHUB_OWNER` names. The plot key `target.bloom` is removed, and a plot that declares it no longer loads. Bloom now publishes the pages of every plot on a machine with Grove settings, so run plots that must keep their pages local on a machine without them.

The `ship` skill is now called `deliver`, so call `/deliver` or `$deliver` where you called `ship`. Run `task home:diff`, then the common install command of the [home install guide](https://github.com/Ellebam/slop-meister/blob/v0.10.0/docs/home-install.md) with the optional entries your setup already uses added. Do not reuse the 0.9.0 entry list, because it names a retired vault module and lacks the new Claude wait hook module. Without entry names it also installs the optional jobs. Start fresh workers for the changed fixed instructions. The install keeps every existing Claude deny rule, so remove the retired Git staging and commit denies from `~/.claude/settings.json` yourself.

OpenCode users of 0.9.0 move the provider key out of `~/.zshenv`, because every Orca pane runs the startup files and passes their exports to every agent. Delete the export there, put the key's 1Password reference in `~/.config/slopmeister/opencode.env` as [OpenCode](https://github.com/Ellebam/slop-meister/blob/v0.10.0/docs/opencode.md) shows, then open fresh panes so none keeps the old value.

Tests cover both launch modes, the bot mail route, the stall notices and the bot settings example. Real Claude and Codex sessions on the new instructions and a real Orca bot were not checked on a clean machine. `task test:live`, the smoke with two real sessions, was not run.

## Upgrading to 0.9.0

The vault is now optional. Without `SLOPMEISTER_VAULT` and with nothing at `~/.slopmeister/vault`, a launch and the dispatcher start without a vault grant, and sessions work from their repository. The doctor reports `vault` as ok with no vault set up, unless vault history is set up or `--vault` names a folder. A `SLOPMEISTER_VAULT` that names a missing folder, or a link at the default place that points nowhere, still stops the launch with "vault not found".

Worker sessions now search only their own field, `knowledge/` and `_system/`, without retros, and read a note over 8 KB by section. The dispatcher, the weekly measurement and Slopmeister plot sessions still search the whole vault. Create `knowledge/` in your own vault, as in the [example vault](https://github.com/Ellebam/slop-meister/blob/v0.9.0/examples/vault/knowledge/_INDEX.md), and move reference that serves several fields there. The search fails while that folder is missing.

Run `task home:install -- .claude/CLAUDE.md .codex/AGENTS.md`, which writes the normal home locations. In a relocated `CLAUDE_CONFIG_DIR` or `CODEX_HOME`, link the rules file to the installed copy. Start fresh workers.

Tests cover launches with and without a vault. `task test:live`, the smoke with two real sessions, was not run.

## Older releases

The upgrade notes for 0.8.0, 0.7.0 and earlier are in [docs/releases.md at v0.8.0](https://github.com/Ellebam/slop-meister/blob/v0.8.0/docs/releases.md).

## Publishing

Write a section headed `## Upgrading to X.Y.Z` in this file. Open with the reader’s outcome, name the visible changes and finish with any action needed to upgrade. Aim for 150 words or fewer. The publisher uses the text up to the next level-two heading verbatim. Use links that work on the GitHub release page. A missing, repeated or empty section stops a new release before tag creation.

Set `project.version` in [pyproject.toml](../pyproject.toml) to the next `X.Y.Z` version. Run `uv lock` and include the lockfile update in the same commit. Use three nonnegative integers without leading zeroes or a prerelease suffix. Keep the version unchanged for commits that do not need a release. The first version is `0.1.0`.

The [check workflow](../.github/workflows/check.yml) publishes a normal GitHub release with the matching authored notes after a push to `main` passes lint, quality, portable tests and all four [host checks](../host/README.md#check-without-deployment). It creates `vX.Y.Z` at the exact commit those jobs tested. It does not publish a package or deploy services. Native and live workstation tests remain separate.

The workflow token is read-only by default. Only the release job gets `contents: write`. Pull requests cannot run that job. Publication runs one job at a time per repository and does not cancel an active publisher. The publisher checks the event, branch, checked-out commit and version before contacting GitHub. It never prints CLI response bodies or credentials.

Tags are permanent version identities. The publisher never moves or deletes one. An existing normal release is skipped when its named tag exists as a direct commit reference. The tag determines the commit, even when release metadata names a branch. A missing tag, draft, prerelease, annotated tag or mismatched tag name stops publication for inspection.

If a run creates the tag but fails before publishing, rerun the failed job from that workflow run. It reuses the tag only at the same tested commit. A manual `check` workflow dispatch on `main` also runs every gate before publication. If `main` has advanced past an unpublished tag, recover the original run instead of moving the tag. A failed GitHub request stops the job. Inspect the Actions log, restore access or service availability, then retry. GitHub can refuse an older commit when its workflow files differ from the current default branch. Keep the tag fixed and choose a new version on current `main` if that prevents recovery.

The [release tests](../tests/integration/release) run the publisher against a local GitHub CLI stand-in. They cover the exact release body, missing or empty notes, the first release, unchanged versions, interrupted publication, conflicting tags, invalid versions, event restrictions and API failures without remote writes.
