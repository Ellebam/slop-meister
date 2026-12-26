# Agent machines

You can run agents on as many of your computers as you like. Each computer runs its own workers, and your bots start and check them across computers through [remote dispatch](remote-dispatch.md). You can start with one computer and add the next one later. Each computer needs its own setup and sign-ins.

Ikarus runs on **macOS** and **Linux**. Ubuntu is the tested system. The setup up to the first sign-in was also tried on Debian and Fedora. Install commands in the tool list are for Ubuntu and Debian, so use the same tools from your own package manager elsewhere. On Linux an administrator must install Orca (the `.deb` or `.rpm` from its [releases](https://github.com/stablyai/orca/releases/latest)), `lsof` and the build tools. Without administrator rights, unpack [`gh`](https://github.com/cli/cli/releases/latest), [`rg`](https://github.com/BurntSushi/ripgrep/releases/latest), [`jq`](https://github.com/jqlang/jq/releases/latest) and [Node.js](https://nodejs.org/en/download) below `~/.local` and link their programs, also `npm`, in `~/.local/bin`. The optional Linux host layer (Home Assistant approvals, Holodeck page hosting, and the decision board) requires Linux, and Holodeck's pinned Caddy binary targets x86-64. Each machine owns the workers it runs.

[Overview](../README.md) · [All documentation](README.md) · [Remote dispatch](remote-dispatch.md)

## Roles

Each machine runs its own Orca app, local workers, inboxes, and vault Git history. One designated machine (listed under the `bots` group in [the hosts file](#the-hosts-file)) hosts your [Orca bots](orca.md#bots), which can launch and inspect workers locally or on paired machines through [remote dispatch](remote-dispatch.md). Standalone per-machine dispatchers remain optional.

## Set the machine alias

Before installing managed Orca or vault entries, give each machine a short, unique alias in the file `host` in the [settings folder](home-install.md#the-settings-folder), normally `~/.config/ikarus/host` (mode 0600, one line, lowercase letters, digits, and hyphens, starting with a letter or digit, up to 32 characters). Vault sync through Drive takes `cellar.alias` from `~/.config/ikarus/config.toml` instead.

Ikarus uses this alias to match the machine against [the hosts file](#the-hosts-file), to name macOS vault history bundles, and to name optional standalone dispatchers. When the alias matches a service's host, clients talk to it locally. Otherwise they reach it through the matching `Host <alias>` block in `~/.ssh/slopmeister-remote.conf` ([Remote dispatch](remote-dispatch.md)).

## The contract

Run `ikarus doctor` anytime to verify local prerequisites without modifying files. Account logins, phone pairing, and live approval delivery still require your own checks during onboarding.

| Requirement | Why |
|---|---|
| **Claude Code and Codex installed and signed in** (`agy` and OpenCode optional) | Every planet can use Claude Code or Codex. Workers can also use [OpenCode](opencode.md), and [Antigravity (`agy`)](agy.md) unless you set them to [ask first](permissions.md). Reviews and council can use `agy` too. |
| **`jq` installed** | Claude hooks use it for skill tracking and the status line. |
| **Home install matches this checkout** | Machines share reviewed configuration sources without sharing live sessions. |
| **Workers open inside local Orca** | One launch path delivers fixed rules, kickoff evidence, and issue claims. |
| **Active agents stay awake** | Idle sleep interrupts live workers. |
| **Configured phone routes auto-recover** | Remote access should not depend on a single fragile terminal. |
| **Secrets use local two-tier service tokens** | Tier one runs immediately. Tier two waits for a Home Assistant approval tap showing the exact references and command. |
| **Vault files are local** | A cloud placeholder cannot prove a note is empty. |
| **Vault history initialized before agent edits** | Local edits stay recoverable. Read-only onboarding works with a plain folder. |
| **Linux Drive sync bounds deletions** | Prevents a mistaken bulk deletion from propagating unchecked (optional). |

Google Drive for desktop has no deletion guard, and the Linux sync guard cannot undo deletions already accepted elsewhere. Checking 1Password unlock state can trigger the desktop prompt you are testing.

## Who provides what

You own the OS, hardening, desktop login, Tailscale enrollment, and root packages. The [workstation skill](../assets/skills/workstation/SKILL.md) manages user-level tools and diagnosis, and `task home:install` installs Ikarus's user files. Pass explicit entry names during selective onboarding so declined optional jobs stay off, and avoid a second provisioning tool that conflicts with drift checks.

Home installation refuses symlinks at any selected destination, parent directory below home, or backup target before writing anything. Diff and drift flag unsafe symlinks even when contents match. Resolve them deliberately and retry. Unselected links never block unrelated named installs.

You perform every account sign-in and credential install. Because the two local 1Password service-account tokens are readable by your user account, the secret route is a guardrail for cooperative agents rather than OS-level user isolation. Home Assistant route code stays root-owned, while root and Docker admin access remain trusted.

## Vault storage and history

The vault is optional. Without one, `ikarus doctor` reports `cellar: ok, not configured`, just like optional commit signing, `op` tokens, the agent browser, Holodeck, and Context Meter. A plain local folder works on its own. Initialize [vault history](vault-version-control.md#enable-history-before-editing) before agents edit notes.

For multi-machine notes, Google Drive sync is optional and encouraged: use Google Drive for desktop (mirroring My Drive, since shared drives stay streamed) on macOS, and `rclone bisync` on Linux with its credentials in a protected file ([Drive sync on Linux](drive-access.md#sync-on-linux)). Both expose the vault at `~/.slopmeister/vault`.

Each machine keeps its own independent bare Git repo outside the synced folder so Git metadata never syncs or conflicts. macOS history bundles can travel through Drive safely ([Vault version control](vault-version-control.md)).

## Remote sessions

Orca runs on every workstation and owns the workers executing there. Manager bots (or a standalone dispatcher) launch and inspect remote workers over SSH and paired Orca environments without moving session state between machines. See [Remote dispatch](remote-dispatch.md), [Phone access](phone-access.md), and [Orca](orca.md). Keep real hostnames, keys, and accounts in private local files.

The Claude phone route is optional. Installing its `launchd` or `systemd` unit enables its doctor checks (repairs touch only required or already-installed entries, never re-enabling declined integrations). On Linux, any configured vault timer, Drive timer, or phone route requires `loginctl` lingering.

## Secret requests

Each workstation keeps its tier-one and tier-two tokens and Home Assistant route config in owner-only files set up via the 1Password desktop app. No secret daemon runs on the workstation. See [Secret requests](1password-access.md) and the [Linux host guide](../host/README.md). Selected [service actions](service-actions.md) keep their own native approval and Home Assistant write-tap flow.

## Browser prerequisites

[Browser login](browser-login.md#route-and-setup) requires Google Chrome, Node, and the pinned Playwright CLI from `task browser:install` (plus `systemd-run` and `xvfb-run` on headless Linux). Workers use isolated Chrome profiles and never touch your personal Chrome. Client certificates are never imported without your explicit order.

If the doctor reports a linked data folder, even a broken link, set `XDG_DATA_HOME` to an absolute directory without links for both the install and the agent sessions. Leave the existing link and its data alone.

### Open the first agent browser

Do this step during onboarding, so agents can use a browser before a task needs one. It needs no secret route, signs in to nothing and reads no credential. You install Google Chrome. The agent then runs these commands from the checkout root:

```bash
task browser:install
ikarus browser start --mode playwright --profile agent https://example.com/
ikarus browser close <state>
```

`start` prints the `state` that `close` takes. On a Linux desktop with no monitor, add `--private-display` before the address. Agents need no Chrome extension for this route, so install none for them.

The doctor's `agent-browser` result is then `ok`. While the page tool and every agent profile are missing, it reports `optional` and names the feature that stays off. Once one of them exists, each missing part is a `problem` with its fix.

`start` and the doctor refuse a browser folder that other users can read, and a link in its place. Check the folder named in the result, replace a link with the real folder, run `chmod 700 <folder>` yourself and repeat the step.

## The hosts file

Keep `~/.config/ikarus/hosts.json` and the machine alias in `~/.config/ikarus/host` private. Start from the [example inventory](../examples/hosts.json). Select one host for each enabled service. Review migration from an existing machine with `ikarus onboard --adopt-existing` before using its routes.

## The Star Map on one machine or two

Use [host setup](../host/README.md) to check the collector and receiver. On a shared machine keep traffic local. For a second machine register a separate sender and confirm its identity and transport before accepting snapshots.

<a id="grove"></a>

## Holodeck

**Holodeck** serves [Hologram](../assets/skills/hologram/SKILL.md) HTML explainer pages from a Linux host over private tailnet HTTPS on port `8443` using a confined Caddy reader, a root-owned intake binary, and an hourly cleanup timer.

Any machine with Holodeck settings (`/etc/slopmeister/grove.json` on Linux, `~/.config/slopmeister/grove.json` on macOS) publishes hologram pages for all planets automatically. Machines without Holodeck settings keep pages as local worktree files. Files, commands and services that still say `grove` belong to Holodeck.

`ikarus hologram build --words <words file> --page <page>` turns a words file into one self-contained page without network loads, and hand-written pages stay possible. Without pictures a page is about 65 to 80 KiB, mostly letters, and a PNG or JPEG adds its size plus a third. It prints both sizes and warns above 512 KiB because the host keeps 64 MiB total and drops the oldest pages first. The look lives in `assets/web/page/` with Newsreader letters beside the SIL Open Font License 1.1 text. `host/page.test.mjs` checks English and German pages at 360, 390, 768, 1300, 1440 and 1920 px in light and dark mode.

`ikarus hologram receive` (also installed as `/usr/local/bin/grove receive`) reads bounded UTF-8 HTML on stdin and prints an HTTPS URL with a random 128-bit filename (called locally on Linux, or via `~/.ssh/slopmeister-remote.conf` from macOS). The same command with `cleanup` deletes pages older than 7 days and trims the oldest pages to stay within 64 MiB under the same lock, flagging any unknown files for manual inspection. See the [host guide](../host/README.md#holodeck-operation-and-recovery) for deployment and rollback.

### Rust shadow checks

For G4, use disposable data and test ports. Set the Board and Holodeck units to read separate settings with `--config FILE`. Run `ikarus serve holodeck --config FILE --port PORT` on loopback with the viewer's read-only page directory and matching HTTPS `base_url`. Keep the notifier and `ikarus hologram cleanup --config FILE` under the agent account. Without `--config` both commands use the live pages of the computer. The publishing directory must pass its viewer group to new files. An unknown entry stops cleanup before deletion.

For the Star Map, point `IKARUS_STATE_DIR` and `IKARUS_PUBLISH_DIR` at the same disposable directory. Use `ikarus collect` under the agent account, `ikarus receive DIRECTORY HOST` under the forced SSH command and `ikarus serve ikarus --port 0` under the reader. Check the [embedded viewer and sender](../host/ikarus/docs/test-guide.md#scenarios) before testing a paired Mac.

1. For C-serve-1, verify the restricted account, three separate service units, root-owned executable and enforced profiles for Board, Holodeck and the Star Map.
2. For C-serve-2, inspect each mount and network view. Record each denial when a role attempts to read files, connect to sockets, signal or trace either other role.
3. For C-serve-3, check each proxy origin and allowed route in a browser. Verify that a sandboxed Holodeck page cannot read data of the Star Map or post to the Board. Keep live routes unchanged.
