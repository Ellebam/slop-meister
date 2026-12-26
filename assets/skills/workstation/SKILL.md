---
description: "Onboard me, set up, update or diagnose agent tools, logins and launch failures on Mac or Linux."
---

# Workstation

Use this procedure from setup to dispatcher, or enter at Check for an existing installation. Both agent subscriptions and Orca are required. macOS and Linux support the clients. Home Assistant and Holodeck need Linux. Both secret tiers resolve locally on macOS and Ubuntu. Keep machine facts and credentials outside this public checkout. `assets/workstation-tools.toml` is the single list of required and optional daily tools, features, install commands and sign-ins. Do not keep or invent a second list.

Run repository commands from your main checkout. You can keep it in any folder. Reuse an existing checkout instead of cloning over it. Confirm the machine, the vault location or no vault, optional Drive sync and access to a Linux approval host. Use existing authorization. Before a home install, vault initialization, update or deployment without that authorization, show the exact targets and effects and obtain the operator's approval. For Linux packages requiring root give the operator one exact command and never run `sudo`. Without administrator rights follow `docs/agent-hosts.md` and name what stays off. Logins, device pairing and privacy consent also belong to the operator.

## Prepare the tools

Use `assets/workstation-tools.toml` for the selected features. On macOS use the approved package sources and vendor installers. On Linux check `/usr/bin/systemd-inhibit` and use `/usr/bin/orca-ide` for Orca. Check the selected clients. Preserve existing settings when adding `~/.local/bin` to the login path. Verify the installed release with `ikarus --version` and check the selected clients in a fresh terminal.

The operator signs in through `claude auth login`, `~/.local/bin/codex login` and `gh auth login`, and runs `claude` once so its one-time theme and security prompts finish before the first worker launch. Complete workspace trust prompts. GitLab users follow `docs/gitlab.md` (`~/.config/slopmeister/glab.env` mode `0600`, then the approved sign-in procedure). Inspect Git identity and let the operator set name and email if missing. Never copy another user's identity or report an untested login as working.

## Clone and check

Use the clone in which you were started. Clone `https://github.com/Ellebam/ikarus.git` only at an absent destination. Run `ikarus config check` and `ikarus render --check` there. If `~/.local/bin/ikarus --version` fails, follow First install in `docs/releases.md` before the home install, also after a source build. Only changes to Ikarus itself follow `CONTRIBUTING.md`.

## Settings folder

Settings are in `~/.config/ikarus`. If the computer has only `~/.config/slop`, use that folder for every path below that starts with `~/.config/ikarus`. Never create the new folder beside it, because then the old settings no longer count.

## Prepare the vault

