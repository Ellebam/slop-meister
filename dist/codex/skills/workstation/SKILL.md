---
name: workstation
description: "Set up this Mac or Linux machine, diagnose a failed launch, agent CLI, Orca, login or system permission, and keep Claude Code, Codex, Orca and the installed tools current. Use it whenever one of those fails, when the operator says onboard me or set up this machine, and after an update."
---

# Workstation

Use this procedure from clone to dispatcher, or enter at Check for an existing installation. Both agent subscriptions and Orca are required. macOS and Ubuntu support the clients. Home Assistant and Grove need Linux. Both secret tiers resolve locally on macOS and Ubuntu. Keep machine facts and credentials outside this public checkout.

Run repository commands from `~/dev/slop-meister`. Resolve document paths below from that checkout, not from the source, symlink or copied skill directory. Reuse an existing checkout instead of cloning over it. Confirm the machine, the vault location or no vault, optional Drive sync and access to a Linux approval host. Google Drive is encouraged but optional. Use existing authorization. Before a home install, vault initialization, update or deployment without that authorization, show the exact targets and effects and obtain the operator's approval. Linux packages requiring root belong to the operator. Never run `sudo` there. Logins, device pairing and privacy consent also belong to the operator.

## Prepare the tools

On macOS, the operator installs [Homebrew](https://brew.sh), the 1Password desktop app, Tailscale and [Orca](https://onorca.dev). With setup authorized, install the command-line prerequisites:

```bash
brew install git go-task uv gh glab ripgrep python@3.14 shellcheck jq
brew install --cask 1password-cli
curl -fsSL https://claude.ai/install.sh | bash
curl -fsSL https://chatgpt.com/codex/install.sh | sh
```

On Ubuntu, have the operator install Git, `gh`, `glab`, ripgrep, zsh, lsof, shellcheck, jq, curl, OpenSSL, Python 3.14 with venv support, the 1Password app and CLI, Tailscale and Orca's package. Ensure `python3` is at least 3.14 and `/usr/bin/systemd-inhibit` is present. The installed `op` and vault launchers also need Python 3.14 at `/usr/bin/python3.14` or `/usr/local/bin/python3.14`, independent of `PATH`. Orca's executable is `/usr/bin/orca-ide`, not the GNOME screen reader `/usr/bin/orca`. The platform contract is in `docs/agent-hosts.md`. Install the user-level tools after setup is authorized:

```bash
curl -LsSf https://astral.sh/uv/install.sh | sh
sh -c "$(curl -fsSL https://taskfile.dev/install.sh)" -- -d -b ~/.local/bin
curl -fsSL https://claude.ai/install.sh | bash
curl -fsSL https://chatgpt.com/codex/install.sh | sh
```

Merge `export PATH="$HOME/.local/bin:$PATH"` into `~/.zshenv` once, preserving its other settings. The launcher uses a zsh login shell even when the account uses another shell. On macOS, also put `$(brew --prefix python@3.14)/libexec/bin` on that path so `python3` selects the supported interpreter. Verify `python3 --version`, `task --version`, `uv --version`, `~/.local/bin/claude --version` and `~/.local/bin/codex --version` from a fresh terminal. Resolve a Python version failure before running Slopmeister.

The operator signs in through `claude auth login`, `~/.local/bin/codex login` and `gh auth login` in their own terminal. Complete the tools' workspace trust prompts. GitLab users follow `docs/gitlab.md`: prepare `~/.config/slopmeister/glab.env` with their two reference variables and mode `0600`, then use `task glab:login` through the authorized secret route. Inspect existing Git identity, then have the operator choose their name and email if absent. Do not copy another user's identity, create login fixtures or report an untested login as working.

## Clone and check

For a new checkout:

```bash
git clone https://github.com/Ellebam/slop-meister.git ~/dev/slop-meister
cd ~/dev/slop-meister
task tools
bin/slopmeister render --check
```

`task tools` creates the locked development environment. The committed renders supply both tools' instructions and skills. Start `claude` or `codex` here and say "onboard me". Invoke `/workstation` or `$workstation` if discovery did not select this skill.

For an existing installation, run the checks below first and repair the reported gaps instead of repeating setup.

## Prepare the vault

The vault is optional. Without one, skip this section. With no selected vault and no vault history, the doctor reports no vault set up. Use an existing local Markdown vault, or copy `examples/vault/` to an absent destination outside the checkout. Never overwrite an existing vault. An existing vault needs `knowledge/` for scoped search. Use `~/.slopmeister/vault` as the directory or a link to the real folder. `SLOPMEISTER_VAULT` selects another location. If Drive is selected, follow `docs/drive-access.md` and complete the first mirror or sync before initializing history. On Linux this needs rclone 1.74.2 or newer, installed by the operator from [rclone's packages](https://rclone.org/downloads/).

Run `bin/slopmeister workstation doctor --vault <absolute-vault>`. A plain vault needs `_system/`, Markdown notes and readable local content. It needs no Drive or history to be inspected. Before tailoring notes or allowing agent note edits, obtain the intended initialization authority and run `task vault:init -- <absolute-vault>`. This creates the external history. Keep Git metadata out of the vault. Follow `docs/vault-version-control.md` for initialization, scheduled backup, first-run consent and recovery. After initialization, tailor the context and document conventions in the vault, not in this repository.

## Install the chosen home entries

Read `docs/home-install.md` and follow it in full. It owns the entry names, the optional groups, the central policy install and the memory switch-off.

## Secrets and optional Linux services

Use the two-tier secret route on both supported workstations. Follow `docs/1password-access.md` for account rights, private reference files and the operator-run `task op:setup` and `task op:approval` commands. Setup needs the operator's desktop 1Password login on each machine. It provides no unattended token transfer. Tier one resolves at once. Tier two requires the operator to order the command as `op tier-two -- <command>`, a required `SECRET_ASK_REASON`, and approval of that request in Home Assistant.

Follow `host/README.md` for the optional Ansible tools, private inventory/settings, reviewed Home Assistant deployment and its narrow approval route. The operator enrolls the machines and phone in Tailscale, enables MagicDNS and HTTPS certificates, and merges the example's narrow policy grants. Preserve unrelated routes. The host guide owns deployment commands, credential bootstrap and verification. Home Assistant receives request metadata and decisions, never the 1Password tokens or resolved values.

The two tokens live in owner-only files under `~/.config/slopmeister/op` on each workstation. Agents run as that owner, so this is a guardrail for cooperative agents, not token isolation. Never read those files or put tokens in the checkout or chat. Complete the secret guide's tier-one, Approve, Deny, expiry and route-credential rejection checks with the operator.

The desktop integration is the second route, including a workstation without the optional Home Assistant host. The operator unlocks 1Password and enables CLI integration in Settings, Developer. Linux also needs system authentication and a running PolKit agent, as [1Password's app integration guide](https://www.1password.dev/cli/app-integration) explains. Only the operator can order `op desktop -- <command>`, and they can do so in any session. Follow `docs/1password.md`. Do not clear the launcher marker or select the route silently. Selected service actions retain their separate native approval and private-profile setup. See `docs/service-actions.md`.

Grove is optional Linux hosting for Bloom pages. Follow `host/README.md` and the Grove section of `docs/agent-hosts.md`. Enable publication only for plots with the intended permission. Follow `docs/remote-dispatch.md` for the dedicated SSH route from a macOS client to the Linux services. Keep host aliases and access facts in private settings and the vault.

## Decision board

The decision board is optional. Ask whether the operator wants one page for agent questions, also on the phone, and which Linux machine runs it. Skip this section otherwise. Read `docs/board.md` for what the board does and what its machine needs.

1. On every machine that runs sessions, write its alias on one line to `~/.config/slopmeister/host`. Copy `examples/hosts.json` to `~/.config/slopmeister/hosts.json`, replace the example names, put the board's machine in the group `board`, run `chmod 600` on both files, `chmod 700` on their folder and `chmod go-w ~/.config`. `docs/agent-hosts.md` owns both files.
2. Follow the Decision board section of `host/README.md` for the settings, kept at mode 600 in a folder only you can write, the reviewed `task host:board:deploy` and the tailnet policy grant for port 8445. The deployment needs administrator rights on the board's machine and the operator's order.
3. On the board's machine, run `task host:board:doctor HOST_REVISION=<reviewed-commit>` and explain each failure with its line.
4. For each other machine, follow `docs/remote-dispatch.md` for its SSH route to the board's machine, and pair it in Orca on the board's machine under its alias.
5. Finish with one test question from each machine. Write `{"title": "Board test from <alias>", "options": ["It works", "It does not work"]}` to a file in your scratch directory and post it with the `board` skill's `post` command and your own Orca Run. Give the operator the printed link and wait for the notice. `pickup` must then print the operator's answer. Where the settings name a device, post one more test question for each named device and answer it from that device, and `pickup` must show `answer.source` `"mac"` or `"phone"` for it. An answer without that field proves only the sign-in. A machine without a hosts file must instead print that no decision board is set up.

Report the sign-in from the phone and the notice mail as checked only after this test question passed on that machine.

## Phone access and dispatch

Choose either or both phone routes in `docs/phone-access.md`. The Claude app uses the named phone-service entry above, after interactive Remote Control consent. Orca Mobile uses the pairing steps in Orca setup, with Relay and the optional faster tailnet path. Verify the phone away from Wi-Fi and record what remains unproven. Desktop login is still needed for Orca on either system.

Open Orca and add `~/dev/slop-meister` as a repository through its UI. Create `~/.slopmeister/sessions/` if absent and register it as a folder, as the Orca guide requires for directory sessions. Run Check and resolve launcher requirements before starting a dispatcher. A pending optional device check is not a verified feature. From an Orca terminal in the checkout:

```bash
task dispatch -- claude slopmeister-dispatcher
```

Use `codex` instead of `claude` for a Codex dispatcher. From another terminal or the Claude phone session, use `task dispatch -- --open claude slopmeister-dispatcher`. Confirm the dispatcher starts in the intended Orca workspace and answers a read-only request. Issue dispatch needs a separate operator request. `docs/session-walkthrough.md` explains the subsequent worker, testing and harvest steps. To add a real plot from the neutral examples, follow Onboard a project in `docs/context-layer.md`.

## Check and repair

Run `bin/slopmeister workstation doctor`, `codex doctor --json` and `claude doctor`. For a failed Codex launch, run its doctor in the affected workspace. Slopmeister reports `name`, `status`, `evidence` and `fix`. Explain each non-`ok` result with its evidence. `unknown` means the check could not answer. Do not manufacture account state to clear a result. Rechecking and `task tools` need no additional permission.

If the doctor errors or contradicts observed behavior, read `slopmeister/workstation/doctor.py`, repeat its reads and diagnose the actual error. Propose the smallest corrected check or owning-document repair. After any fix, rerun the checks and report changed results and remaining operator checks.

## Read both machines

A local doctor or drift result covers only its own machine. When the operator asks a dispatcher or manager to check both, use peer mail, as the plot-session skill's `communicate.md` describes, to request the other machine's read. Name the exact read-only command, checkout commit and required clean state. Use `bin/slopmeister workstation drift` for installed configuration and project its result to counts, central-declared rule names and pass or fail. Never return live settings or saved approvals. A failed command, unavailable or unreadable input, missing reply or checkout mismatch is unknown, never a pass. Keep each host's result separate. The peer read grants no install, restart or connection setup. Ask for the one named policy install only when the operator wants that machine repaired.

## Updates

Updates arrive by pulling this repository and reinstalling the selected entries. On a clean checkout, inspect incoming changes, obtain any missing update authority, use `git pull --ff-only`, run `task tools`, check renders and inspect `task home:diff`. Reinstall only the intended names, preserving optional choices.

Check `brew outdated --json` on macOS or `apt list --upgradable` on Ubuntu, plus Codex's `updates.status` and Claude's update report. Update only named tools with their updater: `brew upgrade <formula>`, `codex update` or `claude update`. Linux system-package updates belong to the operator. Orca and other desktop apps use their own updater. A failed launch after an update returns to Check. OpenCode remains an optional client, see `docs/opencode.md`.
