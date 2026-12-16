# Agent machines

Slopmeister runs on **macOS** and **Ubuntu**. A single workstation is enough to get started. The optional Linux host layer (Home Assistant approvals, Grove page hosting, and the decision board) requires Linux, and Grove's pinned Caddy binary targets x86-64. Each machine owns the workers it runs.

[Overview](../README.md) · [All documentation](README.md) · [Remote dispatch](remote-dispatch.md)

## Roles

A setup can use one machine or several. Each machine runs its own Orca app, local workers, inboxes, and vault Git history. One designated machine (listed under the `bots` group in [the hosts file](#the-hosts-file)) hosts your [Orca bots](orca.md#bots), which can launch and inspect workers locally or on paired machines through [remote dispatch](remote-dispatch.md). Standalone per-machine dispatchers remain optional.

## Set the machine alias

Before installing managed Orca or vault entries, give each machine a short, unique alias in `~/.config/slopmeister/host` (one line, lowercase letters, digits, and hyphens, starting with a letter or digit, up to 32 characters).

Slopmeister uses this alias to match the machine against [the hosts file](#the-hosts-file), to name macOS vault history bundles, and to name optional standalone dispatchers. When the alias matches a service's host, clients talk to it locally. Otherwise they reach it through the matching `Host <alias>` block in `~/.ssh/slopmeister-remote.conf` ([Remote dispatch](remote-dispatch.md)).

## The contract

Run `bin/slopmeister workstation doctor` anytime to verify local prerequisites without modifying files. Account logins, phone pairing, and live approval delivery still require your own checks during onboarding.

| Requirement | Why |
|---|---|
| **Claude Code and Codex installed and signed in** (`agy` optional) | Every plot can use Claude Code or Codex, and unattended plots (plus reviews and council) can also use [Antigravity (`agy`)](agy.md). |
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

You own the OS, hardening, desktop login, Tailscale enrollment, and root packages. The [workstation skill](../src/skills/workstation/SKILL.md) manages user-level tools and diagnosis, and `task home:install` installs Slopmeister's user files. Pass explicit entry names during selective onboarding so declined optional jobs stay off, and avoid a second provisioning tool that conflicts with drift checks.

Home installation refuses symlinks at any selected destination, parent directory below home, or backup target before writing anything. Diff and drift flag unsafe symlinks even when contents match. Resolve them deliberately and retry. Unselected links never block unrelated named installs.

You perform every account sign-in and credential install. Because the two local 1Password service-account tokens are readable by your user account, the secret route is a guardrail for cooperative agents rather than OS-level user isolation. Home Assistant route code stays root-owned, while root and Docker admin access remain trusted.

## Vault storage and history

The vault is optional. Without one, `workstation doctor` reports `vault` as ok (not set up), just like optional commit signing, `op` tokens, the agent browser, Grove, and Context Meter. A plain local folder works on its own. Initialize [vault history](vault-version-control.md#enable-history-before-editing) before agents edit notes.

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
python3 src/skills/browser-login/scripts/browser.py start --profile slopmeister https://example.com/
python3 src/skills/browser-login/scripts/browser.py close <state>
```

`start` prints the `state` that `close` takes. On a Linux desktop with no monitor, add `--private-display` before the address. Agents need no Chrome extension for this route, so install none for them.

The doctor's `agent-browser` result is then `ok`. While the page tool and every agent profile are missing, it reports `optional` and names the feature that stays off. Once one of them exists, each missing part is a `problem` with its fix.

`start` and the doctor refuse a browser folder that other users can read, and a link in its place. Check the folder named in the result, replace a link with the real folder, run `chmod 700 <folder>` yourself and repeat the step.

## The hosts file

`~/.config/slopmeister/hosts.json` is an Ansible JSON inventory shared by both [deployment tasks](../host/README.md) and session clients. Copy [the example](../examples/hosts.json) and replace the names:

- `bots`: the single machine hosting your [Orca bots](orca.md#bots), so peer mail from any machine reaches them.
- `board`: the single Linux machine hosting the optional [decision board](board.md).
- `ikarus`: the single Linux machine hosting [Ikarus](../host/ikarus/README.md), the live page of your agent sessions.
- `agent_hosts`: machines targeted by Home Assistant and Grove deployments.

Declare each optional part group under `all` or at the top level (not both), with at most one machine per part group. Omitting a group (or having no hosts file) simply marks that optional part as not set up. On a single machine, point groups at that machine with `"ansible_connection": "local"`.

Keep `~/.config/slopmeister/hosts.json` and `~/.config/slopmeister/host` at mode `600` in an owner-only folder. A client refuses a hosts file (or an alias file once the hosts file names a machine for the part) that another account can write or replace through any folder or symlink from home, a damaged or non-regular file, a broken link, a part group with more than one machine, or a nested group. `task host:board:deploy` uses the same reader and also refuses when another account can write or replace its settings file, the `host_vars` and `group_vars` folders beside the hosts file, or any link or folder above them. Never silently treat an unsafe file as "not set up". Keep real hostnames and logins out of Git.

## Ikarus on one machine or two

Ikarus has a collector on each machine that runs agents and one viewer that serves the page. Put the Linux machine that serves the page in the group `ikarus`.

- **One machine.** The same Linux machine runs agents, the collector and the viewer, and nothing crosses the network. `task host:ikarus:deploy` installs both, and `ikarus_senders` stays empty.
- **Two machines.** The Linux machine runs the viewer, and a Mac runs its own collector that sends to it over SSH. Make a key on the Mac with `ssh-keygen -t ed25519 -f ~/.ssh/ikarus-sender -N ''`. List the Mac in `ikarus_senders` with a short lowercase name, that public key and the Mac's tailnet address, set `ikarus_send_target` to the viewer machine's login and put its SSH host key in the `ikarus_known_hosts` file beside the settings. Deploy again, then run `task host:ikarus:mac:install HOST_SETTINGS=/absolute/settings.yml` on the Mac. The viewer machine accepts that key only from that address and only to hand over a snapshot. To stop a Mac sending, remove it from `ikarus_senders` and its line from `~/.ssh/authorized_keys` on the viewer machine, because the deploy refuses a receiver line whose key is no longer listed.

When replacing a Mac sender, unload the old job with `launchctl bootout "gui/$(id -u)/local.ikarus"`. Wait until `launchctl print "gui/$(id -u)/local.ikarus"` reports that the job is gone before running the install task again.

A Linux machine that only runs agents cannot send to a viewer on another machine yet. Only a Mac can be the second machine.

## Grove

**Grove** serves [Bloom](../src/skills/bloom/SKILL.md) HTML explainer pages from a Linux host over private tailnet HTTPS on port `8443` using a confined Caddy reader, a root-owned intake binary, and an hourly cleanup timer.

Any machine with Grove settings (`/etc/slopmeister/grove.json` on Linux, `~/.config/slopmeister/grove.json` on macOS) publishes Bloom pages for all plots automatically. Machines without Grove settings keep pages as local worktree files.

`/usr/local/bin/grove receive` reads bounded UTF-8 HTML on stdin and prints an HTTPS URL with a random 128-bit filename (called locally on Linux, or via `~/.ssh/slopmeister-remote.conf` from macOS). `grove cleanup` deletes pages older than 7 days and trims the oldest pages to stay within 64 MiB under the same lock, flagging any unknown files for manual inspection. See the [host guide](../host/README.md#grove-operation-and-recovery) for deployment, `host:grove:doctor`, and rollback.

### Rust shadow checks

For G4, use disposable data and test ports. Set the Board and Grove units to read separate settings with `--config FILE`. Run `slop serve grove --port PORT` on loopback with the viewer's read-only page directory and matching HTTPS `base_url`. Keep the notifier and `slop bloom cleanup` under the agent account. The publishing directory must pass its viewer group to new files. An unknown entry stops cleanup before deletion.

For Ikarus, point `IKARUS_STATE_DIR` and `IKARUS_PUBLISH_DIR` at the same disposable directory. Use `slop collect` under the agent account, `slop receive DIRECTORY HOST` under the forced SSH command and `slop serve ikarus --port 0` under the reader. Check the [embedded viewer and sender](../host/ikarus/docs/test-guide.md#scenarios) before testing a paired Mac.

1. For C-serve-1, verify the restricted account, three separate service units, root-owned executable and enforced profiles for Board, Grove and Ikarus.
2. For C-serve-2, inspect each mount and network view. Record each denial when a role attempts to read files, connect to sockets, signal or trace either other role.
3. For C-serve-3, check each proxy origin and allowed route in a browser. Verify that a sandboxed Grove page cannot read Ikarus data or post to the Board. Keep live routes unchanged.
