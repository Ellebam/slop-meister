# Ikarus

[![Checks](https://github.com/Ellebam/slop-meister/actions/workflows/check.yml/badge.svg)](https://github.com/Ellebam/slop-meister/actions/workflows/check.yml)
[![Release](https://img.shields.io/github/v/release/Ellebam/slop-meister?style=flat-square)](https://github.com/Ellebam/slop-meister/releases/latest)
[![MIT license](https://img.shields.io/badge/license-MIT-blue?style=flat-square)](LICENSE)

Ikarus is a command line program with instructions for coding agents. When you give it a task for a Git repository, an agent works on the task on its own branch and a second agent tests the change. The result is a pull request. It runs on your computer, on macOS and Linux.

[Install](#install) · [First task](#first-task) · [Docs](docs/README.md) · [Releases](docs/releases.md) · [Contributing](CONTRIBUTING.md)

Ikarus was formerly Slopmeister. The old `slop` command still works.

<picture>
  <source media="(max-width: 767px)" srcset="assets/live-view-phone.webp" width="390">
  <img src="assets/live-view.webp" width="838" alt="The live view with demo data. Five groups of agents in different colors on a dark background, each group is a project. Labels name the agents and mark the ones that need you. At the top the page counts how many agents need you, how much is done and how many work.">
</picture>

This is the optional [live view](host/ikarus/README.md) with invented demo data. Each light is an agent, and each group is a project.

## What you get

- **Own worktree.** Each task gets its own branch and Git worktree. Several tasks can run at once.
- **Plan first.** The agent writes a plan before changing code and asks when a decision is open. Otherwise it goes on without waiting.
- **Test gate.** You set a test command for each project. `ikarus deliver` pushes the branch and opens the pull request, but refuses when that test did not run or failed.
- **Second agent.** A second agent checks the plan and tests the change. Its opinion does not block the pull request, but the project test does.
- **Fixed rules.** Each task gets a fixed copy of the project's rules, instructions and permissions.
- **Notes.** The agent keeps notes in a file in the worktree. After a restart, a new agent continues from them.

## Supported agents

Ikarus starts these tools. You install them and sign in.

- [Claude Code](https://code.claude.com/docs/en/setup)
- [Codex](https://developers.openai.com/codex/cli)
- [Antigravity](docs/agy.md)
- [OpenCode](docs/opencode.md), experimental

One is enough to look around. The full setup needs the first two. By default, the final review runs on a different tool than the one that wrote the change.

## Limits and rights

- Agents that Ikarus starts run commands with the rights of your user account and do not ask before each one, unless you [change the permissions](docs/permissions.md).
- There is no sandbox by default. A blocked command list stops actions like printing a stored token. Because it checks the start of a command, a script can get around it.
- The instructions tell an agent to merge only on your order. You can switch on automatic merges for a project.
- Ikarus uses your accounts and plans for the agent tools.
- Ikarus has no hosted service and sends no usage data to its makers. [Security](SECURITY.md) has the details.
- Windows is not supported.

<a id="try-it"></a>

## Install

You need macOS or Linux, Git and a signed-in [supported agent tool](#supported-agents). To run tasks, you also need [Orca](https://github.com/stablyai/orca), a separate app where the agents run, and the GitHub CLI. Clone the repository because it holds the agent instructions.

```sh
git clone https://github.com/Ellebam/slop-meister.git
cd slop-meister
```

### Build from source

You need [Rust](https://rustup.rs) and a C compiler. `rustup` picks the right version. On Ubuntu or Debian, `sudo apt install git curl build-essential` installs the rest.

```sh
cargo build --locked -p slop
ln -sf slop target/debug/ikarus
export PATH="$PWD/target/debug:$PATH"   # again in each new terminal
ikarus --version
```

### Use a ready file

Each release since 1.1.0 has a signed file for Apple silicon Macs and Linux x86-64. [Install or update from a release](docs/releases.md#install-or-update-from-a-release) has the commands to download, check and install it. For other Macs and Linux computers, build from source. No automatic test covers them.

## First task

Run this in the repository folder.

```sh
ikarus render
```

It writes the instructions into `dist/`. The repository already contains symbolic links to them, such as `AGENTS.md`. Then start your agent in the repository folder and type this.

```text
onboard me
```

The agent checks your computer, lists what is missing and asks before installing anything into your home folder. Then follow these steps.

1. [Add your project](docs/context-layer.md#onboard-a-project). Set its [test command](docs/testing-rust.md#prove-a-delivery) and allow [pull requests](docs/plot-shape.md#declaration), which are off by default.
2. [Create a bot](docs/orca.md#bots) in Orca. A bot is an agent that you chat with and that starts your tasks.
3. Tell the bot which issue to start, for example "Launch issue 12". The bot runs `ikarus launch` for you.

## One task in five steps

1. **Plan.** The agent reads the issue and the code and writes a plan. A second agent checks it.
2. **Build.** The agent builds the smallest working part first, then the rest.
3. **Test.** The agent uses the result like a user and runs the project test command.
4. **Review.** A second agent tests the same version. The agent fixes what is broken and opens the pull request.
5. **Merge.** By default, you read the report and order the merge. Then the agent removes the worktree.

[One session, start to finish](docs/session-walkthrough.md) shows an example.

## Folders

| Folder | Content |
| --- | --- |
| `assets/` | Agent instructions, skills, permissions and web pages |
| `crates/` | Rust code |
| `docs/` | Guides |
| `examples/` | Example settings to copy |
| `fixtures/` | Test data |
| `host/` | Guides for optional Linux services, and the browser tests |
| `taskfiles/` | Parts of `Taskfile.yml` |
| `xtask/` | Ikarus developer tools |

Edit `assets/`, not the generated `dist/`. [Architecture](docs/architecture.md) names each crate's task.

## Build and test

```sh
cargo build --locked -p slop
cargo test --locked -p slop-core      # one crate
cargo test --locked --workspace       # all Rust tests
```

On Linux, the workspace tests also need bubblewrap, Node and jq. `task check` runs every local check and needs the [full setup](CONTRIBUTING.md#set-up).

## License

[MIT](LICENSE).
