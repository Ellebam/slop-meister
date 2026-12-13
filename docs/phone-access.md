# Phone access on macOS and Ubuntu

You can talk to your **Orca bots**, check active workers, and approve actions from your phone using two independent routes: **Orca Mobile** and the **Claude app**. Both require signed-in apps and a running workstation. Complete [workstation setup](../src/skills/workstation/SKILL.md) first.

[Overview](../README.md) · [All documentation](README.md) · [Orca and bots](orca.md)

## Two phone routes at a glance

| Route | Best for | Network path | Works after reboot before desktop login? |
|---|---|---|---|
| **Orca Mobile** | Talking to your [Orca bots](orca.md#bots), inspecting worker branches and diffs, checking Agent Dashboard, and running Quick Commands | Tailscale (fast path) with **Orca Relay** fallback | No (Orca requires a desktop login on macOS and Linux) |
| **Claude app (`claude remote-control`)** | Opening a quick direct Claude session on your workstation, requesting tier-two secrets (approved in Home Assistant), or running a fallback standalone dispatcher | Outbound TLS to Anthropic (no VPN, open port, or screen sharing needed) | On Linux with lingering enabled, yes. On macOS, no |

A Claude phone session can also request tier-two secrets and item metadata directly, showing the `Phone session` label in Home Assistant without needing a task worker ([Secret approval](1password-access.md#tier-two)). Workers launched from it still carry their own saved task identity.

## Using Orca Mobile with your bots

Pair Orca Mobile following [Orca onboarding](orca.md#steps-the-managed-settings-cannot-hold). Once paired:

1. Open your bots host in **Orca Mobile** and open any manager bot's chat to ask for status, start tasks, answer routine questions, or toggle [Hypergrowth](../src/skills/plot-session/hypergrowth.md).
2. In Orca Mobile's **Workspace options**, enable **Hide sleeping** and disable **Except default branch**. Your list then shows only workspaces with a live terminal, an unread dot, or an active status, hiding idle checkouts across all your devices.
3. Open **Agent Dashboard** to see sessions under **Working**, **Needs You**, and **Done**. Keep mobile OS push notifications off under the [privacy rule](orca.md#steps-the-managed-settings-cannot-hold).

### Orca Mobile's two network paths

Your phone reaches Orca over your Tailscale tailnet when Tailscale VPN is on, and switches automatically to **Orca Relay** when Tailscale is off, provided you paired with **Orca Relay** ([Orca onboarding](orca.md#steps-the-managed-settings-cannot-hold)). A LAN-only pairing has no Relay fallback and drops the connection whenever your tailnet is off. If neither path connects, Orca is closed or signed out on the host. Reopen Orca and run `bin/slopmeister workstation doctor`.

Orca's phone connection and Home Assistant approval notifications are completely separate. Follow the [host guide](../host/README.md#home-assistant-and-private-https) for Tailscale certificates, HA proxy trust, and companion URLs, and test both from your phone with Wi-Fi off.

## Setting up the Claude app route

On macOS, a `launchd` user agent keeps `claude remote-control` running inside your Slopmeister checkout. On Ubuntu, a `systemd` user service does the same.

| Platform | Source template | Installed unit | Status / restart |
|---|---|---|---|
| **macOS** | `plots/home/launchd/local.claude-remote-control.plist.tmpl` | `~/Library/LaunchAgents/local.claude-remote-control.plist` | `launchctl print gui/$(id -u)/local.claude-remote-control` / `launchctl kickstart -k gui/$(id -u)/local.claude-remote-control` |
| **Linux** | `plots/home/systemd/claude-remote-control.service` | `~/.config/systemd/user/claude-remote-control.service` | `systemctl --user status claude-remote-control.service` / `systemctl --user restart claude-remote-control.service` |

The service connects outbound to the Anthropic API for your signed-in account, exits after roughly ten minutes without network, and restarts automatically. Output goes to `/dev/null` while Claude still writes normal session transcripts under `~/.claude/projects/`, so treat phone chats like desk chats. Pass `--debug-file` to a manual run if you need logs.

### One-time macOS setup

1. Run `claude` once in your checkout to accept the workspace trust prompt.
2. Run `claude remote-control` once in the checkout, answer `y` to `Enable Remote Control?`, and stop it. The background agent inherits that choice.
3. Install the agent: `task home:install -- Library/LaunchAgents/local.claude-remote-control.plist`.
4. Confirm it is running: `launchctl print gui/$(id -u)/local.claude-remote-control | grep -E "state|last exit"` should show `state = running`.
5. Sign into the Claude app on your phone with the same account and verify this Mac appears.
6. Sitting at the Mac, open a phone session and have it run `task dispatch -- --open claude --host-name`. Confirm the Orca terminal opens without an OS prompt on screen, then close that terminal if you do not need it.

The shipped templates expect `~/.local/bin/claude` and the `~/.slopmeister/checkout` link. If you move Slopmeister, [repair the link](home-install.md). If Claude lives elsewhere, update the template before installing. Because output goes to `/dev/null`, a broken path fails silently every minute, so check `launchctl print` first whenever the Mac stops appearing on the phone.

> [!WARNING]
> **Stale binary after a Claude CLI update:** A running `launchd` job can keep using the older binary even while `launchctl print` shows `state = running` and `workstation doctor` shows `ok` (both check liveness, not binary version). If the phone app reports `failed to start session`, check the job and your current Claude login, then restart only this agent when no phone session is active (`launchctl kickstart -k gui/$(id -u)/local.claude-remote-control`). Never run `task home:install` from inside a phone session, because reloading the unit disconnects the session you are typing in.

### One-time Linux setup

Run `task home:install -- .config/systemd/user/claude-remote-control.service`. The installer writes the unit, enables and restarts it, and turns on `loginctl enable-linger` so the Claude route returns after a reboot even before desktop login. If any step fails, run `systemctl --user enable --now claude-remote-control.service` and `loginctl enable-linger` directly. The doctor checks `systemd:claude-remote-control` and `linger`.

For multi-machine setups, see [Remote dispatch](remote-dispatch.md).

## Optional fallback: starting a standalone dispatcher from the phone

If you do not use Orca bots and want a standalone dispatcher terminal:

- **From Orca Mobile:** Open the Slopmeister workspace on your target host and run the **Claude dispatcher** or **Codex dispatcher** Quick Command. It names the session from the machine's [alias](agent-hosts.md#set-the-machine-alias) (such as `mac-claude` or `linux-codex`).
- **From the Claude app:** Ask the phone session to open a separate Orca terminal in the Slopmeister checkout:

```bash
task dispatch -- --open claude --host-name
```

Replace `claude` with `codex` for Codex. `task dispatch` refuses a duplicate dispatcher with the same name. Wait for the first terminal to appear before retrying, and inspect Orca if no terminal handle is returned.

## What survives and what needs you

| Machine state | Phone access | What it takes |
|---|---|---|
| **Running, screen locked** | Everything | Nothing. Agents and login keychain keep running. |
| **Network dropped** | Offline until network returns | Nothing. Services reconnect automatically. |
| **Logged out or rebooted** | Nothing on macOS. Claude app only on Linux | Sign in at the desktop so Orca and bots resume. |
| **Power cut (FileVault locked)** | Nothing | Unlock the disk at the Mac. |
| **One tool's login expired** | The other tool still works | Use the recovery steps below. |

Keep the machine awake while agents work ([Agent-machine contract](agent-hosts.md#the-contract)).

## Recovering an expired tool login

Claude Code and Codex keep separate logins, so either one can recover the other from your phone:

- **Claude login expired:** Open a Codex session or bot in Orca Mobile and run `claude auth login`. Open the printed URL on your phone and paste the code back. Additional accounts managed in Orca sign in again through Orca's **Claude sign-in** Quick Command ([Claude accounts](claude-accounts.md)).
- **Codex login expired:** From a Claude session, run `codex login --device-auth` and enter the short code on your phone.

Log a tool out only when no session of that tool is running on that machine, because logging out disconnects every active session of that tool.
