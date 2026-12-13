<div align="center">

![Two mechanical gardeners plant code seedlings and inspect their harvest in a small farm workshop](assets/slopmeister-hero.webp)

# Slopmeister

*Plant a task. Inspect the harvest.*

**A workflow framework where coding agents earn their merge.**

[![Checks](https://github.com/Ellebam/slop-meister/actions/workflows/check.yml/badge.svg)](https://github.com/Ellebam/slop-meister/actions/workflows/check.yml)
[![Release](https://img.shields.io/github/v/release/Ellebam/slop-meister?style=flat-square&color=35654d)](https://github.com/Ellebam/slop-meister/releases)
[![MIT license](https://img.shields.io/badge/license-MIT-9b6639?style=flat-square)](LICENSE)

[What it is](#what-it-is) · [How it works](#how-it-works) · [Get started](#get-started) · [Walkthrough](docs/session-walkthrough.md) · [Documentation](docs/README.md)

</div>

## What it is

Slopmeister gives your coding agents a repeatable way to plan, build, verify, and ship work across **Claude Code**, **Codex**, and **Antigravity (`agy`)**.

Instead of babysitting a single chat window, you talk to **bots** in [Orca](docs/orca.md). Each bot owns a group of projects, launches isolated worker sessions for your tasks, tracks their progress, and brings back tested pull requests. Every worker runs in its own Git worktree (an isolated checkout with its own branch), follows fixed project rules, and gets checked by a second tool before anything merges.

## How it works

### Three layers and one knowledge vault

Suppose you want to add a search box to a shop app. A launched worker receives three inputs:

- **Global rules:** shared habits for every session, such as keeping changes small, verifying behavior, and asking before risky actions.
- **A plot:** your project's own rules, permissions, and test commands (for example, whether agents may commit or push).
- **A kickoff:** the short brief for this one task, such as "Add a search box to the shop."

If you keep a separate Markdown **vault**, the worker looks up project facts, runbooks, and past decisions there instead of relying on tool-specific chat memory.

[![Global rules, project plot and task kickoff reach one worker. The vault supplies project knowledge.](assets/three-layers.svg)](assets/three-layers.svg)

[Follow the search-box task from your first message to merge.](docs/session-walkthrough.md)

### Who works on a task

Slopmeister puts **bot management first**. You talk to project bots in Orca, and each bot launches and manages its own workers:

- **Manager bots** own one or more plots. Tell a bot which issues to tackle and which tool to use. It prepares each kickoff, launches workers in their own worktrees, relays your answers, checks finished results, and reports back when work is ready for you.
- **Workers** build one task each inside a dedicated worktree and follow a ten-step workflow (the **spine**): plan, independent plan review, test-first implementation, local QA, independent diff review, fixes, and handoff.
- **Hypergrowth** lets a bot settle routine plan decisions and accept verified work on your behalf within the limits you set. Turn it on or off in the bot's chat with `"hypergrowth on"` or `"hypergrowth off"` ([Hypergrowth](src/skills/plot-session/hypergrowth.md)).
- **Council mode** asks the default model of Claude Code, Codex, and `agy` to grade one plan, diff, design, or draft from 1 to 10 in a single table, read-only ([council](src/skills/council/SKILL.md)).

Each bot is defined as a short Markdown job file in `plots/home/orca/bots/` plus the shared rules in `plots/home/orca/bots/bot.md`. `bin/slopmeister render` compiles each bot's `SOUL.md` and settings, and `task home:install` puts them in `~/.orca/bots/`. See [Orca bots](docs/orca.md#bots) for the full setup.

Prefer to work without bots? The standalone `task dispatch` terminal launcher is still available as a fallback, and `task plot-session` can launch any worker directly.

### Three supported tools

Slopmeister treats **Claude Code**, **Codex**, and **Antigravity (`agy`)** as supported tools, each with clear boundaries on this branch:

| Tool | Worker | Reviewer | Council | Notes and limits |
|---|---|---|---|---|
| **Claude Code** | All plots | Plan & diff (with test guide) | Yes | Required base tool. Supports ask-first and unattended plots, proof sessions, weekly sessions, and service actions. |
| **Codex** | All plots | Plan & diff (with test guide) | Yes | Required base tool. Supports ask-first and unattended plots, proof sessions, and service actions. |
| **Antigravity (`agy`)** | Unattended plots (`target.unattended = true`) | Plan & diff (read-only, on request) | Yes (all plots) | Optional in preflight. Uses Google's Gemini models on plan quota (never paid credits). Refuses service-action plots, agreements over 24 KB, proof/weekly sessions, and running a step-6 test guide. See [Antigravity CLI](docs/agy.md). |

[OpenCode](docs/opencode.md) is also available as an experimental worker option.

## Get started

### Prerequisites

You need **macOS or Ubuntu** with **Git**, **Orca**, **Claude Code**, **Codex**, **1Password**, and **Tailscale**. Claude Code, Codex, and Orca are required. **Antigravity (`agy`)** is optional and can be added whenever you want Gemini workers, reviews, or council grades.

Your agent installs and checks the remaining prerequisites for you through the [workstation skill](src/skills/workstation/SKILL.md).

### 1. Clone the repository

Choose any folder. The commands below use an example. If you move the checkout later, [repair the link](docs/home-install.md) from the new folder.

```bash
git clone https://github.com/Ellebam/slop-meister.git ~/dev/slop-meister
cd ~/dev/slop-meister
```

Fork the repository if you plan to store your own plots and bot definitions. Keep private machine names, customer details, and credentials outside the checkout.

### 2. Set up your workstation

Run `claude` once after signing in so its one-time theme and security prompts finish before your first worker launch. Then start `claude` or `codex` inside this directory and say **"onboard me"** (or invoke `/workstation` or `$workstation`).

The [workstation skill](src/skills/workstation/SKILL.md) guides you step by step through prerequisites (`src/workstation-tools.toml`), your optional vault, named home-configuration groups (`task home:install -- core policy`, `bots`, `services`, `orca` or `--all`) with a changed-vs-unchanged summary and zero writes on repeat runs, logins, Orca setup, and optional Linux services. It explains each change before making it, and leaves account sign-ins, device pairing, and OS permissions in your hands. Installing the home configuration also turns off private chat memory in Claude Code and Codex so the vault stays your single source of truth.

During `task home:install`, Codex launches and `host-meter` runs, Slopmeister also re-approves enabled hooks of Codex plugins that already have a saved approval in that Codex home (including new events from those plugins) through Codex's own config interface, printing one line per approval. The risk is that harmful code in an update to an already-approved plugin runs with your user rights without manual review. Turn off a hook in Codex `/hooks` to stop that hook, or disable or remove the plugin with `codex plugin remove <plugin>@<marketplace>` to stop automatic approval for the plugin, see [Codex plugin hook warnings](docs/codex-plugin-hooks.md).

The checkout already includes rendered instructions and skill links, so a fresh session can run onboarding before anything is installed into your home folder.

### 3. Set up your Orca bots and launch a task

1. Follow [Plots and bots](src/skills/workstation/plots-and-bots.md) to choose plots and write jobs.
2. Create the bots in Orca on the machine in your [hosts file](docs/agent-hosts.md#the-hosts-file). Link this checkout under **Skills**.
3. Render and [install](docs/home-install.md) each job. If you installed first, repeat the bot install now.
4. Open a bot's chat in Orca and ask what is open, then tell it which issue and tool (`claude`, `codex`, or `agy`) to launch. A successful launch reports `plot-session: delivered` with the worker's worktree and evidence.

See [Orca bots](docs/orca.md#bots) for bot configuration details, or [walk through a complete task](docs/session-walkthrough.md) from start to merge. If you prefer a standalone dispatcher terminal instead of bots, run `task dispatch -- claude slopmeister-dispatcher` in Orca.

## Where project knowledge lives

The vault is optional. Without one, workers use only the repository and its docs. With one, every session reads and updates durable project knowledge in one shared Markdown folder.

Start by copying [the example vault](examples/vault/) to a location outside this checkout (default: `~/.slopmeister/vault`), then follow onboarding to enable its external Git history before agents edit notes. A local folder works on its own. **Google Drive** is optional and handy if you share notes across machines ([Drive access](docs/drive-access.md)).

Each project gets a short index at `fields/<plot>/CONTEXT.md` that points workers straight to the right notes. Keep private facts in your vault or local config, never in this repo. [Context and ownership](docs/context-layer.md) explains the boundary and the built-in private identifier scanner.

## Add your own plot

Three neutral examples show the main project shapes:

- **[example-app](plots/example-app/):** a code project with isolated port/Docker **slots**, a [Compose example](examples/app/docker/docker-compose.slot.yml), and a project-specific skill.
- **[example-client](plots/example-client/):** injected rules and selected read/write service actions, with agent commits denied by default.
- **[example-notes](plots/example-notes/):** freeform research and vault work without a code repository.

Follow [Onboard a project](docs/context-layer.md#onboard-a-project) to add your own. Run `task plot -- --list` to inspect all declared plots and templates.

## Approvals, pages, and your phone

- **Two-tier secrets:** On macOS and Ubuntu, 1Password secrets run through Slopmeister's masked `op` wrapper. Tier one resolves immediately using a local service account. Tier two requires your explicit approval tap in Home Assistant for the exact command. You can also order the 1Password desktop app route for any single command ([Secret requests](docs/1password-access.md)).
- **Browser login:** Workers can sign into authorized websites inside dedicated, isolated Chrome profiles under the same secret-tier rules ([Browser login](docs/browser-login.md)).
- **Decision board:** An optional place where you answer each agent question once. Agents post questions there first and pick up answers by number. A local board runs on your computer with its own page. For a remote board, open **Decisions** in Ikarus on your phone or computer to review screenshots and answer. Without a board, agents ask in chat ([Decision board](docs/board.md)).
- **Ikarus:** An optional live page that shows your agent sessions as a small space scene and holds the board's Decisions view. It runs on Linux, and a Mac can send its own sessions to it ([Ikarus](host/ikarus/README.md)).

[![Ikarus shows agent sessions as lights grouped by plot, with the Decisions panel open on a board question, its recommendation and its options.](assets/decision-board.png)](assets/decision-board.png)

- **Phone access and monitoring:** Talk to your bots and inspect workers from **Orca Mobile** (over Tailscale with Orca Relay fallback) or start a direct Claude session via the Claude app ([Phone access](docs/phone-access.md)). Install [Context Meter](https://github.com/Ellebam/orca-context-meter) (`orca plugin install Ellebam/orca-context-meter`) to see how full each agent's context window is.
- **Linux host services:** Home Assistant approvals, Grove (private HTTPS hosting for HTML explainers), Ikarus and its remote board backend run on Linux. Grove's pinned binary targets x86-64 ([Host setup](host/README.md)).

## Updates and limits

Tested versions are tagged on [GitHub Releases](https://github.com/Ellebam/slop-meister/releases) ([Release maintenance](docs/releases.md)). To update, pull this repository, review what changed, and reinstall your selected home entries following [Updates](src/skills/workstation/SKILL.md#updates). Running workers keep their launch-time instructions until you start a fresh session or order a [rule reload](docs/launcher-recovery.md#reload-rules).

Slopmeister is shared **as is** under the [MIT license](LICENSE). It relies on your own subscriptions, accounts, and decisions. Automated tests do not prove live logins, phone pairing, TLS certificates, or real approval delivery, so verify those during onboarding.

Want to contribute or customize Slopmeister? Edit the sources under `src/` and `plots/`, regenerate `dist/` with `bin/slopmeister render`, and run `task check`. See [Contributing](CONTRIBUTING.md), [Testing](docs/testing.md), and the [Documentation index](docs/README.md).
