# Antigravity CLI (`agy`)

The Antigravity CLI (`agy`) is Slopmeister's third supported tool, running Google's Gemini models alongside Claude Code and Codex. You can use `agy` as an interactive worker, a guided reviewer, a council member, or an Orca chat/bot backend. Workstation preflight keeps `agy` optional so machines without it stay healthy.

[Overview](../README.md) · [All documentation](README.md) · [agy permission rules](agy-rules.md)

## At a glance: what works and real limits

| Area | Supported on this branch | Real limit to know |
|---|---|---|
| **Worker** | Yes, via `task plot-session -- ... --tool agy` | Only with full permission (the default, no interactive approval menu). Supports plot `service_actions` (reads and native writes, with Home Assistant approval as the decisive write gate). Agreements over 24,000 bytes split into a continuation file, and agreements over 36,000 bytes are refused. |
| **Reviewer** | Yes, plan and diff review | By default `agy` supports only `agy` workers, where it checks the plan and tests the change. Every other `agy` review runs **on request**. The final review of an `agy` worker goes to Claude by default. Codex reviews Claude workers and Claude reviews Codex workers. Full permission permits commands and builds. The prompt asks the reviewer not to edit, and only an explicit ask-first selection enforces it with plan mode and the sandbox. Claude Code or Codex owns the step-6 test guide. |
| **Council** | Yes, third member in every plot | Uses the default `agy` model read-only on plan quota. |
| **Orca chat & bots** | Yes (`agy acp`) | Reads global `~/.gemini/AGENTS.md` + `settings.json` + `slopmeister-guard` hook. The `slopmeister-turn-end` hook stays silent there. No per-workspace grants. Terminal send/close allowed only inside `~/.orca/bots/`. |
| **Model tiers** | `default` and `advanced` (in [`spine.toml`](../assets/spine.toml)) | No `light` model (`--tier light` is refused, and light task kinds fall back to `default` with a notice). |
| **Recovery** | `--redispatch`, `--abandon`, compaction counting, occupant census | `--redispatch` starts a fresh conversation (the running turn is lost and notes carry work forward). Refuses proof sessions and weekly sessions. |
| **Billing safety** | Plan quota only (5-hour and weekly limits via `/usage`) | Refuses to start if `useG1Credits` is on. It does not check the [other settings that can cost money](#settings-that-can-cost-money). |

## Setup

Slopmeister never installs `agy` and never reads its credentials:

1. Install `agy` into `~/.local/bin` using Google's installer.
2. Run `agy` once in a terminal and sign in with your Google account through its browser sign-in. Your subscription stays under your account.
3. Run `agy models` to verify available models (for example `gemini-4-neon-high`). Update later with `agy update`.

`agy` stores its login in the system keyring. On Linux this requires `libsecret-tools` and a running `gnome-keyring` on your user bus. After a reboot the keyring stays locked until you sign in once at the desktop. Logging in unlocks `agy` without signing in again.

## Data sent to Google

Configure each machine once so `agy` sends Google only what it needs to work:

1. On first launch, pick a theme color, accept the terms, and leave the data-collection box **unchecked**.
2. Inside `agy`, run `/config` and verify **Enable Telemetry** is off (an account-level setting).

Slopmeister sets the rest for every launch: `showFeedbackSurvey` stays off, remote control and remote agents stay off, and `useG1Credits` stays off. The launcher refuses to start if `~/.gemini/antigravity-cli/settings.json` sets `useG1Credits` to anything other than off/absent, because `agy` would inherit that value. Check your 5-hour and weekly plan quotas anytime with `/usage`.

**What stays on:** Model requests send your prompts and the files the worker reads. `agy` checks for updates at startup (`agy update` relies on it) and keeps local conversations, logs, and an empty crash file per run (its built-in crash reporter has no switch and no built-in report URL).

## Settings that can cost money

On your plan, `agy` stops when the quota is used up and waits. These settings can make it spend more than the plan. Slopmeister checks only the first one, so look at the others yourself.

| Setting | Where | What it can cost |
|---|---|---|
| `useG1Credits` | `~/.gemini/antigravity-cli/settings.json`, or **Use AI Credits** in `/config` | Your AI credits after the quota is empty. Slopmeister refuses to start while it is on. |
| `userSettings.useAiCredits` | `~/.gemini/config/config.json`. The Antigravity IDE can write it. | The same credits. A [user report](https://github.com/google-antigravity/antigravity-cli/issues/1352) for `agy` 1.4.8 says that this one wins over `useG1Credits`. We did not test it, because a test could spend credits. |
| `modelProvider` set to `gemini`, with `GEMINI_API_KEY` | The `agy` settings and your environment | Every request is billed to the API key instead of your plan. |
| Sign-in through Google Cloud | `enableAdc`, `AGY_ADC_AUTH`, or a Google Cloud project chosen at sign-in | Use is billed to that Google Cloud project instead of your plan. |

AI credits can also refill themselves if you turned on auto-reload in your Google account. Google explains the [plans](https://antigravity.google/docs/plans/) and the [ways to sign in](https://antigravity.google/docs/install?tab=cli).

## What a session receives

`agy` reads the Codex delivery every prepared worktree already has (`AGENTS.md` and `.agents/skills/`) plus your global rules at `~/.gemini/AGENTS.md` (written by `slop install`). Because it uses the Codex skill rendering, tool-specific passages in skills refer to Codex.

Slopmeister renders `agy`'s permission rules from [`assets/permissions.toml`](../assets/permissions.toml) into `dist/agy/settings.json` (see [agy rules](agy-rules.md)). Follow the [GitHub API read forms](agy-rules.md#github-api-in-agy-and-opencode), and route refused GitHub API commands through Claude Code or Codex when ordered. Because `agy` 1.5 ignores its own permission lists, Slopmeister enforces command denies through the [`slopmeister-guard` hook](#global-settings). Workers run with `toolPermission: always-proceed` outside `agy`'s terminal sandbox so Slopmeister's `op` wrapper can reach its routes.

## Global settings

Orca's chat panel and `agy`-backed Orca bots run `agy acp` with no flags, so they read only `~/.gemini/antigravity-cli/settings.json`, `~/.gemini/AGENTS.md`, and `~/.gemini/config/hooks.json`. `slop install` writes all three with backups. Preview the changes with `slop install --diff`.

- **Settings merge:** Home install sets `toolPermission` and `showFeedbackSurvey`, keeps `enableTerminalSandbox` and `useG1Credits` absent (which is `agy`'s off default, preventing drift when `agy` strips false keys on start), adds missing allow/deny rules, and adds `write_file` denies on private memory folders and `~/.local/state/slopmeister`. Your own keys (`trustedWorkspaces`, custom denies) remain intact. Install removes no deny, so a retired Slopmeister deny stays until you delete it. Install refuses settings with a deny the guard cannot evaluate, such as a regex lookahead that Rust `regex` cannot compile, and gives the rule number.
- **Guard hook (`slopmeister-guard`):** Because `agy` 1.5 ignores permission lists in `settings.json`, home install adds `slopmeister-guard` to `~/.gemini/config/hooks.json` (keeping other hooks like Orca's `orca-status`). Before every shell command, `agy` runs `slop hook agy-guard`. The guard reads `command(...)` denies from global settings and a worker's `SLOPMEISTER_AGY_DENY`, parses compound lines, substitutions, and `sh -c` arguments at any quoting depth, and refuses matches with the matched rule. If the guard cannot read its event or settings, or cannot evaluate a deny, it fails closed and its reason names the file or rule number. `slop doctor` reports the same problem in its `agy-settings` row, as well as symlinked or non-directory settings folders (`~/.gemini`, `~/.gemini/antigravity-cli`, `~/.gemini/config`) that `slop install` refuses (drift checks also verify its execute bit, since `agy` lets calls through if a hook cannot launch).
- **Turn end hook (`slopmeister-turn-end`):** Home install adds this `Stop` hook beside the guard. It runs `slop hook turn-end`, which gives a launched worker one text when it has unread mail, large notes or three compactions, or when a check failed. It is silent in every other session, after a cancelled or failed turn and at the second stop of a turn.
- **Bot home exception:** Global settings deny Orca `terminal send` and `terminal close` everywhere. The guard lifts those two denies only when the hook's `cwd` resolves inside `~/.orca/bots/`, letting an `agy` manager bot steer or close its workers while keeping ordinary chats blocked. Launched workers also carry these denies in their session rules, which the guard never lifts, so a worker stays blocked whatever folder `agy` reports.
- **Guard limits:** Like Claude and Codex prefix rules, the guard does not see through `eval`, shell variables, scripts, or `env` with options. It checks shell commands only, not file tools, so `write_file` denies are advisory in `agy` 1.5. Chats outside a launch receive no extra workspace grants.
- **Steering busy chats:** Orca queues messages sent to a busy `agy` chat until the turn ends (so `queuedMessages` is left unset). Use `orca agent send --now` to interrupt and steer a live turn.

### Per-launch additions

Launch accepts extra deny rules and requires every rendered deny. The saved `useG1Credits` must be absent or false. The launcher passes `useG1Credits: false` in `--settings` on every worker start.

1. **Workspace-only trust and grants:** `trustedWorkspaces` holds only the worktree (skipping the trust prompt without saving global trust). Granted roots (the vault, and Slopmeister's checkout for Slopmeister tasks) become `read_file`/`write_file` allow rules, never `--add-dir`, because `agy` loads rules and skills from every added folder.
2. **Scoped denies:** `write_file` denies cover other tools' private memory folders, launcher state, and the worktree's `ci-rerun`/`deliver` skill folders. In repository plots where `commit` or `shipping` is not `allow`, the launcher passes Git and deliver denies in `--settings` and `SLOPMEISTER_AGY_DENY`. Directory sessions get no Git denies. Ordered commits or pushes in denied plots run in Claude Code, Codex, or via the manager.

The launcher includes the selected service commands in the agreement and delivers the full instructions in the workspace. Use the listed read entries and native write tools. A write still needs an exact preview and Home Assistant approval.

## Launching an `agy` worker

`agy` has no interactive approval menu, so it refuses an explicit ask-first setting. [Full permission](permissions.md) is the default.

```bash
task plot-session -- [<repo>] <plot> <name> [--directory] --tool agy [--model <model> | [--kind <kind>] [--tier default <reason>]] < kickoff.md
```

The terminal runs `agy --no-server --settings <workspace>/.agents/agy-settings.json [--model <model>] -i "<kickoff>"`. `--no-server` keeps the embedded language server inside the worker's own `agy` process so the session never attaches to a shared `agy server`. For plots with `service_actions`, the launcher writes `0400` profiles under `.agents/service-actions/agy/` and, when write actions are selected, a `0400` workspace plugin under `.agents/plugins/slop-service-actions/` (`plugin.json` and `mcp_config.json`). In interactive `-i` launches, workspace plugin MCP servers finish connecting asynchronously after startup, so a native write tool that is not yet listed on the very first turn appears on the next turn. Because `agy` runs in `always-proceed` mode and its guard hook checks shell commands only, native write calls skip any conversation-level intent review and rely on mandatory Home Assistant approval showing the session and exact command. On macOS, `agy` service actions are covered by automated tests only until a live macOS `agy` session check is run. See [temporary overrides](../assets/skills/plot-session/swarm-mode.md#short-term-overrides). Without `--model`, it uses the default `agy` model from [`assets/spine.toml`](../assets/spine.toml) (where model names carry their effort, such as `gemini-4-neon-high`). `--kind` and `--tier default` work normally. `--tier light` is refused, and light kinds start on `default` with a notice.

The launcher refuses before creating a worktree if:

- The combined agreement exceeds **36,000 bytes** (agreements over 24,000 bytes split into `.agents/AGENTS.md` so `agy` does not truncate the rules file).
- The target repo or a companion contains `GEMINI.md`, `.agent`, `_agents`, or `_agent` (which `agy` would also load).
- Extra tool arguments follow `--` (which could override `--settings`, `--add-dir`, or `--conversation`).
- The `slopmeister-turn-end` hook is missing or not current.
- The `slopmeister-guard` hook is missing or does not refuse a session deny, because only the guard refuses a denied command in `agy`.
- The installed `agy` settings lack a current deny, enable `useG1Credits`, have a deny the guard cannot evaluate, or are writable by others, because the guard reads the global denies from them. Extra denies are fine.

Each refusal names the file and the fix, usually `slop install`.

**Delivery proof and occupancy:** The launcher verifies the new conversation bound to the worktree under `~/.gemini/antigravity-cli` whose first prompt matches the kickoff, writes a reduced receipt to `<state>/<name>.agy.jsonl`, and prints a `resume:` command preserving `--settings` and environment variables. The occupant census counts every live `agy` process in the workspace, including `acp`, `remote-control`, `mic-serve` and `--version`. It leaves out only the short update check that `agy` starts by itself, which has `--bg-updater` as its first argument.

## Not supported yet

- **Proof sessions and weekly sessions** (refused by the launcher).
- **Running the test guide** (`agy` remains an optional opinion, see the [agy reviewer](../assets/skills/cross-tool-review/agy.md)).

## Recovery and rollback

- **Interrupted launch:** If a launch fails after the tab opens, inspect the worker in Orca and close the tab yourself. Never relaunch over it.
- **Stop or replace:** `--abandon --tool agy --handoff <file>` stops the worker and releases its issue claim. `--redispatch --tool agy` stops the worker and starts a fresh conversation with the new kickoff and saved model while agy can use it (the running turn is lost, so task notes carry state). Status and context checks read compaction counts from `agy`'s local store.
- **Rollback:** Stop passing `--tool agy` (no Claude or Codex path depends on it). To restore prior global files, remove the `slopmeister-guard` and `slopmeister-turn-end` entries from `~/.gemini/config/hooks.json` first (the guard blocks all commands without `settings.json`), then restore `.gemini/antigravity-cli/settings.json` from `~/.slopmeister-backup/` or delete it if home install created it.
