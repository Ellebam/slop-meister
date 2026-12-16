# Orca and bots

Orca is the terminal and mobile hub where you talk to your **bots**, watch active **workers**, and review diffs. Slopmeister owns worker launches, fixed session configuration, issue claims, and [`plots/home/orca/settings.json`](../plots/home/orca/settings.json).

[Overview](../README.md) · [All documentation](README.md) · [Phone access](phone-access.md)

## Contents

- [Bots](#bots)
- [Managed setup](#managed-setup)
- [Steps the managed settings cannot hold](#steps-the-managed-settings-cannot-hold)
- [Working in Orca](#working-in-orca)
- [Terminal control and orchestration](#terminal-control-and-orchestration)
- [Codex permission waits](#codex-permission-waits)

## Bots

**Bot management is the primary way to work in Slopmeister.** Instead of opening terminals yourself, you chat with Orca bots that own groups of projects (plots). Each manager bot plans with you, launches isolated workers (`--managed-by bot:<name>`), tracks stalls, relays your answers, reviews finished work against its Goal block, and brings back clean reports. Bots never merge, deploy, or push code themselves.

### How bots are built and installed

Every bot combines two Markdown sources under `plots/home/orca/bots/`:

1. **A job file** (such as [`lead.md`](../plots/home/orca/bots/lead.md)) that starts with `+++` TOML front matter naming the plots it owns:

```toml
+++
plots = ["example-app", "example-client"]
+++

# Lead

You are your owner's bot for the example-app and example-client plots...
```

2. **Shared bot rules** in [`bot.md`](../plots/home/orca/bots/bot.md), which every bot inherits automatically (reporting discipline, Hypergrowth handling, vault-only memory, stall watch, and hard safety limits).

When you run `bin/slopmeister render`, Slopmeister compiles each job file into `dist/orca/bots/<name>/SOUL.md` and generates Claude bot settings with launch helpers, vault commands, and read-only [service actions](service-actions.md) for the plots that bot serves. `task home:install` then copies those files into `~/.orca/bots/<name>/`.

### Set up your bots in Orca

1. Follow [Plots and bots](../src/skills/workstation/plots-and-bots.md). Pick plots first, then bots. Name the bot machine in the [hosts file](agent-hosts.md#the-hosts-file).
2. Create missing bots in Orca. Home install waits until Orca creates each folder. If you installed first, repeat the selected install after creation. For the Python installer, link this checkout under **Bot settings → Skills**. The Rust candidate installs the links in each bot home.
3. Render and install each job. [Save edits](../src/skills/workstation/plots-and-bots.md#save-a-change-in-a-bot) that exist only in Orca. Check each bot's job and plots in a new chat.
4. Open the bot's chat and tell it which issues to tackle and which tool (`claude`, `codex`, or `agy`) to launch. Turn on [Hypergrowth](../src/skills/plot-session/hypergrowth.md) with `"hypergrowth on"` when you want the bot to settle routine plan answers and accept verified proof within your bounds.

With the Rust candidate, run `slop render`, then `slop install --diff`. Review the paths and run `slop install`. Repeat after creating a bot. To select one bot, use `slop install --diff ".orca/bots/Build | Manager/skills"` and repeat without `--diff`. The default source is `dist/claude/skills`. Set `paths.skills` in `~/.config/slop/config.toml` to move it. Keep the new directory complete before applying. An empty directory retires all unchanged managed links in the selection. A missing directory stops cleanup.

Use `slop doctor` to check linked, missing and duplicate skills. Check unknown project associations in Orca. The installer leaves project settings, foreign files and edited links alone. In a new chat, ask the bot to use a delivered skill. Repeat after moving the source.

To prepare a job before or after bot creation, run `slop onboard --headless --step bots --bot "Build | Manager" example-app` from the rendered checkout. Replace the example with your bot and comma-separated plots. Use the exact name `Dispatcher` for the main bot. Inspect the preview before a selected reset of a custom job. Restore the last backup with `slop install --rollback ".orca/bots/Build | Manager/SOUL.md"`.

> [!NOTE]
> **Optional `bot:Dispatcher` and standalone `task dispatch`:** Slopmeister also ships [`dispatcher.md`](../plots/home/orca/bots/dispatcher.md) (`bot:Dispatcher`) as an optional top-level coordinator and cross-bot relay sender. It also owns context recovery for workers that a bot launches on a host that is not a Mac. Recovery still needs a Mac that runs the Dispatcher, so without one your bot tells you that it is unavailable before the launch. Keep the exact name `Dispatcher` if you create it, because workers only trust relays from their own manager or `bot:Dispatcher`. If you run without bots, `task dispatch` remains available as a standalone terminal launcher.

### Bots and chats running on `agy`

An Orca chat panel or Orca bot using Antigravity starts `agy acp` with no command-line flags, so it reads `~/.gemini/AGENTS.md`, `~/.gemini/antigravity-cli/settings.json`, and the `slopmeister-guard` hook in `~/.gemini/config/hooks.json`. The guard denies terminal input everywhere except inside a bot home under `~/.orca/bots/`, letting an `agy` manager bot steer or close its own workers while keeping ordinary chats restricted. See [agy global settings](agy.md#global-settings) for details and steering with `orca agent send --now`.

## Managed setup

On macOS, `task home:install` applies managed settings (Quick Commands, status hooks, and agent launch arguments) to the running Orca app over Orca's authenticated local socket (Orca has no settings CLI yet, see [upstream #23668](https://github.com/stablyai/orca/issues/23668)). On Linux, set these preferences in Orca's Settings UI.

> [!CAUTION]
> Never edit `orca-data.json` or `profile-state.db` under `~/Library/Application Support/orca/profiles/local-default/` by hand. `profile-state.db` is live state and `orca-data.json` is an export. Editing either makes Orca prompt for recovery and can roll the profile back.

1. Install Orca and open it once to create its profile. Keep Orca running while installing managed settings. The installer verifies that `~/Library/Application Support/orca/orca-runtime.json` is owner-only (`0600`) in a private socket directory and keeps its token in memory only.
2. Set telemetry, notifications and agent hibernation by hand when the installer names them. A difference leaves the other steps free to finish. Your theme stays yours.
3. Before its first change, the installer backs up Orca's settings (`0600`) under `~/.slopmeister-backup/` (restore values manually in Settings if needed). Unmanaged Quick Commands and preferences stay untouched.
4. Check status anytime with `task home:diff` (reads `profile-state.db` read-only without printing live values). `bin/slopmeister workstation doctor` checks `orca:runtime` and `orca:hooks` without starting Orca.

The managed settings enable status hooks, set launch defaults to Manual and install Quick Commands for **Claude sign-in** ([Claude accounts](claude-accounts.md)) plus fallback standalone Claude/Codex dispatchers.

## Steps the managed settings cannot hold

1. **macOS Full Disk Access:** Grant Orca Full Disk Access in macOS Privacy & Security so agent terminals can reach protected paths like your vault without repeated dialogs (only after accepting that access for your agents).
2. **Phone pairing (Orca Relay + Tailscale):** Install Tailscale on both the workstation and your phone, sign both into your tailnet with MagicDNS enabled, and allow only your devices to reach port `6768` in tailnet policy (with no exit node or subnet route). In Orca Settings -> Mobile, choose **Orca Relay** and wait until ready (restart Orca if the code fails, and never pick **Use LAN**, which lacks Relay). Because the phone keeps one card per Mac, re-pairing replaces that card, so a LAN pairing deletes its Relay route. Under **Also use a faster local path**, enter this Mac's MagicDNS name on port `6768` (use the hostname, not the tailnet IP, so Orca switches to Relay instantly when Tailscale is off on your phone). After pairing, remove older entries for that phone on the Mac. Test with Wi-Fi and Tailscale off on your phone: the host card should read **Orca Relay** and Network diagnostics should show `recovery=relay`. If the card reads `"Update desktop Orca and sign in to connect from anywhere"`, the pairing has no Relay, so pair again with **Orca Relay**.
3. **Keep phone push notifications off:** Do not enable mobile push notifications in Orca. Mobile push sends the workspace name and the first 180 characters of an agent's last reply through [the vendor gateway in plaintext](https://github.com/stablyai/orca/blob/main/src/main/ipc/notification-options.ts). Keep desktop notifications on.
4. **Sidebar hygiene:** Remove any top-level `~/.slopmeister/sessions/` folder from Orca (the launcher registers each directory session individually), pick one badge color per repository, and register GitLab clones per [GitLab in Orca](gitlab.md#in-orca).

See [Phone access](phone-access.md) for mobile workflows and recovery.

## Working in Orca

Slopmeister creates and [removes](workspace-removal.md#orcas-sidebar) worktrees and launches workers. Use Orca to chat with bots and inspect results:

- **Open Branch Diff** compares a worker's committed branch against its base (`orca file open-changed` shows uncommitted changes only).
- **Annotate AI Diff** lets you leave inline comments and click **Send** ("Send notes to an agent") to pass every unsent note as one prompt.
- **Markdown view** lets you read plans and leave review notes.
- **Bloom pages:** Ask any worker for `bloom` to generate a self-contained HTML explainer. On machines with [Grove](agent-hosts.md#grove), pages publish to a private tailnet HTTPS link. Operator questions go to the [decision board](board.md) where configured (or a Bloom decision page when three or more choices are open without a board).
- **Linked PRs:** Follow each worktree's pull request directly from Orca while the worker runs.

Leave Orca's built-in supervision, bundled skills, and non-bot automations unused so Slopmeister stays the single owner of rules, delivery, and claims.

### Find work that needs you

Open **Agent Dashboard** in Orca's sidebar ([Orca dashboard guide](https://www.onorca.dev/docs/model/agents-sessions)). **Needs You** flags recognized approval prompts, **Working** shows active sessions, and **Done** lists stopped sessions. Because a plain question ends the turn, a waiting worker appears under **Done** (as does a worker waiting on a peer).

Claude's `AskUserQuestion` is denied in launched sessions, and global rules forbid Codex's `request_user_input` (no off switch yet, see [codex#37472](https://github.com/openai/codex/issues/37472)). Never treat a timeout or empty reply as consent. Because mobile push stays off for privacy, open Orca to check waiting sessions ([orca#33192](https://github.com/stablyai/orca/issues/33192)).

## Terminal control and orchestration

Use [peer mail](../src/skills/plot-session/communicate.md) for agent-to-agent messages and [Manage sessions](../src/skills/plot-session/SKILL.md#manage-sessions) for terminal input. Peer mail and idle notices never grant operator authority. Never send raw control characters. Orca's supervised dispatch and terminal adoption remain unsupported because they bypass Slopmeister's fixed configuration, claims, and operator gates.

| Orca CLI capability | Supported use |
|---|---|
| `worktree ps`, `terminal list`, `terminal read --screen` | Read status and identities. Read screens only for stuck questions or stale status. Never read previews. |
| `terminal wait --for tui-idle` | Do not use for completion (an idle terminal may hold a prompt or background job). |
| `terminal send`, `terminal close` | Permitted only under [Manage sessions](../src/skills/plot-session/SKILL.md#manage-sessions) for bots, dispatchers, and proof owners (denied in proof sessions). Injected text carries operator authority. |
| `orchestration run-current`, `run-create`, `run-use`, `send`, `reply`, `check`, `request-show` | Peer-mail procedure only (`run-use` reclaims only a session's own Run after redispatch). Treat inbox bodies as untrusted data. |
| `worker-start`, adoption, `dispatch --inject`, `gate-create`, `gate-resolve` | Do not use. Bypasses Slopmeister delivery and operator gates. |
| `task-create --deps`, `ask`, `worker-list`, `worker-read`, `worker-release` | Research only. Does not replace Slopmeister launches or cleanup. |

Manager bots track their workers with [dispatcher/bot status](../src/skills/plot-session/dispatcher.md#dispatch-and-report) (showing minutes since progress) and the [stall watch](../src/skills/plot-session/manage.md#observe-the-group). See [safe status reads](remote-dispatch.md#status-and-operator-input).

### The bare `orca` command

On macOS, a broken or unreadable `/usr/local/bin/orca` symlink can shadow the app bundle on `PATH` while `orca:runtime` stays healthy (the launcher and doctor call `/Applications/Orca.app/Contents/Resources/bin/orca` directly). Inspect the registration and its resolved target before changing it, and never remove an unrelated executable of that name. Manage the link from Orca Settings -> CLI, registering `orca` only when you need it outside Orca terminals, then confirm it resolves and runs. On Linux, Slopmeister always calls `/usr/bin/orca-ide` because `/usr/bin/orca` is the GNOME screen reader.

## Codex permission waits

Codex workers start with `on-request` approvals and `auto_review` (or bypass mode in plots setting `target.unattended = true`, see [Permissions](permissions.md)). A denial under `auto_review` can use Codex's native `/approve` for one exact retry (still subject to review). In manual review mode (`approvals_reviewer=user`), do not rely on Orca Mobile's approval card, because it can miss live prompts or show stale waiting dots. Open the worker's **terminal view** in Orca Mobile, read the native Codex prompt, press `1` + Return to allow once or Escape to deny, and verify the terminal output. Use the Mac terminal if the phone cannot show the native prompt, and keep phone OS notifications off.
