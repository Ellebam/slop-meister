# Releases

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

## Upgrading to 0.6.0

Start fresh workers for the changed fixed instructions. A session can now span several repositories of one plot, with one worktree per repository. Pass `--repository` at [launch](launcher.md#repositories) or add one later with `bin/slopmeister repository add`. Every planned task starts with a thin runnable path that is proved before later steps. A Night mode grant now lasts until the operator returns or revokes it.

Review the home install before you run it. `task home:diff` shows the pending changes and the central policy status and writes nothing. `task home:install` now adds the central denials and ask-first rules to the live `~/.claude/settings.json` and `~/.codex/rules/permissions.rules`. It keeps saved approvals, existing denials and soft-deny entries and makes private backups. It also switches off the private memory of both tools, so the vault stays the one memory. See [global agent configuration](architecture.md#global-agent-configuration).

Under the [permission contract](permissions.md), Claude now runs explicit `GET` API reads by rule and Codex keeps its prompt for them. Both tools run the Orca mailbox, terminal read and terminal list commands by rule. Merges, tracker and review posts, raw CI reruns and `op tier-two` still need the operator's order. Write API reads as `gh api --method GET` or `glab api --method GET`. An inner command of `op run` that starts with a denied prefix is refused. The new [ci-rerun](../src/skills/ci-rerun/SKILL.md) procedure retries initially failed jobs once for the task branch or its exact merge.

Remove the retired `slots.testers` key from local plot definitions. The independent check now uses the worker slot under a [check lease](slots.md#independent-checks). Update each slot setup command to implement the `stop`, `reset` and `ready` phases and to print the acknowledgement of each, or the check is refused. `task slot:down` no longer accepts `--self`. A worker ends itself only through harvest, whose `workspace-remove --self` call needs the harvest report on standard input. Directory sessions end the same way. See [slot release](slot-release.md) and [workspace removal](workspace-removal.md). Public cleanup still refuses unknown ignored work and uncommitted changes without `--force`.

Sessions compact earlier and receive their task notes again after each compaction. For Codex, add the notes hook to `~/.codex/hooks.json` once per machine and trust it with `/hooks`, as [global agent configuration](architecture.md#global-agent-configuration) describes. A worker asks for [automatic replacement](launcher-recovery.md) after three compactions, and its dispatcher or manager checks the request independently. `bin/slopmeister context-census` aggregates recorded context and usage. Orca reads the selected [Claude account](claude-accounts.md) at every launch. Jira moves match a transition name or a target status. Browser login works on a Linux desktop with no monitor. Harvest proposes ticket updates at handoff and sends only the approved ones.

The host checks use Node 24.22.1.

## Upgrading to 0.5.0

Start fresh workers for the changed fixed instructions. The independent diff check now runs the test guide in a clean copy. It replaces the separate tester command. Rinse replaces leak-check for outward drafts. Night mode requires an explicit bounded operator grant.

Selected Jira and Confluence reads run as one allowed command and return a private result-file path. Writes retain their exact-command native approval. The local Atlassian sandbox is removed. Before upgrading an existing sandbox installation, use its previous reviewed version to stop or remove its resources under an explicit operator order. The update does not delete containers, credentials or retained data.

Browser login now uses the operator’s Chrome through the Playwright Extension. Follow [browser setup and migration](browser-login.md). Existing task profiles are not adopted or deleted. The optional Linux certificate-import command is operator-only.

The retired slot `setup_files` and `disposable` declarations must be removed from local plot definitions. Setup commands remain supported. Public cleanup continues to protect unknown ignored work and uncommitted changes. Unfinished harvest keeps the workspace and claim. Vault notes are checked before editing and committed by name immediately after each edit.

The optional host layer pins Home Assistant 2026.10.2. Deploy the host services separately after reviewing their configuration.

## Upgrading to 0.4.0

Start fresh workers to receive the updated fixed configuration. Harvest replaces the finalize and close-out procedures and accepts an operator order in ordinary words. Sessions no longer create automatic retro records. Existing notes and explicit legacy-log commands remain available. Follow-up pull requests retain their predecessor link and retry safely. Managers can relay only the exact operator-ordered worker approval. Terminal sends require operator intent.

The `update-prs` skill and `slopmeister-vault retro-count` command are removed with no replacement.

Bloom creates one decision page for three or more open operator choices and verifies pages in an isolated headless browser. Authorized sign-ins can use an existing generated one-time code through the protected consumer. Task-owned loopback fixture factors remain separate from real account MFA. Keep codes and seeds out of output.

The [host boundaries](../host/README.md#public-host-boundaries) describe the minimal approval and page services. Deploy these services separately with a reviewed revision.

## Upgrading to 0.3.0

Update the Home Assistant approval route before upgrading workstation requesters. The requester now requires an explicit receipt from the server. Follow the [approval protocol and setup](1password-access.md) for the update order.

Existing workers retain their fixed configuration. Start a fresh workspace to receive the updated instructions, as described in [Updates](../README.md#updates-and-limits). Persistent browser authentication was optional in this version. See the current [browser migration](browser-login.md#upgrade-from-task-owned-profiles) before upgrading further. New [session retros](vault-version-control.md#session-retros-and-legacy-logs) use separate notes, while explicit legacy-log commands and public path overrides remain available. Existing logs are not migrated automatically.

## Publishing

Write a section headed `## Upgrading to X.Y.Z` in this file. Open with the reader’s outcome, name the visible changes and finish with any action needed to upgrade. Aim for 150 words or fewer. The publisher uses the text up to the next level-two heading verbatim. Use links that work on the GitHub release page. A missing, repeated or empty section stops a new release before tag creation.

Set `project.version` in [pyproject.toml](../pyproject.toml) to the next `X.Y.Z` version. Run `uv lock` and include the lockfile update in the same commit. Use three nonnegative integers without leading zeroes or a prerelease suffix. Keep the version unchanged for commits that do not need a release. The first version is `0.1.0`.

The [check workflow](../.github/workflows/check.yml) publishes a normal GitHub release with the matching authored notes after a push to `main` passes lint, quality, portable tests and all four [host checks](../host/README.md#check-without-deployment). It creates `vX.Y.Z` at the exact commit those jobs tested. It does not publish a package or deploy services. Native and live workstation tests remain separate.

The workflow token is read-only by default. Only the release job gets `contents: write`. Pull requests cannot run that job. Publication runs one job at a time per repository and does not cancel an active publisher. The publisher checks the event, branch, checked-out commit and version before contacting GitHub. It never prints CLI response bodies or credentials.

Tags are permanent version identities. The publisher never moves or deletes one. An existing normal release is skipped when its named tag exists as a direct commit reference. The tag determines the commit, even when release metadata names a branch. A missing tag, draft, prerelease, annotated tag or mismatched tag name stops publication for inspection.

If a run creates the tag but fails before publishing, rerun the failed job from that workflow run. It reuses the tag only at the same tested commit. A manual `check` workflow dispatch on `main` also runs every gate before publication. If `main` has advanced past an unpublished tag, recover the original run instead of moving the tag. A failed GitHub request stops the job. Inspect the Actions log, restore access or service availability, then retry. GitHub can refuse an older commit when its workflow files differ from the current default branch. Keep the tag fixed and choose a new version on current `main` if that prevents recovery.

The [release tests](../tests/integration/release) run the publisher against a local GitHub CLI stand-in. They cover the exact release body, missing or empty notes, the first release, unchanged versions, interrupted publication, conflicting tags, invalid versions, event restrictions and API failures without remote writes.
