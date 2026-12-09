---
name: workstation
description: "Set up this Mac or Linux machine, diagnose a failed launch, agent CLI, Orca, login or system permission, and keep Claude Code, Codex, Orca and the installed tools current. Use it whenever one of those fails, when the operator says onboard me or set up this machine, and after an update."
---

# Workstation

Use this procedure from clone to dispatcher, or enter at Check for an existing installation. Both agent subscriptions and Orca are required. macOS and Ubuntu support the clients. Home Assistant and Grove need Linux. Both secret tiers resolve locally on macOS and Ubuntu. Keep machine facts and credentials outside this public checkout.

Run repository commands from `~/dev/slop-meister`. Reuse an existing checkout instead of cloning over it. Confirm the machine, the vault location or no vault, optional Drive sync and access to a Linux approval host. Use existing authorization. Before a home install, vault initialization, update or deployment without that authorization, show the exact targets and effects and obtain the operator's approval. Linux packages requiring root belong to the operator. Never run `sudo` there. Logins, device pairing and privacy consent also belong to the operator.

## Prepare the tools

On macOS, the operator installs [Homebrew](https://brew.sh), the 1Password desktop app, Tailscale and [Orca](https://onorca.dev). With setup authorized, install the command-line prerequisites:

```bash
brew install git go-task uv gh glab ripgrep python@3.14 shellcheck jq node
brew install --cask 1password-cli
curl -fsSL https://claude.ai/install.sh | bash
curl -fsSL https://chatgpt.com/codex/install.sh | sh
```

On Ubuntu, have the operator install Git, `gh`, `glab`, ripgrep, zsh, lsof, shellcheck, jq, Node.js 20 or later, curl, OpenSSL, Python 3.14 with venv support, the 1Password app and CLI, Tailscale and Orca's package. Ensure `python3` is at least 3.14 and `/usr/bin/systemd-inhibit` is present. The installed `op` and vault launchers also need Python 3.14 at `/usr/bin/python3.14` or `/usr/local/bin/python3.14`, independent of `PATH`. Orca's executable is `/usr/bin/orca-ide`, not the GNOME screen reader `/usr/bin/orca`. The platform contract is in `docs/agent-hosts.md`. Install the user-level tools after setup is authorized:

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

Run `bin/slopmeister workstation doctor --vault <absolute-vault>`. A plain vault needs `_system/`, Markdown notes and readable local content. Before tailoring notes or allowing agent note edits, obtain the intended initialization authority and run `task vault:init -- <absolute-vault>`. This creates the external history. Keep Git metadata out of the vault. Follow `docs/vault-version-control.md` for initialization, scheduled backup, first-run consent and recovery. After initialization, tailor the context and document conventions in the vault, not in this repository.

## Install the chosen home entries

Read `docs/home-install.md` and follow it in full. It owns the entry names, the optional groups, the central policy install and the memory switch-off.

## Secrets and optional Linux services

Use the two-tier secret route on both supported workstations. Follow `docs/1password-access.md` for account rights, private reference files and the operator-run `task op:setup` and `task op:approval` commands. Setup needs the operator's desktop 1Password login on each machine. It provides no unattended token transfer. Tier two follows the contract in that guide.

Follow `host/README.md` for the optional Ansible tools, private inventory/settings, reviewed Home Assistant deployment and its narrow approval route. The operator enrolls the machines and phone in Tailscale, enables MagicDNS and HTTPS certificates, and merges the example's narrow policy grants. Preserve unrelated routes. Home Assistant receives request metadata and decisions, never the 1Password tokens or resolved values.

The two tokens live in owner-only files under `~/.config/slopmeister/op` on each workstation. Agents run as that owner, so this is a guardrail for cooperative agents, not token isolation. Never read those files or put tokens in the checkout or chat. Complete the secret guide's tier-one, Approve, Deny, expiry and route-credential rejection checks with the operator.

The desktop integration is the second route, including a workstation without the optional Home Assistant host. The operator unlocks 1Password and enables CLI integration in Settings, Developer. Linux also needs system authentication and a running PolKit agent, as [1Password's app integration guide](https://www.1password.dev/cli/app-integration) explains. Only the operator can order `op desktop -- <command>`, and they can do so in any session. Follow `docs/1password.md` and never select the route silently.

Grove is optional Linux hosting for Bloom pages. Follow `host/README.md` and the Grove section of `docs/agent-hosts.md`. Grove settings publish every plot's pages on that machine, so set them up only where all plots may publish. Follow `docs/remote-dispatch.md` for the dedicated SSH route from a macOS client to the Linux services. Keep host aliases and access facts in private settings and the vault.

## Decision board

The decision board is optional. It holds the questions agents owe the operator, and the operator answers each one once. Ask whether the operator wants it, and whether answers on this computer are enough or the phone must work too. Skip this section otherwise. `docs/board.md` explains both modes and what each needs.

For answers on this computer only, set up the local board. It runs on this machine at `127.0.0.1` and needs no other machine.

1. Run `task board:start`, then `task board:status`, which prints its address.
2. Write `{"title": "Board test", "options": ["It works", "It does not work"]}` to a file in your scratch directory and post it with the `board` skill's `post` command and your own Orca Run. Give the operator the printed link. After the operator answers on that page, `pickup --board local` must print the answer.

For answers from the phone too, set up a remote board and Ikarus, its answer page, on a Linux machine. Ikarus is the private status page where the operator answers board questions under Decisions. The board and Ikarus may share one machine or use two.

1. On every machine that runs sessions, write its alias on one line to `~/.config/slopmeister/host`. Copy `examples/hosts.json` to `~/.config/slopmeister/hosts.json`, replace the example names, put the board's machine in the group `board` and the Ikarus machine in the group `ikarus`, run `chmod 600` on both files, `chmod 700` on their folder and `chmod go-w ~/.config`. `docs/agent-hosts.md` owns both files.
2. Follow the Decision board section of `host/README.md` for the settings, kept at mode 600 in a folder only you can write, the reviewed `task host:board:deploy` and the tailnet policy grant for port 8445. Set `decision_board_ikarus_origin` to the HTTPS address of Ikarus. Then follow its Ikarus section for `task host:ikarus:deploy` with `ikarus_board_origin` set to the HTTPS address of the board, the grant for port 8444 and, on each Mac, `task host:ikarus:mac:install`. Each deployment needs administrator rights on its machine and the operator's order.
3. Run `task host:board:doctor HOST_REVISION=<reviewed-commit>` on the board's machine and `task host:ikarus:doctor` on the Ikarus machine, and explain each failure with its line.
4. For each other machine, follow `docs/remote-dispatch.md` for its SSH route to the board's machine, and pair it in Orca on the board's machine under its alias.
5. Finish with one test question from each machine, as in step 2 of the local board, without `--board local`. The operator answers it in Ikarus Decisions on each device the settings name, and `pickup --board remote` must show the answer with its `answer.source`.

## Phone access and dispatch

Choose either or both phone routes in `docs/phone-access.md`. The Claude app uses the named phone-service entry above, after interactive Remote Control consent. Orca Mobile uses the pairing steps in Orca setup, with Relay and the optional faster tailnet path. Verify the phone away from Wi-Fi and record what remains unproven. Desktop login is still needed for Orca on either system.

Open Orca and add `~/dev/slop-meister` as a repository through its UI. Do not register `~/.slopmeister/sessions/` in Orca, because the launcher registers each directory session as its own folder, as the Orca guide says. Run Check and resolve launcher requirements before starting a dispatcher. A pending optional device check is not a verified feature. From an Orca terminal in the checkout:

```bash
task dispatch -- claude slopmeister-dispatcher
```

Use `codex` instead of `claude` for a Codex dispatcher. From another terminal or the Claude phone session, use `task dispatch -- --open claude slopmeister-dispatcher`. Confirm the dispatcher starts in the intended Orca workspace and answers a read-only request. `docs/session-walkthrough.md` explains the subsequent worker, testing and harvest steps. To add a real plot from the neutral examples, follow Onboard a project in `docs/context-layer.md`.

Orca bots are optional. Ask whether the operator wants a dispatcher bot and manager bots. If so, follow Bots in `docs/orca.md` on the machine that the `bots` group names, and confirm each bot answers a read-only request in its chat.

## Check and repair

Run `bin/slopmeister workstation doctor`, `codex doctor --json` and `claude doctor`. For a failed Codex launch, run its doctor in the affected workspace. Slopmeister reports `name`, `status`, `evidence` and `fix`. Explain each non-`ok` result with its evidence. `unknown` means the check could not answer. Do not manufacture account state to clear a result. Rechecking and `task tools` need no additional permission.

`bin/slopmeister workstation clean` lists agent leftovers with their sizes. It never touches Docker volumes or images, repositories, the vault or other application data. Run `--apply` only on the operator's order. The doctor's `disk` result names this command below 50 GB free.

If the doctor errors or contradicts observed behavior, read `slopmeister/workstation/doctor.py`, repeat its reads and diagnose the actual error. Propose the smallest corrected check or owning-document repair. After any fix, rerun the checks and report changed results and remaining operator checks.

## Read both machines

A local doctor or drift result covers only its own machine. When the operator asks a dispatcher or manager to check both, use peer mail, as the plot-session skill's `communicate.md` describes, to request the other machine's read. Name the exact read-only command and checkout commit, such as `bin/slopmeister workstation drift`, and ask only for counts, rule names and pass or fail. Never return live settings or saved approvals. A failed command, unavailable or unreadable input, missing reply or checkout mismatch is unknown, never a pass. Keep each host's result separate. The peer read grants no install, restart or connection setup.

## Updates

Updates arrive by pulling this repository and reinstalling the selected entries. On a clean checkout, inspect incoming changes, obtain any missing update authority, use `git pull --ff-only`, run `task tools`, check renders and inspect `task home:diff`. Reinstall only the intended names, preserving optional choices.

Check `HOMEBREW_NO_AUTO_UPDATE=1 brew outdated --json` on macOS or `apt list --upgradable` on Ubuntu, plus Codex's `updates.status` and Claude's update report. Compare the installed Orca version with the latest stable release from `gh release view --repo stablyai/orca --json tagName,isDraft,isPrerelease`, and report a failed read as unknown. Update only named tools with their updater: `HOMEBREW_NO_AUTO_UPDATE=1 brew upgrade <formula>`, `codex update`, `claude update` or `agy update`. Linux system-package updates belong to the operator. Orca and other desktop apps use their own updater. A failed launch after an update returns to Check. OpenCode and agy are optional (`docs/opencode.md`, `docs/agy.md`).
