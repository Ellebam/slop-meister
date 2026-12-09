# Releases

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

## Upgrading to 0.8.0

The [decision board](https://github.com/Ellebam/slop-meister/blob/v0.8.0/docs/board.md) is a new optional part. It is one private page where you answer agent questions once, also from the phone. Where it is set up, sessions post each operator question there first and pick up the answer by its number. Without it, sessions ask as before.

To set it up, tell an agent in the checkout to onboard the decision board, or follow the Decision board section of the [workstation skill](https://github.com/Ellebam/slop-meister/blob/v0.8.0/src/skills/workstation/SKILL.md#decision-board). The new [hosts file](https://github.com/Ellebam/slop-meister/blob/v0.8.0/docs/agent-hosts.md#the-hosts-file) names the machine that runs it, and `task host:board:deploy` installs it there. The board is served on port 8445 of that machine's tailnet name through Tailscale Serve, as Grove uses 8443, and not as a Tailscale Service. Merge the port into your tailnet policy as the example shows.

Remote dispatch, Bloom and the board now share one check of the [SSH route](https://github.com/Ellebam/slop-meister/blob/v0.8.0/docs/remote-dispatch.md). It refuses the route when another account can write `~/.ssh/slopmeister-remote.conf` or a folder on the way to it, also through links. If a remote launch now stops with "unsafe SSH route", the message names the file or folder that another account can write. Check the owner of that path and remove the write permission of the group and others, for example with `chmod go-w <path>`. For the route itself that is `chmod 700 ~/.ssh` and `chmod 600 ~/.ssh/slopmeister-remote.conf`. The route file must now hold every setting itself. If the message says it must not include another file, copy the settings of the included file into it and remove the `Include` line.

The Home Assistant, Grove and board deployments now refuse any untracked file under `host/ansible`, also one Git ignores, because Ansible would load it. Keep host settings in the file that `HOST_SETTINGS` names.

Run `task home:install` for the changed global instructions and start fresh workers for the changed fixed instructions and the new `board` skill.

The automated checks drive the board, its page in headless Chrome, the deployment role and its doctor with synthetic state. The sign-in through a real tailnet, the device check with real node IDs and the notice through a paired Orca environment were not checked on real accounts. Check them with the test question at the end of onboarding. `task test:live`, the smoke with two real sessions, was not run for this release.

## Upgrading to 0.7.0

Follow one shop search task from setup to testing acceptance in the illustrated quick start and walkthrough.

Workers have their own Chrome profiles. The independent review checks the tested change before shipping. Managers receive notices about waiting permission dialogs, and memory guards protect the shared vault workflow. Optional weekly sessions recap work or prepare a dependency update.

Start a fresh worker to receive the fixed executable for preselected Jira and Confluence reads. Read the browser setup before your first sign-in. Run `task home:diff` to see which settings changed, install the common runtime entries together as described in the home-install guide and start a fresh worker. The optional schedules require macOS and your own configuration.

## Older releases

The upgrade notes for 0.6.0 and earlier are in [docs/releases.md at v0.6.0](https://github.com/Ellebam/slop-meister/blob/v0.6.0/docs/releases.md).

## Publishing

Write a section headed `## Upgrading to X.Y.Z` in this file. Open with the reader’s outcome, name the visible changes and finish with any action needed to upgrade. Aim for 150 words or fewer. The publisher uses the text up to the next level-two heading verbatim. Use links that work on the GitHub release page. A missing, repeated or empty section stops a new release before tag creation.

Set `project.version` in [pyproject.toml](../pyproject.toml) to the next `X.Y.Z` version. Run `uv lock` and include the lockfile update in the same commit. Use three nonnegative integers without leading zeroes or a prerelease suffix. Keep the version unchanged for commits that do not need a release. The first version is `0.1.0`.

The [check workflow](../.github/workflows/check.yml) publishes a normal GitHub release with the matching authored notes after a push to `main` passes lint, quality, portable tests and all four [host checks](../host/README.md#check-without-deployment). It creates `vX.Y.Z` at the exact commit those jobs tested. It does not publish a package or deploy services. Native and live workstation tests remain separate.

The workflow token is read-only by default. Only the release job gets `contents: write`. Pull requests cannot run that job. Publication runs one job at a time per repository and does not cancel an active publisher. The publisher checks the event, branch, checked-out commit and version before contacting GitHub. It never prints CLI response bodies or credentials.

Tags are permanent version identities. The publisher never moves or deletes one. An existing normal release is skipped when its named tag exists as a direct commit reference. The tag determines the commit, even when release metadata names a branch. A missing tag, draft, prerelease, annotated tag or mismatched tag name stops publication for inspection.

If a run creates the tag but fails before publishing, rerun the failed job from that workflow run. It reuses the tag only at the same tested commit. A manual `check` workflow dispatch on `main` also runs every gate before publication. If `main` has advanced past an unpublished tag, recover the original run instead of moving the tag. A failed GitHub request stops the job. Inspect the Actions log, restore access or service availability, then retry. GitHub can refuse an older commit when its workflow files differ from the current default branch. Keep the tag fixed and choose a new version on current `main` if that prevents recovery.

The [release tests](../tests/integration/release) run the publisher against a local GitHub CLI stand-in. They cover the exact release body, missing or empty notes, the first release, unchanged versions, interrupted publication, conflicting tags, invalid versions, event restrictions and API failures without remote writes.
