# Ikarus

[![Checks](https://github.com/Ellebam/slop-meister/actions/workflows/check.yml/badge.svg)](https://github.com/Ellebam/slop-meister/actions/workflows/check.yml)
[![Release](https://img.shields.io/github/v/release/Ellebam/slop-meister?style=flat-square)](https://github.com/Ellebam/slop-meister/releases/latest)
[![MIT license](https://img.shields.io/badge/license-MIT-blue?style=flat-square)](LICENSE)

Ikarus is a command line program with instructions for coding agents. It runs many of them in parallel across your projects and computers, on macOS and Linux. Bots lead them, and a memory of notes grows with each task. You give it a task, such as a GitHub issue, and get a tested pull request.

[Install](#install) · [First task](#first-task) · [Docs](docs/README.md) · [Releases](docs/releases.md) · [Contributing](CONTRIBUTING.md)

Ikarus was formerly Slopmeister. The old `slop` command still works.

<picture>
  <source media="(max-width: 767px)" srcset="assets/live-view-phone.webp" width="390">
  <img src="assets/live-view.webp" width="838" alt="The live view with demo data. Five groups of agents in different colors on a dark background, each group is a project. Labels name the agents and mark the ones that need you. At the top the page counts how many agents need you, how much is done and how many work.">
</picture>

This is the optional [live view](host/ikarus/README.md) with demo data. Each light is an agent, each group a project.

## What you can do

- **Run many tasks at once.** Each task gets its own agent, branch and Git worktree, in one project or many. A worktree can have its own [ports and Docker services](docs/slots.md), so tests run side by side. `--host` starts a task on [another of your computers](docs/remote-dispatch.md). On 24 December 2026, 35 agents ran on one computer, 23 of them working at that moment.
- **Build a memory.** You set up a folder of notes once. Each agent reads the [notes of its project](docs/context-layer.md) and updates them when the task closes, so the next one knows more. An optional [weekly run](docs/weekly-sessions.md) lists recurring problems and proposes one improvement for you to accept.
- **Let bots manage.** You chat with a [bot](docs/orca.md#bots) that leads agents of several projects. It plans with you, starts agents, watches for stuck ones and checks finished work.
- **Let agents work alone.** An agent goes from plan to pull request and asks you when a real decision is open. To save time, routine tasks can go to a lighter model, and instructions have a [size limit](docs/budgets.md).
- **Choose models per role.** One agent builds, one checks, one does the final review. You [set tool and model](#choose-the-models) for each and change them whenever you want.

## Supported agents

Ikarus works with [Claude Code](https://code.claude.com/docs/en/setup), [Codex](https://developers.openai.com/codex/cli), [agy](docs/agy.md) and [OpenCode](docs/opencode.md). One is enough to look around. The full setup needs the first two. The last one is experimental and can build or run a bot.

<a id="try-it"></a>

## Install

You need macOS or Linux, Git and a signed-in [supported agent](#supported-agents). Running tasks needs [Orca](https://github.com/stablyai/orca), the app where the agents run, and the GitHub CLI. The repository holds the agent instructions.

```sh
git clone https://github.com/Ellebam/slop-meister.git
cd slop-meister
```

### Build from source

You need [Rust](https://rustup.rs) and a C compiler. On Ubuntu or Debian, `sudo apt install git curl build-essential` installs the rest.

```sh
cargo build --locked -p slop
ln -sf slop target/debug/ikarus
export PATH="$PWD/target/debug:$PATH"   # again in each new terminal
ikarus --version
```

### Use a ready file

Each release since 1.1.0 has a signed file for Apple silicon Macs and Linux x86-64. [Install or update from a release](docs/releases.md#install-or-update-from-a-release) has the commands. In release 1.1.0, type `slop` instead of `ikarus`. For other computers, build from source. No automatic test covers them.

## First task

Run this in the repository folder.

```sh
ikarus render
```

It writes the instructions into `dist/`, and links such as `AGENTS.md` lead there. Then start your agent in the same folder and type this.

```text
onboard me
```

The agent checks your computer, lists what is missing and asks before installing anything into your home folder. Then do this.

1. [Add your project](docs/context-layer.md#onboard-a-project). Set its [test command](docs/testing-rust.md#prove-a-delivery) and allow [pull requests](docs/plot-shape.md#declaration), which are off by default.
2. [Create a bot](docs/orca.md#bots) in Orca.
3. Tell the bot which issue to start, for example "Launch issue 12".

## One task in five steps

See [an example](docs/session-walkthrough.md).

1. **Plan.** The agent reads the issue and writes a plan. A second agent checks it.
2. **Build.** The agent builds the smallest working part, then the rest.
3. **Test.** The agent uses the result like a user and runs your tests.
4. **Review.** A second agent tests the change, and the first one repairs. `ikarus deliver` opens the pull request once your tests have passed.
5. **Merge.** You order the merge, or switch on automatic merges for a project.

## Choose the models

Set the two checking roles in `~/.config/slop/spine.toml`. The [shipped settings](assets/spine.toml) list the models.

```toml
[profile.default.support]        # checks the plan and the change
tool = "agy"

[profile.default.end_reviewer]   # does the final review
tool = "claude"
```

For the agent that builds, tell your bot or add `--tool` and `--model` to `ikarus launch`. Check the result.

```sh
ikarus spine resolve --plot example-app
```

## Limits and rights

- Agents run commands with the rights of your user account and without asking first, unless you [change the permissions](docs/permissions.md).
- There is no sandbox by default. A list of blocked commands stops actions like printing a stored token, but a script can get around it.
- Ikarus uses your accounts for the agent tools. [Security](SECURITY.md) has the details.
- Windows support is missing.

## Work on the code

`crates/` holds the Rust code, `assets/` the agent instructions and `examples/` settings to copy. Edit `assets/` and run `ikarus render` to update `dist/`. [Architecture](docs/architecture.md) explains each crate.

```sh
cargo test --locked -p slop-core      # one crate
cargo test --locked --workspace       # all Rust tests
```

On Linux, the workspace tests also need bubblewrap, Node and jq. [Contributing](CONTRIBUTING.md) has the full setup and the way to a pull request.

## License

[MIT](LICENSE).
