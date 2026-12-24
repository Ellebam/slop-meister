# Ikarus

[![Checks](https://github.com/Ellebam/slop-meister/actions/workflows/check.yml/badge.svg)](https://github.com/Ellebam/slop-meister/actions/workflows/check.yml)
[![Release](https://img.shields.io/github/v/release/Ellebam/slop-meister?style=flat-square)](https://github.com/Ellebam/slop-meister/releases/latest)
[![MIT license](https://img.shields.io/badge/license-MIT-blue?style=flat-square)](LICENSE)

Ikarus runs many coding agents in parallel over your projects and computers, with bots that lead them and a memory that grows with use. You give it a task, such as a GitHub issue, and get a tested pull request. It is a command line program for macOS and Linux.

[Install](#install) · [First task](#first-task) · [Docs](docs/README.md) · [Releases](docs/releases.md) · [Contributing](CONTRIBUTING.md)

Ikarus was formerly Slopmeister, and the old `slop` command still works.

<a href="assets/live-view.webp">
<picture>
  <source media="(max-width: 767px)" srcset="assets/live-view-phone.webp" width="390">
  <img src="assets/live-view.webp" width="100%" alt="The live view with demo data, a dark sky with five groups of lights. The green project is large in front. Behind it stand a bright center and the violet, orange, red and blue projects. Lights with long tails fly between them.">
</picture>
</a>

This is the optional [live view](host/ikarus/README.md) with demo data. Agents circle their project, and lights fly between them as they work.

## What you can do

- **Run many tasks at once.** Each task gets its own agent, branch and Git worktree across one or many projects. Worktrees can have their own [ports and Docker services](docs/slots.md) for parallel tests, and `--host` starts a task on [another of your computers](docs/remote-dispatch.md). On 24 December 2026, 35 agents ran on one computer, 23 working at that moment.
- **Build a growing memory.** You set up a notes folder once. Each agent reads its [project notes](docs/context-layer.md) and updates them when a task closes, so the next agent knows more. An optional [weekly run](docs/weekly-sessions.md) lists recurring problems and proposes one improvement for you to accept.
- **Manage through bots.** A [bot](docs/orca.md#bots) is an agent you chat with to lead agents across several projects. It starts them, watches for stuck ones and checks finished work.
- **Run agents autonomously.** Agents go from plan to pull request and ask you when a real decision is open. Tasks and their test services run in parallel, routine tasks can use a lighter model and instructions stay within a [size limit](docs/budgets.md).
- **Choose models per role.** One agent builds, one checks and one does the final review. Set each role's [tool and model](#choose-the-models) and change them any time.

## Supported agents

Ikarus works with [Claude Code](https://code.claude.com/docs/en/setup), [Codex](https://developers.openai.com/codex/cli), [agy](docs/agy.md) and [OpenCode](docs/opencode.md). One tool is enough to look around, while the full setup needs the first two so one can review the other. The last one is experimental and can build or run a bot.

<a id="try-it"></a>

## Install

You need macOS or Linux, Git and a signed-in [supported agent](#supported-agents). Running tasks also needs the GitHub CLI and [Orca](https://github.com/stablyai/orca), the app with the terminals for your agents.

```sh
git clone https://github.com/Ellebam/slop-meister.git
cd slop-meister
```

### Build from source

You need [Rust](https://rustup.rs) and a C compiler. On Ubuntu or Debian, run `sudo apt install git curl build-essential` for the rest.

```sh
cargo build --locked -p slop
ln -sf slop target/debug/ikarus
export PATH="$PWD/target/debug:$PATH"   # again in each new terminal
ikarus --version
```

### Use a ready file

Releases since 1.1.0 ship a signed file for Apple silicon Macs and Linux x86-64, with commands in [Install or update from a release](docs/releases.md#install-or-update-from-a-release). In 1.1.0, run `slop` instead of `ikarus`. On other computers, build from source. Automated tests do not cover them.

## First task

From the repository folder, render the agent instructions into `dist/`, where links such as `AGENTS.md` point.

```sh
ikarus render
```

Open your agent in the same folder and enter this prompt.

```text
onboard me
```

The agent checks your computer, lists anything missing and asks before installing it. Once onboarding finishes, follow these steps.

1. [Add your project](docs/context-layer.md#onboard-a-project), set its [test command](docs/testing-rust.md#prove-a-delivery) and allow [pull requests](docs/plot-shape.md#declaration), which are off by default.
2. [Create a bot](docs/orca.md#bots) in Orca.
3. Tell the bot which issue to start, such as "Launch issue 12". Ikarus prepares the worktree and rules, then starts an agent in Orca.

## One task in five steps

1. **Plan.** The agent reads the issue and writes a plan for a second agent to check.
2. **Build.** The agent builds the smallest working part, then the rest.
3. **Test.** The agent uses the result like a user and runs your tests.
4. **Review.** A second agent tests the change and the first repairs it. Once your tests pass, `ikarus deliver` opens the pull request.
5. **Merge.** You order the merge, or switch on automatic merges.

See a [full example](docs/session-walkthrough.md).

## Choose the models

Set the two checking roles in `~/.config/slop/spine.toml`, run `chmod 600` on the file and pick from the [model list](assets/spine.toml).

```toml
[profile.default.support]        # checks the plan and the change
tool = "agy"

[profile.default.end_reviewer]   # does the final review
tool = "claude"
```

For the building agent, tell your bot or pass `--tool` and `--model` to `ikarus launch`. Then check the result.

```sh
ikarus spine resolve --plot example-app
```

## Limits and rights

- Agents run commands with the rights of your user account and without asking first, unless you [change the permissions](docs/permissions.md).
- Agents run without a sandbox by default. A blocklist stops actions like printing a stored token, though a script can get around it.
- Ikarus uses your accounts for the agent tools, with details in [Security](SECURITY.md).
- Windows is not supported.

## Work on the code

`crates/` holds the Rust code, `assets/` the agent instructions and `examples/` settings to copy. Run `ikarus render` after editing `assets/`. [Architecture](docs/architecture.md) explains each crate.

```sh
cargo test --locked -p slop-core      # one crate
cargo test --locked --workspace       # all Rust tests
```

On Linux, workspace tests also need bubblewrap, Node and jq. See [Contributing](CONTRIBUTING.md) for the full setup.

## License

[MIT](LICENSE).