The vault is optional. Skip this section without one. Use an existing local Markdown vault (with `_system/`) or copy `examples/vault/` to an absent destination outside the checkout. Never overwrite an existing vault. Point `~/.slopmeister/vault` (or `SLOPMEISTER_VAULT`) at it and set `paths.cellar` in `~/.config/ikarus/config.toml`. For Drive sync, follow `docs/drive-access.md` and finish the first mirror before initializing history (Linux needs rclone 1.74.2+ from [rclone.org](https://rclone.org/downloads/)).

Run `ikarus doctor --cellar <absolute-vault>`. Before agent note edits, obtain approval and run `ikarus cellar init <absolute-vault>` (`docs/vault-version-control.md`), keeping Git metadata out of the vault. Tailor context and conventions in the vault, not in this repository.

## Install the chosen home entries

On an existing workstation, `ikarus onboard --adopt-existing` reviews host, board, vault and session paths and writes only under `~/.config/ikarus/`. Adding `--headless` confirms those settings without a prompt. Review `ikarus install --diff` separately.

Follow `docs/home-install.md`. Name targets and get the operator's yes before `ikarus install <managed-path>`, `ikarus install --all`, `ikarus cellar init <vault>` or updates. Only the install of a merged build by a manager needs none where the project text allows it ([routine steps](../merge/SKILL.md#routine-steps)). Review `ikarus install --diff` first. Onboarding can write managed files, including during `ikarus onboard --step bots`. Confirm the targets before it runs. Verify with `ikarus doctor` and `ikarus install drift`. Keep the backup. To restore it, run `ikarus install --rollback <managed-path>` with the original path relative to the home directory.

The `session-permissions` row shows effective Claude and Codex modes, denies and hook trust. `context-meter` is optional for compaction-count redispatch, while manual `--redispatch` works without it.

## Secrets and optional Linux services

Ask if the user wants 1Password and phone approvals. If not, skip this section. Otherwise follow `docs/1password-access.md` for account rights, private reference files and operator-controlled setup and approval checks. Setup needs the operator's desktop 1Password login on each machine. It provides no unattended token transfer. Tier two follows the contract in that guide.

Follow `host/README.md` for the existing managed Home Assistant service and its narrow approval route. The operator enrolls the machines and phone in Tailscale, enables MagicDNS and HTTPS certificates, and merges the example's narrow policy grants. Preserve unrelated routes. Home Assistant receives request metadata and decisions, never the 1Password tokens or resolved values.

The two tokens live in owner-only files under `~/.config/slopmeister/op` on each workstation. Agents run as that owner, so this is a guardrail for cooperative agents, not token isolation. Never read those files or put tokens in the checkout or chat. Complete the secret guide's tier-one, Approve, Deny, expiry and route-credential rejection checks with the operator.

The desktop integration is the second route, including a workstation without the optional Home Assistant host. The operator unlocks 1Password and enables CLI integration in Settings, Developer. Linux also needs system authentication and a running PolKit agent, as [1Password's app integration guide](https://www.1password.dev/cli/app-integration) explains. Only the operator can order `op desktop -- <command>`, and they can do so in any session. Follow `docs/1password.md` and never select the route silently.

Holodeck is optional Linux hosting for hologram pages. Follow `host/README.md` and the Holodeck section of `docs/agent-hosts.md`. Holodeck settings publish every planet's pages on that machine, so set them up only where all planets may publish. Follow `docs/remote-dispatch.md` for the dedicated SSH route from a macOS client to the Linux services. Keep host aliases and access facts in private settings and the vault.

## First agent browser

Only when the operator picked browser automation during onboarding, do this with or without the secret route, also while the doctor's `agent-browser` result says `optional` or `not set up`. Follow Open the first agent browser in `docs/agent-hosts.md`.

## Decision board

The decision board is optional. It holds the questions agents owe the operator, who answers each one once. Ask whether the operator wants it, and whether answers on this computer are enough or the phone must work too. Skip this section otherwise. `docs/board.md` explains both modes.

For answers on this computer only, set up the local board on `127.0.0.1`.

1. Run `ikarus board start`, then `ikarus board status`, which prints its address.
2. Write `{"title": "Board test", "options": ["It works", "It does not work"]}` to a scratch file and post it with `ikarus board post --board local --run bot:setup < <file>`. Give the operator the printed link. After the answer, `ikarus board pickup --run bot:setup --number <number> --board local` must print it.

For answers from the phone too, set up a remote board and the Star Map on Linux. The Star Map is the private status page where the operator answers board questions under Decisions. Both may share one machine.

1. Write each session machine's alias to `~/.config/ikarus/host` and copy `examples/hosts.json` to `~/.config/ikarus/hosts.json` with the board's machine in group `board` and the machine for the Star Map in group `ikarus`, using the group format in `docs/agent-hosts.md`. Use the paths here for `ikarus`. Keep both files owner-only.
2. Follow the sections for the Decision board and the Star Map in `host/README.md`, including the tailnet policy grants and the approved Mac setup. In both deployment commands set `HOST_INVENTORY="$HOME/.config/ikarus/hosts.json"`. Each deployment needs administrator rights and the operator's order.
3. Run the service checks for the board and the Star Map with `HOST_REVISION=<reviewed-commit>` on their machines, and explain each failure with its line.
4. Give each other machine its SSH route to the board's machine with `docs/remote-dispatch.md`, and pair it in Orca there under its alias.
5. Post one test question from each machine as above, without `--board local`. The operator answers it in the Decisions panel of the Star Map on each named device, and `pickup --board remote` must show the answer with its `answer.source`.

## Set up Orca

Follow [Planets and bots](plots-and-bots.md) on the chosen machine. Check phone access and dispatch, then set up the user's planets. Run the bot step with the user's choices, from creation through the chat check. Keep the shared permission choice separate. For **Undo full permission**, go straight to the reversal in that guide.

## Check and repair

Run `ikarus doctor`, `codex doctor --json` and `claude doctor` (for a failed Codex launch, run its doctor in that workspace). Read the evidence for each check. Treat missing checks and failed reads as unknown. During onboarding offer optional features once. Record the choices, resolve required problems and selected options, and report what works and what remains off. Never manufacture account state to clear a result.

`ikarus install clean` previews legacy files and settings that need review. Preserve edited files and links. Use `--apply` only on the operator's order after reviewing the preview.

If the doctor errors or contradicts observed behavior, repeat its read-only checks and diagnose the actual error. Propose the smallest corrected check or owning-document repair. After any fix, rerun the checks and report changed results and remaining operator checks.

## Read both machines

A local doctor or drift result covers only its own machine. When the operator asks a dispatcher or manager to check both, use peer mail, as the launch-agent skill's `communicate.md` describes, to request the other machine's read. Name the exact read-only command and checkout commit, such as `slop install drift`, and ask only for counts, rule names and pass or fail. Never return live settings or saved approvals. A failed command, unavailable or unreadable input, missing reply or checkout mismatch is unknown, never a pass. Keep each host's result separate. The peer read grants no install, restart or connection setup.

## Updates

Inspect the intended release and obtain any missing update authority. Use `ikarus update --to <verified-digest>`. Check the version, `ikarus doctor` and `ikarus install --diff` before any approved reinstall. Preserve optional choices. For an authorized binary rollback use `ikarus update --rollback` and verify the previous version and checks.

Check `HOMEBREW_NO_AUTO_UPDATE=1 brew outdated --json` on macOS or `apt list --upgradable` on Ubuntu, plus Codex's `updates.status` and Claude's update report. Compare the installed Orca version with the latest stable release from `gh release view --repo stablyai/orca --json tagName,isDraft,isPrerelease`, and report a failed read as unknown. Update only named tools with their updater: `HOMEBREW_NO_AUTO_UPDATE=1 brew upgrade <formula>`, `codex update`, `claude update` or `agy update`. Linux system-package updates belong to the operator. Orca and other desktop apps use their own updater. On a Linux host with live workers update Orca only as "Update Orca without stopping workers" in `docs/remote-dispatch.md` says. A failed launch after an update returns to Check. OpenCode and agy are optional (`docs/opencode.md`, `docs/agy.md`).
