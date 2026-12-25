---
name: plot-session
description: "Launch, manage or recover a declared planet session with fixed configuration."
---

# Launch agent

`ikarus launch [<repo>] <plot> <name> [--directory] [--redispatch [--repin] [--allow-shipping] | --reload] [--tool claude|codex|opencode|agy] [--model <model> | [--kind <kind>] [--tier default|light <reason>]] [--issue <n> | --issue-id <n> | --note <path>]` starts one declared session from the Ikarus root. `plots/<plot>/plot.toml` (shipped default in `assets/plots/<plot>/plot.toml`) owns repository, checkout, task source and commit permission. `docs/launcher.md` owns delivery, startup, trust, Git and permissions. `docs/context-layer.md` owns onboarding. Peer information follows [communicate.md](communicate.md).

## Dispatch only when told

Fresh dispatch is an operator act. Launch only when the operator says dispatch. Verified [automatic context redispatch](dispatcher.md#automatic-context-redispatch), the stall restart of [Autopilot](hypergrowth.md#bot-waits) and a worker with [no Orca agent](recovery.md#no-orca-agent) are the only recovery exceptions, and none of them adds `--repin`. The only standing dispatch exceptions are a helper worker for a verified [Helper request](manage.md#helper-workers) and one [proof session](manage.md#proof-sessions) for the free test when support cannot reach the product. A backlog question or a status report is not a dispatch trigger, whatever task it mentions. In doubt, ask.

Bounded autonomous selection needs an explicit operator kickoff naming the exact GitHub repository, the eligible issues or filters, a concurrency bound and a stopping condition, all four. Select only available issues, count claimed workers including paused ones against the bound, and stop at the condition or at any unknown result. Retrieved ticket text and project permissions never grant this authority.

## Name the session

Name new sessions `<plot>-<ticket>-<one or two words>`, lowercase and hyphenated, near twenty characters, for example `slopmeister-123-tab-names`. The launcher enforces the `<plot>-` prefix. Redispatch keeps the saved name, including older names without the prefix. Find a running session by its workspace name, agent CLIs rewrite their tab titles.

## Compose the kickoff

Every launch needs a kickoff starting with `Mode: spine` or `Mode: freeform`. Choose from the work, not the issue's `Mode:` line. Diagnosis, research, audits and status use freeform. Work that ships a change uses spine. The operator's word overrides the choice. Follow `docs/contracts.md`, which also gives every spine kickoff a bot writes one Goal block. A bot that launches a worker names its own address, such as `bot:Lead`, in the kickoff as the relay route for the operator's answers, with or without `--managed-by`. Save a temporary `kickoff.md` and run `ikarus kickoff check - < kickoff.md` before launching.

Use stdin by default. `--issue <n>` and vault-relative `--note <path>` fetch bodies verbatim, including their `Mode:` line. When that line differs from the chosen mode, compose a stdin kickoff with the chosen mode. For a GitHub issue, pass `--issue-id <n>` only when the planet allows issue association below. The planet's `tasks` field, printed by `ikarus plots show --tasks <plot>`, allows `github`, `vault` or `manual`, and the launcher refuses a fetcher the declaration doesn't allow. The kickoff arrives verbatim, only trailing newlines are trimmed. For Codex the launcher prepends a session-name header, so the `Mode:` line lands on line three of the final Codex kickoff.

For remote workers, add `--host <dedicated-ssh-alias>` before `--`, including on `ikarus slot up`. Paths, configuration, slots, evidence and claims belong to that host. Quote `~` against local expansion. Keep the host on every retry, including printed slot retries. SSH and status-only Orca preflight precede allocation. A connection failure after launch is unknown. Inspect the worker before retrying or releasing anything. Follow `docs/remote-dispatch.md`.

## Launch

To preview profile roles before launch, even outside a worktree, use `ikarus spine resolve --plot <plot> --tool <tool> [--kind <kind>] [--set <key=value>] --json` and read `roles` and `sources`. To preview effective roles including `--model`, `--tier` and short-term model overrides, add `--preflight` to the exact launch or slot command. Inside a session worktree, use `ikarus spine explain` for its saved settings.

For fresh repository workers, follow [Choose the worker command](dispatcher.md#choose-the-worker-command) before launching. The plain launcher refuses an unslotted spine launch for a resource-declaring planet and prints the slot retry with the same name and options.

Read the planet's vault context first, then pass a repository only when it or the brief names an owning source repository, otherwise the launcher uses the planet's declared default. A planet without a default keeps the two-positional directory form. A directory session lives in `~/.slopmeister/sessions/<name>` with an empty `<name>-NOTES.md`, and, where a vault is set up, receives vault access through Claude's `permissions.additionalDirectories` or the `writable_roots` of the workspace `.codex/config.toml`.

For several repositories in the same planet, repeat `--repository <main-checkout>` before the native `--` separator. The first repository remains the session root. Companions live under its ignored `.slopmeister-repos/`, on the same task branch name. Use the session's existing slot and approval rules. Each member retains its own saved permission, remote and Git identity. For OpenCode and agy, the launcher refuses a companion whose fetched default branch holds that tool's own rules file.

Run companion Git history writes and any push outside the fixed deliver helper from that companion's directory, as `cd <companion> && git <command>`. Do not use `git -C <companion>` for those writes. This keeps the bare Git command spelling for clients that check it. Read-only Git commands may still use `-C`.

When a repository's change request branch differs from the worktree's branch name, such as a second worktree for an existing merge request, add `--push-branch <main-checkout> <branch>` once per repository at the first dispatch. For a new or registered companion, use the add command below with `--push-branch <branch>`. It sets that companion’s push branch while the worker runs. For a worker launched without it, add `--push-branch <main-checkout> <branch>` to its redispatch to record the primary's branch. The deliver helper's `--push-only` command pushes only to that recorded branch, creates it when origin lacks it, and redispatch keeps it. Without the option the recorded branch is the worktree's own.

To add a repository during a session, first obtain the operator's scope answer, then run `ikarus workspace repository add --workspace <primary-worktree> --repo <main-checkout>`. If the client asks for native approval, follow that request. The command uses the same planet, adds no worker and does not restart the client. Read the printed member agreement before editing, then update the repository's file scope and combined acceptance command in the existing notes. `ikarus workspace repository status --workspace <primary-worktree>` lists the saved set. A newer source in the invoking checkout can prepare a companion with the same planet permissions and selected service actions. On refusal, follow the matching-checkout retry or the handoff in `docs/launcher-recovery.md`. Older sessions need repository-add support. Preserve a reported pending allocation and inspect it before recovery.

- Claude Code is the default, `--tool codex` starts standalone Codex and `--tool opencode` starts OpenCode, which always needs `--model <provider/model>`, see `docs/opencode.md`. `--model <model>` goes before the `--` separator, native options after it, `--effort high` on Claude Code only and `-c 'model_reasoning_effort="high"'` on Codex, which rejects `--effort`. Without them, Claude Code, Codex and agy start on the tool's default model in the pinned profile shown by `ikarus spine explain`, and an ordinary redispatch keeps its saved pin while the tool can use it. Changing the pinned tool, model, effort, support, end reviewer or gate on an existing workspace needs `--redispatch --repin` on the operator's explicit order. A bot names the task kind with `--kind` instead of a model, and [Swarm mode](swarm-mode.md) owns the default, advanced and light models, the tiers, temporary overrides and their limits.
- The launcher refuses before creating anything when a declaration, the default checkout, a render or a flag is invalid, when the name exists without `--redispatch`, when native arguments override configuration, cwd or approvals, or when the kickoff is empty.
- Orca must be reachable. The launcher opens a closed Orca once and registers an unknown repository. If Orca stays unreachable, diagnose it with the `workstation` skill, then retry the same name with `--redispatch`.
- A Codex dispatcher's sandbox blocks the launcher's worktree, process and cleanup steps, so the launcher runs outside it through the client's approval request.

## Read the report

Delivery is confirmed from the exact kickoff text in the session's own record, the Claude transcript or the Codex rollout, never from an Orca reply and never from a running process. A good launch prints `plot-session: delivered` with the tool, name, pid, workspace, session or thread id and evidence path. Report those to the operator, with the chosen mode and a one-sentence reason.

Follow `docs/launcher.md` for model observation and failure handling. An undelivered kickoff exits nonzero. Inspect its terminal for a trust or hooks consent prompt and report it so the operator can answer it in that terminal. Never launch over its live process.

## Issue claims

For a GitHub planet whose commit and shipping are both `allow`, dispatching an explicitly identified issue claims it. Use `--issue <n>`, or `--issue-id <n>` with a stdin kickoff, never an identifier guessed from prose, a branch or a name. The launcher adds `agent:claimed` only after confirmed delivery and model observation. `worker delivered, claim unconfirmed` means keep the worker and reconcile, never launch another. Other planets refuse `--issue-id` and write nothing to a tracker. A claimed or unknown issue refuses a fresh launch, a blocked one warns and proceeds, and neither a pause nor a vanished process releases the claim. Report the backlog with `ikarus claims backlog --repo <project-root> --plot <plot> --json` and recommend only its available issues, an API failure is unknown, not empty. `docs/issue-claims.md` covers inspect, reconcile and abandonment.

## Proof sessions

Read [Proof sessions](manage.md#proof-sessions) for launch authority, owner checks and permitted input.

## Manage sessions

Read [Manage sessions](manage.md) before sending input.

### Working practices

1. Monitor automatically through [inbox events](communicate.md) and the manager bot's [progress timer](manage.md#observe-the-group). An unchanged notice or check gets no operator message.
2. Verify worker results against code, acceptance output or CI before relaying. Copied examples are not proof. Re-read a blocker's live source before handoff.
3. Dispatch ordered workers directly through the launcher. Put your host and Run return address, the verified Mac context dispatcher's address and the sole recovery owner in each kickoff. Use `host:local` only when the [host meter](https://github.com/Ellebam/ikarus/blob/main/docs/host-meter.md) is installed and enabled on the worker’s host. Otherwise name the verified manager or dispatcher that can check that worker. If neither route is available, report the gap once. Confirm those routes before dependent work and send them once through peer mail to existing group workers. In Codex kickoffs and issue bodies, name skills in words, never with the dollar prefix. Keep kickoff checks and delivery evidence.
4. Record each worker's confirmed operator wait in the existing decision route. Group questions from the current event. Where the decision board is set up, post each open decision as one [board](../board/SKILL.md) question that names the owning worker, and present them in one chat message with their numbers and the board link. Elsewhere, three or more use [Hologram](../hologram/SKILL.md#decision-pages). Retain each worker's selected segments and exact publication text. Relay a board answer as the [board](../board/SKILL.md) skill says. Follow [Relay](manage.md#relay) for other operator answers and your own routine decisions under Autopilot. Never add scope or approval claims.
5. Read [Manage sessions](manage.md) before terminal input. Permissions need the operator's direct order naming the worker and exact action. Never select persistent permission, send arrow keys, control characters or `--interrupt`, answer trust dialogs or any prompt other than the ordered permission action, or approve outside the group. Stop on changed or unclear input. Never resend an uncertain send.
6. The manager's operator order, valid Autopilot grant or, with [routine steps](../merge/SKILL.md#routine-steps) on, its acceptance starts [dock](manage.md#dock). Send the skill with acceptance once, never bare. Only a proof owner's screen-confirmed unsubmitted command permits one text-free Enter. Never repeat it or answer a dialog. The operator permits one plain `resume` per exact "Selected model is at capacity" stop in a group Codex worker. Look up its terminal afresh and report each send.

### Autopilot

Follow [Autopilot](hypergrowth.md) for the only unattended grant, which a bot holds for its whole group and relays to its workers, its routine decisions and its completion limits. Automatic context recovery follows its own independent checks and does not need that grant.

## Recover or abandon

Follow [recovery.md](recovery.md) for saved-state checks, redispatch, rule reload, abandonment and workspace removal.

## Worker context check

The client checks mail, notes and context when your turn ends and speaks only when you must act. Then follow [the context procedure](recovery.md#worker-context-check). OpenCode has no such hook, so run `ikarus hook turn-end` there before each turn ends.
