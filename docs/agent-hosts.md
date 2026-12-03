# Agent machines

Slopmeister supports agent workstations on macOS and Ubuntu. One workstation is enough. The optional Home Assistant, Grove and decision board layer needs Linux, and its pinned Grove binary is x86-64. Each machine owns the sessions it runs. The installer and doctor implement the platform-specific parts of this contract.

[Overview](../README.md) · [All documentation](README.md)

## Roles

A setup has one workstation or several. Each machine runs its own Orca, workers, inboxes and vault history, and it can run its own dispatcher. A dispatcher on one machine can launch and inspect workers on another through [remote dispatch](remote-dispatch.md). [The hosts file](#the-hosts-file) names the machine that runs each optional part.

## Set the machine alias

Before installing the managed Orca and vault entries, set this machine's alias in `~/.config/slopmeister/host` on one line. An alias has lowercase letters, digits and hyphens, at most 32 characters, and starts with a letter or a digit. Keep the file local and choose each alias once. The alias names that machine's dispatcher sessions and, on a Mac, its vault history bundle. A client compares it with the host of each part in [the hosts file](#the-hosts-file). On that machine it uses the local service. On another it uses the alias as the `Host` name of the pinned SSH route in `~/.ssh/slopmeister-remote.conf`, which [remote dispatch](remote-dispatch.md) owns.

## The contract

`bin/slopmeister workstation doctor` checks local prerequisites without changing them. Logins, phone pairing and real approval delivery need separate operator checks.

| Behaviour | Why |
|---|---|
| Claude Code and Codex are installed and signed in | Each plot can use either tool. |
| `jq` is installed | The common Claude hooks use it for skill tracking and the status line. |
| The home installation matches the reviewed Slopmeister checkout | Machines share configuration sources without sharing live sessions. |
| The launcher opens workers and the dispatcher in the local Orca runtime | One path delivers fixed configuration, kickoff evidence and issue claims. |
| Active agents are protected from idle sleep | Sleep interrupts running workers. |
| Configured phone routes recover after their process exits | Remote access should not depend on one live terminal. |
| Secret requests use local service-account tokens selected by vault tier | Tier one runs at once. Tier two needs a Home Assistant approval of the exact references and command. |
| The vault is available as local files | Reading a cloud placeholder does not prove that a note is empty. |
| Vault history is initialized before agents edit notes | A local edit remains recoverable. Read-only onboarding can use a plain vault. |
| Configured Linux Drive sync refuses excessive deletions | A mistaken deletion must not spread unchecked. Sync is optional. |

Google Drive for desktop has no deletion limit. The Linux sync guard cannot prevent a deletion already accepted by another client. Phone pairing appears only on the phone, and checking the 1Password unlock state can raise the prompt being tested.

## Who provides what

The operator owns the operating system, hardening, desktop login, tailnet enrollment and packages that need root. The [workstation skill](../src/skills/workstation/SKILL.md) owns supported user-level tooling and diagnosis. `task home:install` installs Slopmeister's user configuration. With no entry names it installs all entries, including optional jobs. The workstation procedure selects the entries for the requested setup. A second provisioning system must not duplicate that installer or its drift checks.

Home installation refuses symbolic links at selected destinations or their parents below the selected home. It also checks backup destinations that the install will write. The complete selection is checked before any file changes. Diff and drift report these links as unsafe even when their content matches. Resolve them deliberately before retrying. Unselected links do not block unrelated named installs.

The operator performs all account logins and installs credentials. The two local service-account tokens are readable by the agent's user, so the secret route is a guardrail rather than user isolation. Home Assistant route code stays root-owned. Root and Docker administration can bypass ordinary file permissions and forge approvals.

## Vault storage and history

The vault is optional. A machine with no selected vault and no vault history passes the doctor's `vault` check as not set up. Commit signing, the `op` tokens, the browser page tool and, on a Mac, Grove and the Context Meter are optional too, and the doctor reports each one ok as not set up until it is configured. A plain local vault passes the vault checks without Git history, rclone or Drive. Initialize [vault history](vault-version-control.md#enable-history-before-editing) before an agent changes notes. Drive sync is optional and encouraged for a copy on another machine. The supported sync setup uses Google Drive for desktop on macOS and `rclone bisync` on Linux. Both expose the vault at `~/.slopmeister/vault`. The Mac mirrors My Drive because shared drives remain streamed. Linux keeps rclone's login in its own protected file so scheduled sync does not depend on an unlocked password-manager app. [Document access](drive-access.md#sync-on-linux) owns the setup.

Each machine keeps independent Git history outside the synced vault. Histories never merge. Syncing a bare repository would permit concurrent metadata writes, while merging a shared history could alter notes during file synchronization. The Mac's history bundle can travel with Drive without putting Git metadata in the vault. [Vault version control](vault-version-control.md) owns commits, bundles, conflict recovery and lint.

## Remote sessions

Orca runs on each machine and owns the sessions executed there. A dispatcher may launch and inspect a configured remote host through SSH. Session state does not move between dispatchers. The operator's request and plot context select the executing machine. A backlog request without a plot uses only the dispatcher's configured plot.

[Remote dispatch](remote-dispatch.md) owns access, launch, status and recovery. [Phone access](phone-access.md) and [Orca](orca.md) own the two phone routes. Keep actual host names, keys, addresses and account details in local configuration and the owning context.

The Claude phone route is optional. Its installed launchd or systemd entry enables its doctor checks, including a broken entry that needs repair. An absent entry is not required by the home-install check. Repairs name only missing or changed required entries, so they do not enable declined integrations. On Linux, any configured history timer, Drive timer or phone route retains the lingering check.

## Secret requests

Each workstation holds the two tier tokens and the Home Assistant route in owner-only files. The operator installs them through the desktop app. No secret service runs on either workstation. The [host guide](../host/README.md) owns the Linux Home Assistant route, HTTPS and companion registration.

[Secret requests](1password-access.md) owns `op run`, tier setup, trust limits and the desktop route, which the operator can order in any session. Selected service actions retain their separate native approval and credential route, and each service write also waits for the operator's Home Assistant tap.

## Browser prerequisites

[Browser login](browser-login.md#route-and-setup) needs Google Chrome, Node and the pinned page tool from `task browser:install`. A Linux desktop with no monitor also needs `systemd-run` and `xvfb-run` for the private display. Workers drive their own persistent Chrome profiles and never touch the operator's Chrome. Onboarding never imports a client certificate without an order.

## The hosts file

`~/.config/slopmeister/hosts.json` names the machines of a setup and the one machine that runs each optional part. It is an Ansible inventory in JSON, so the [deployment tasks](../host/README.md) and the session clients read the same file. Copy [the example](../examples/hosts.json) and replace its names. Each optional part has one group, declared under `all` or beside it but not in both places, and its one host is the machine that runs the part. The `all` group itself may be left out, as Ansible allows. The Home Assistant and Grove deployments use no group of their own and deploy to every machine in `agent_hosts`. The group `board` names the machine of the [decision board](board.md). The group `bots` names the machine where the [Orca bots](orca.md#bots) run, so peer mail to a bot knows its host. A part with no group or no host is not set up. A machine without a hosts file has no part set up, whatever the modes of the folders above it. On a single machine, every group names that machine, and its entry carries `"ansible_connection": "local"` for a deployment to itself.

Each machine keeps its own copy of both files. A client refuses a hosts file, or an alias file once the hosts file names a machine for the part, that another account can write or replace through a folder on its way from the home folder, also through links, a damaged file, a file that is not a regular file, a link without a target and a part group with more than one machine or a nested group. The board's deploy task applies the same reader before it runs. It also refuses when another account can write or replace the settings file, the `host_vars` and `group_vars` beside the hosts file, each link on the way to them or a folder above any of them, because Ansible reads a machine's address from them. Keep both files at mode 600 in a folder only you can write. It never reads those as "not set up". Keep real host names and logins in these private files and out of the checkout.

## Grove

Grove serves Bloom pages from a Linux agent host through private tailnet HTTPS on port 8443. Slopmeister owns the visual skill, worktree publication choice, client and shared receive/cleanup code. The host runs the confined Caddy reader, protected runtime and cleanup timer.

There is no per-plot switch. A machine with Grove settings publishes the pages of every plot, from `/etc/slopmeister/grove.json` on Linux and `~/.config/slopmeister/grove.json` on a Mac. A machine without them keeps each page local.

The installed `/usr/local/bin/grove receive` accepts bounded UTF-8 HTML on stdin and prints one HTTPS URL with a random 128-bit filename. Both platform clients use this intake, so naming and retention have one owner. Linux calls it locally. Mac calls it through the pinned SSH route in `~/.ssh/slopmeister-remote.conf`. Mac settings at `~/.config/slopmeister/grove.json` name the explicit SSH alias as `host` and the expected HTTPS origin as `base_url`. The host's root-owned `/etc/slopmeister/grove.json` names `directory` and `base_url`.

The [host guide](../host/README.md#grove-operation-and-recovery) owns the confined server, reviewed runtime installation, timer, HTTPS route and live checks. It preserves Home Assistant and unrelated routes. Its on-host `host:grove:doctor` checks reviewed snapshot bytes, units and loopback response boundaries without a deployment.

`grove cleanup` removes pages older than seven days, then the oldest pages until managed HTML totals at most 64 MiB. This bounds page bytes, not all disk use. Publication cleans under the same lock. The hourly timer runs as the page owner. Interrupted-copy files are removed under the lock. Unsupported entries stay untouched and cause a diagnostic after ordinary cleanup. Publication refuses that state and returns the local path. Run `/usr/local/bin/grove cleanup` on the host to diagnose it, then resolve only entries you own. The worktree copy stays ignored and uncommitted. Unavailable hosting preserves it and reports the cause.
