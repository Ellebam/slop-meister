# Work on a remote agent host

You can run Slopmeister across multiple workstations. A **manager bot** (or standalone dispatcher) on one machine can launch, inspect, and steer workers on a paired remote machine over SSH and paired Orca environments. Every remote worker lives inside the remote host's own Orca runtime, and both machines remain full workstations.

The examples below use `agent-host` as the remote machine's [alias](agent-hosts.md#set-the-machine-alias). Replace it with your actual alias (used as both the SSH `Host` name and the paired Orca environment name).

[Agent machines](agent-hosts.md) · [The launcher](launcher.md) · [Orca and bots](orca.md)

## Access

Remote commands use a dedicated, owner-only SSH config at `~/.ssh/slopmeister-remote.conf` (typically on your Mac or bots host). Give each target its own explicit `Host <alias>` block. A final `Host *` block can supply shared defaults. It grants no target access. Keep all settings in this file. Both launchers refuse `Include` directives.

Every Slopmeister client checks that no group or other user can write `~/.ssh/slopmeister-remote.conf` or any parent directory back to home (including through symlinks, which must belong to you or root, while root-owned sticky directories like `/tmp` are accepted). Keep `~/.ssh` at mode `700` and `~/.ssh/slopmeister-remote.conf` at mode `600`.

The config pins a dedicated local private key, public-key auth only, IPv4, a verified host-key file, and no SSH agent, forwarding, or shared connections. Store the private key in 1Password and as a `0600` file on the controller, and place only its public key on `agent-host` prefixed with `from="<client-tailnet-IPv4>",restrict` (using the exact Tailscale IPv4, never a subnet, while preserving existing keys and any emergency key). After rebuilding a remote host, verify the new host-key fingerprint on its console before replacing the pin.

Create `~/.ssh/slopmeister-remote.conf` as an owner-only file, replacing every placeholder:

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

Verify the route without 1Password (it should exit `0` with no password or agent prompt):

```bash
ssh -F ~/.ssh/slopmeister-remote.conf agent-host true
```

> [!WARNING]
> LAN access with this key is intentionally refused. The key grants the controller's agents the remote account's full rights, including any configured `sudo` authority, and that account is not an isolation boundary. Native agent approvals still apply, and the key never grants `agent-host` access back to the controller. No credential file is copied between workstations by the launcher.

## Launching remote workers

Complete [workstation setup](../assets/skills/workstation/SKILL.md) on the target machine first (repositories, logins, `zsh`, optional vault, and a Slopmeister checkout with its [home link](home-install.md) installed). Admit your controller to the target's SSH port in your Tailscale policy ([host HTTPS policy](../host/README.md#home-assistant-and-private-https) does not grant SSH). The remote checkout supplies each worker's fixed configuration, delivery evidence, and claim records.

Hidden external worktrees prevent Orca from showing agent status rows. The launcher enables visibility automatically when it registers a repo. For pre-existing repos, run `orca-ide repo set --repo path:<absolute-repository> --external-worktree-visibility show` on the remote host.

Your manager bot (or a direct launch) passes `--host <alias>` and quotes remote `~` paths so the local shell does not expand them. A bot's `--managed-by bot:<name>` resolves automatically across paired Orca environments when the bot lives on one paired host:

```bash
task plot-session -- '~/.slopmeister/checkout' slopmeister slopmeister-123-example \
  --host agent-host --managed-by bot:Lead --tool codex --issue-id 123 < kickoff.md

task slot:up -- '<remote-repository>' <plot> <name> \
  --host agent-host --managed-by bot:Lead --tool claude --issue-id <ticket> < kickoff.md
```

Use `--tool claude`, `--tool codex`, or `--tool agy` (unless the remote host sets it to [ask first](permissions.md)). Pass `slot:up` only for planets declaring slot resources. File paths such as notes or handoffs refer to the remote host. Preflight checks SSH, the remote checkout, and the running remote Orca runtime before allocating anything (never auto-starting Orca).

To test a trusted receiver without installing it, add `--remote-binary /absolute/path/to/slop` with `--host` on that launch. Both preflight and launch run that executable over the usual SSH route. Use an owned path with only letters, digits, dots, underscores, slashes and hyphens. The worker keeps its installed release pin. Omit the option for the installed receiver.

After confirmed delivery, a remote launch prints one `plot-session: delivered` line, including for `--directory`. With `slop --json launch`, check `result.confirmed` and `result.workspace` instead. Preflight alone does not confirm delivery.

A remote Claude worker uses the [Claude account](claude-accounts.md) selected in the remote host's Orca. Disconnecting SSH never stops the worker because its terminal belongs to the remote Orca runtime.

## Status and operator input

A bot or dispatcher reads local Orca and each paired remote host separately, tagging every row with its host alias. Use `/Applications/Orca.app/Contents/Resources/bin/orca` on macOS and `/usr/bin/orca-ide` (with `XDG_RUNTIME_DIR=/run/user/$(id -u)`) on Linux.

From a paired controller:

```bash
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

Only an explicit operator order or a [manager's permitted send](../assets/skills/launch-agent/SKILL.md#manage-sessions) allows typing into a remote terminal ([automatic context recovery](../assets/skills/launch-agent/dispatcher.md#automatic-context-redispatch) uses `--redispatch` and never types into terminals):

```bash
"$orca" terminal send --environment agent-host --terminal term_123 \
  --text='The exact operator text' --enter
```

Confirm the terminal handle on that host immediately before sending, use `--text=...` so prompts starting with `--` stay intact, report which host and worker received the text, and never retry an uncertain send blindly. Agent-to-agent messages use [peer mail](../assets/skills/launch-agent/communicate.md) instead.

### Set up the reverse pairing

Pair machines in Orca Settings under [Remote Orca Servers](https://www.onorca.dev/docs/remote-servers). Create a separate client grant for each direction you need while keeping existing phone and server grants. Generate an access link on `agent-host`, add it on your controller under the exact alias `agent-host`, and verify status, screen read, and one operator-ordered send before relying on it. If a sandboxed CLI reports a valid pairing file as unreadable, retry through native approval instead of re-pairing.

Treat pairing tokens as high-privilege credentials (keep them out of chat, logs, and Git). If pairing is down, inspect `agent-host` directly from its desktop, Orca Mobile, or over SSH. To revoke access later, remove only that client's grant under **Shared Server Access** on the serving host and confirm it disconnects.

## Using a remote host directly

You can always open `agent-host` directly in Orca Mobile or at its desktop and work with bots or terminals there. All workers started on `agent-host` appear in its Orca regardless of which machine launched them, and GitHub's `agent:claimed` label keeps issues visible across hosts (though it is not a distributed lock).

If you run a standalone dispatcher directly on `agent-host` without bots, use its Quick Command or run:

```bash
cd ~/.slopmeister/checkout
task dispatch -- --open claude --host-name
```

Use `codex --host-name` for Codex.

## Recover on the owning machine

A failed preflight leaves no worktree or claim behind. A launch that stops before it changes task state reports `remote launch refused:` with the remote reason, so fix that cause and retry. A request with a wrong field reports `remote launch refused: invalid request:` and names that field. From slot reservation onward, a failure reports `uncertain_mutation:` with the reason a local caller reads and what exists on the remote host, or `no workspace`. Start failures add a locally built retry command (keeping `--host` and the issue, and omitting pinned-only flags). Feature refusals keep their short codes. Bare `uncertain_mutation` means the reply was lost or malformed, so the remote may have changed state. If SSH drops after launch begins or the launch reports `uncertain_mutation`, inspect `agent-host`'s Orca and remote claim records before retrying. Never treat an SSH timeout as proof that nothing started.

Keep `--host agent-host` on every remote retry, redispatch, or abandonment, and pass `agent-host` paths. Run [claim reconciliation](issue-claims.md) and [slot release](slots.md) on the owning machine itself. No recovery command grants permission to stop a worker, delete work, or close an issue.

If you use a standalone dispatcher and update the checkout, open a fresh replacement with `task dispatch -- --open <tool> <name>`, confirm delivery, and keep the old handoff before retiring the old terminal.

## Reboot and network limits

After `agent-host` reboots, Orca, `agy`'s keyring, and 1Password wait for a desktop login (the Linux Claude phone service can come back earlier with lingering). If a VPN blocks the tailnet path while LAN still answers, fix the VPN route or connect directly from Orca Mobile instead of loosening the SSH key's IP restriction.

## Update Orca without stopping workers

To upgrade Orca on a remote Linux host on operator order without interrupting live workers:

1. Record the installed version, architecture, active agent rows, worker PIDs and start times, and the `orca-daemon-*` user unit. Confirm the app and daemon run as separate user units.
2. Download the stable `.deb` package and matching `latest-linux.yml` (or `latest-linux-arm64.yml`) from [Orca releases](https://github.com/stablyai/orca/releases) into an owner-only temp directory.
3. Verify the package SHA-512 (`openssl dgst -sha512 -binary <package> | openssl base64 -A`) against the exact entry under `files`, then inspect `dpkg-deb --field <package> Package Version Architecture` and package scripts.
4. Dry-run `apt-get --simulate --no-remove install -- <absolute-package>`. Stop if it removes a package, upgrades another installed package, or would interrupt the terminal daemon. Recheck the checksum immediately before running the authorized `sudo apt-get install --yes --no-remove -- <absolute-package>`.
5. Keep `orca-daemon-*` running. If a protocol change starts a second daemon for new terminals, keep the old daemon until its workers finish. Verify the actual unit configuration first, and if `orca-ide-app.service` manages the app, restart only that unit once. Never guess a service name, signal workers, replace pairing, or reboot.
6. With `XDG_RUNTIME_DIR=/run/user/$(id -u)`, wait for `orca-ide status --json` to report the new `appVersion` and a reachable runtime, then verify the same worker rows, PIDs, and start times survived (a running app unit alone does not prove runtime recovery). If worker rows do not return, keep the live daemon and workers untouched, inspect app-service and daemon diagnostics, and report verification as incomplete. Do not repeat the restart or change recovery routes without an operator order. Remove only your temporary downloads.
