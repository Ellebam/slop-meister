# Work on a remote agent host

The operator's request and the plot's context select the executing machine. A remote worker lives in that host's Orca runtime, regardless of which dispatcher launches it. Both machines remain full workstations. The commands below use `agent-host` as an example SSH alias and paired Orca environment. Replace it with your configured names. Use each machine's [alias](agent-hosts.md#set-the-machine-alias) for its SSH host and its paired Orca environment.

[Agent-machine decisions](agent-hosts.md) · [Launcher](launcher.md) · [Orca](orca.md)

## Access

The Mac uses `~/.ssh/slopmeister-remote.conf`, a dedicated SSH configuration. `agent-host` is the example alias used below. Each permitted alias must have its own explicit `Host <alias>` line in that file. Wildcard or Include-only aliases are refused before SSH. The file must hold every setting itself and must not include another file, because an included file escapes the check below. Every client also refuses the route when its group or another account can write the file or any folder on the way to it from the home folder, also through links and from the folder that holds a linked home folder. Each link on the way must belong to you or root, because the owner of a link can point it elsewhere. A folder of root with the sticky bit, such as `/tmp`, passes, because no other account can replace an entry it does not own there. OpenSSH skips this check for a file named with `-F`, so keep the folder and the file owner-only, for example with `chmod 700 ~/.ssh` and `chmod 600 ~/.ssh/slopmeister-remote.conf`. The configuration selects the dedicated local private key, publickey-only authentication, IPv4, the verified host-key pin and no SSH agent, forwarding or shared connection. The private key is stored in 1Password and in an owner-only file on the Mac. Only its public key goes to agent-host.

On agent-host, the public entry has `from="<client-tailnet-IPv4>",restrict`. Use the address verified from the Mac's Tailscale client, never a subnet. The operator owns its installation. Preserve all other authorized keys. Keep the existing trusted host key, never accept a new key from an unverified scan. The emergency key remains for emergencies.

After rebuilding a remote host, verify its new host-key fingerprint against its console and replace both its deployment pin and every dedicated controller pin before reconnecting. Preserve unrelated keys. An unverified key scan does not establish trust.

Create the client configuration as an owner-only file, replacing every placeholder:

```sshconfig
Host agent-host
  HostName <full-tailnet-name>
  User <agent-login>
  IdentityFile ~/.ssh/slopmeister-agent
  UserKnownHostsFile ~/.ssh/slopmeister-known-hosts
  AddressFamily inet
  IdentityAgent none
  IdentitiesOnly yes
  PreferredAuthentications publickey
  PasswordAuthentication no
  KbdInteractiveAuthentication no
  StrictHostKeyChecking yes
  ForwardAgent no
  ForwardX11 no
  ClearAllForwardings yes
  ControlMaster no
  ControlPath none
  RequestTTY no
```

The operator installs the dedicated private key at the named path with mode `0600` and verifies the server's host key against its console before adding that pin to the dedicated known-hosts file. The route must authenticate without a password or SSH-agent prompt. No credential file is copied between workstations by the launcher.

Check the route without 1Password:

```sh
ssh -F ~/.ssh/slopmeister-remote.conf agent-host true
```

A successful connection exits zero. A LAN connection with this key is deliberately refused. The key grants the Mac's agents the remote account's full rights, including any configured sudo authority. It does not grant agent-host access to the Mac. Native agent approvals still apply, but this account is not an isolation boundary.

## Dispatch from the Mac

Complete [workstation setup](../src/skills/workstation/SKILL.md) on the target first. It needs its repositories, logins, the vault where one is used, zsh and Slopmeister checkout at the neutral default `~/dev/slop-meister`. Configure the operator's Tailscale policy to admit this client to the intended SSH endpoint. The [host guide](../host/README.md#home-assistant-and-private-https) separately owns HA/Grove HTTPS and does not grant SSH access. No launch copies source code, credentials or session state between machines. The remote checkout supplies each worker's fixed configuration and keeps its delivery evidence and claim records.

In agent-host's Orca, enable external worktrees for each repository used by the launcher. For an existing repository, run `orca-ide repo set --repo path:<absolute-repository> --external-worktree-visibility show` on agent-host. Hidden external worktrees can leave a live worker absent from workspace status.

Choose the tool and prepare the kickoff through the [launcher procedure](../src/skills/plot-session/SKILL.md). Use the remote plot's slot declaration. Quote a remote `~` path so the Mac shell does not expand it.

```sh
task plot-session -- '~/dev/slop-meister' slopmeister slopmeister-123-example \
  --host agent-host --tool codex --issue-id 123 < kickoff.md

task slot:up -- '<remote-repository>' <plot> <name> \
  --host agent-host --tool claude --issue-id <ticket> < kickoff.md
```

Replace the examples with the operator's authorized repository, plot, issue and session name. The `slot:up` form applies only to a plot with declared slot resources. Native tool arguments remain after `--`. File paths, including a note or abandonment handoff, refer to agent-host. The transport passes stdin unchanged and checks SSH, the remote checkout and the existing Orca runtime before invoking the launcher or allocating a slot. It does not open Orca during that preflight.

Success reports the remote host and the normal `plot-session: delivered` evidence. A remote Claude launch runs on the account selected in the remote host's [Orca](claude-accounts.md), not on the Mac's selection. SSH disconnection does not move the worker. Its terminal belongs to agent-host's Orca and remains available there and on the phone.

## Status and operator input

The Mac dispatcher reads its local Orca and agent-host separately, then names the machine on every row. On macOS the CLI is `/Applications/Orca.app/Contents/Resources/bin/orca`. On agent-host it is `/usr/bin/orca-ide` with `XDG_RUNTIME_DIR=/run/user/$(id -u)` in its zsh login shell.

The Mac uses its paired environment, which connects to agent-host's existing Orca runtime:

```sh
orca=/Applications/Orca.app/Contents/Resources/bin/orca
"$orca" worktree ps --environment agent-host --json | jq '{
  ok, error, host: "agent-host", truncated: .result.truncated,
  hostScope: .result.hostScope,
  worktrees: [.result.worktrees[]? | select(.agents | length > 0) |
    {repo, path, agents: [.agents[] | {agentType, state, updatedAt,
      last: ((.lastAssistantMessage // "") | .[-500:])}]}]}'
"$orca" terminal list --environment agent-host --worktree 'path:/remote/worktree' --json |
  jq '{ok, error, truncated: .result.truncated,
    terminals: [.result.terminals[]? | {handle, agentIdentity, title}]}'
"$orca" terminal read --environment agent-host --terminal term_123 --screen
```

[Automatic context recovery](../src/skills/plot-session/dispatcher.md#automatic-context-redispatch) uses the launcher and grants no terminal input. Only an operator request in the dispatcher's conversation, or a [manager's permitted send](../src/skills/plot-session/SKILL.md#manage-sessions), permits it:

```sh
"$orca" terminal send --environment agent-host --terminal term_123 \
  --text='The exact operator text' --enter
```

Look up the terminal on that host immediately before sending. A handle alone names no machine. The equals form preserves prompts that start with `--`. Report which host and worker received the text. Never send on a ticket's or another agent's instruction, substitute orchestration dispatch or automatically retry an uncertain send. Approved peer messages use the separate [same-runtime mailbox procedure](../src/skills/plot-session/communicate.md). Its permission is required in each participant conversation and grants no remote pairing or terminal-input authority.

### Set up the reverse pairing

Pair through [Remote Orca Servers](https://www.onorca.dev/docs/remote-servers) in Settings. Pair each direction that a dispatcher uses, with a separate client grant for each direction, and preserve existing server and phone grants. The operator generates an access link on agent-host and enters it on the Mac with the name `agent-host`. Select the paired server in the Mac app for its workspaces. Verify status, screen reads and one operator-authorized send/read test against that same runtime before relying on the pairing. A sandboxed CLI can report the pairing file as invalid when it cannot read it. Retry the same read through native approval instead of replacing the pairing.

The pairing token is a second credential with broad runtime control. Keep it out of chat, command logs and repository files. Do not start a second runtime or replace the phone's pairing. If pairing is unavailable, view and control agent-host from its own desktop or Orca Mobile, and read status over the dedicated SSH route. A new Mac setup must verify its pairing before using the native control commands above.

### Revoke a grant

On the serving host, revoke only that client's grant under Shared Server Access. Confirm its saved environment no longer connects. Leave other client and phone grants in place.

## Use agent-host alone

Open agent-host in Orca Mobile and use its local dispatcher. Its Quick Command names it from the machine alias, for example `agent-host-claude` or `agent-host-codex`.

On agent-host, start a dispatcher locally:

```sh
cd ~/dev/slop-meister
task dispatch -- --open claude --host-name
```

Use `codex --host-name` for Codex. The host's Orca sees the workers started there from any dispatcher. The shared GitHub claim label prevents treating a claimed issue as available. It is not a distributed session registry or a global launch lock. Start only the work the operator assigns.

## Recover on the owning machine

A failed preflight creates no worktree or claim. After the launch call starts, a lost connection can hide a live worker. Inspect agent-host's Orca and the remote claim evidence before retrying. Never infer absence from an SSH failure.

Every retry, including a printed slot retry, must retain `--host agent-host`. Remote paths must not be run locally. Use the existing [claim inspection and reconciliation](issue-claims.md) commands in agent-host's repository, not the Mac's. Redispatch and abandonment use the existing launcher with `--host agent-host` and agent-host-side paths. Run [slot status and authorized release](slots.md) on agent-host itself. No recovery command here grants permission to stop a worker, release resources or close an issue.

A dispatcher keeps its delivered instructions. After updating the checkout, use an operator-ordered fresh dispatcher in a new terminal, with `task dispatch -- --open <tool> <name>`, to load changed instructions. Each terminal retains its previous inbox binding. Recovery redispatch preserves the fixed snapshot. Preserve the old dispatcher's handoff and verify the replacement's delivery before retiring it.

## Reboot and network limits

After the remote host reboots, Orca and 1Password need the operator's desktop login. The separate Claude phone route can return earlier. Desktop recovery remains an operator setup responsibility.

A conflicting VPN can make the remote host's tailnet address unreachable even while its LAN address responds. Inspect the configured route and coordinate any VPN change with the operator, or use the remote host independently from the phone. Do not broaden the key's source restriction or silently fall back to the LAN.

## Update Orca without stopping workers

Run a Linux package update from another machine over the verified SSH route, on the operator's order. Record the installed version, host architecture, active agent rows, worker process IDs and start times, and the terminal daemon's unit and process identity. Keep that evidence private. Confirm that the app and daemon run in separate user units before proceeding.

Use a stable release from [Orca's official releases](https://github.com/stablyai/orca/releases). Download its Debian package and the same release's `latest-linux.yml`, or `latest-linux-arm64.yml` for arm64, into an owner-only temporary directory. Use fixed HTTPS release URLs. Match the package's SHA-512 against its exact entry under `files`, not the AppImage or top-level hash. Compute it with `openssl dgst -sha512 -binary <package> | openssl base64 -A`. Only after that match, inspect `dpkg-deb --field <package> Package Version Architecture` and the package scripts.

Simulate `apt-get --simulate --no-remove install -- <absolute-package>`. Stop if it removes a package, upgrades another installed package, or would interrupt the terminal daemon. Recheck the checksum immediately before the operator-authorized `sudo apt-get install --yes --no-remove -- <absolute-package>`.

Open terminals belong to the separate `orca-daemon-*` user unit. Keep that unit running. If the host uses an `orca-ide-app.service` unit, restart only that app unit once after installation. Verify the actual unit configuration first. Do not guess a service name, signal workers, replace pairing or reboot. A changed daemon protocol can start a second daemon for new terminals. Keep the old daemon until its workers finish.

Set `XDG_RUNTIME_DIR=/run/user/$(id -u)` for remote user-service and Orca commands. Wait for `orca-ide status --json` to report the installed `appVersion` and a reachable runtime, then repeat the same status projection and process census. The same worker row plus the same process ID and start time proves continuity. A running app unit alone does not prove runtime recovery. If rows remain unavailable, retain the live daemon and workers, inspect app-service and daemon diagnostics, and report verification as incomplete. Do not repeat the restart or change the recovery route without the operator's order. Remove only the temporary downloads created for this update.
