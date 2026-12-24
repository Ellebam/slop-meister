<div align="center">

<picture>
  <source media="(max-width: 1099px)" srcset="assets/slopmeister-hero-phone.webp" width="420">
  <img src="assets/slopmeister-hero.webp" width="838" alt="Three small robots in a garden. An orange one digs: One builds. A blue one finds a bug with a magnifier: Another one checks. A third one in a straw hat holds out a finished box next to a cart with the sign main: You decide.">
</picture>

# Slopmeister

**Your agent says it's done. Is it?**

[![Checks](https://github.com/Ellebam/slop-meister/actions/workflows/check.yml/badge.svg)](https://github.com/Ellebam/slop-meister/actions/workflows/check.yml)
[![Release](https://img.shields.io/github/v/release/Ellebam/slop-meister?style=flat-square&color=35654d)](https://github.com/Ellebam/slop-meister/releases/latest)
[![MIT license](https://img.shields.io/badge/license-MIT-9b6639?style=flat-square)](LICENSE)

[Website](https://slopmeister.dev) · [Try it](#try-it) · [See one task](docs/session-walkthrough.md) · [Docs](docs/README.md) · [Newest release](https://github.com/Ellebam/slop-meister/releases/latest)

</div>

Slopmeister is a free toolkit for people who let **Claude Code** and **Codex** write their code. You give a task to a bot in a chat. One agent plans and builds it, other agents test and review it, and you decide what gets merged.

It is a terminal program, `slop`, with instructions for your agents. The chat and the agents run in [Orca](https://github.com/stablyai/orca), an app for your computer and phone.

## Why not just one agent?

An agent on its own is the only one who checks its work. That is like asking the rabbit to count the carrots. Four things differ here.

- **A plan first.** You see it and answer before anything is built.
- **Room to grow.** Every task gets its own branch and copy of the project, so several can run side by side.
- **A second look.** A fresh agent tests the result, then the other tool reviews it. When Claude builds, that is Codex. `slop` does not open the pull request after a failed test run. A review is advice.
- **Your rules.** Every agent starts with the rules, permissions and test commands of your project.

## Read this first

- By default, agents run commands with your user rights and **do not ask each time**. Some commands are blocked, like printing a stored password. You can [have risky ones checked first](docs/permissions.md).
- Anthropic and OpenAI can receive parts of your code. Google can too if you add its agent tool, [Antigravity](docs/agy.md).
- You use your own accounts and plans. Several agents use them up faster than one.
- Things still go wrong. The report names what failed and what nobody tested.

## Try it

For a first look you need macOS or Linux, Git, curl, a C compiler, [Rust](https://rustup.rs) and [Claude Code](https://code.claude.com/docs/en/setup), signed in. On Ubuntu or Debian start with `sudo apt install git curl build-essential`, on Fedora with `sudo dnf install git curl gcc`.

```sh
git clone https://github.com/Ellebam/slop-meister.git
cd slop-meister
cargo build --locked -p slop
export PATH="$PWD/target/debug:$PATH"   # again in each new terminal
slop render               # writes the instructions for your agents into dist/
claude "onboard me"       # or: codex "onboard me"
```

Claude asks if you trust this folder. Say yes, and it checks your computer, tells you what is missing and asks before installing anything.

No Rust or administrator rights? After `cd`, [install the finished program](docs/releases.md#install-or-update-from-a-release), return to the `slop-meister` folder and continue with `slop render`.

For real work you need the installed program, Claude Code, [Codex](https://developers.openai.com/codex/cli) and Orca, which an administrator installs on Linux. Then [add your own project](docs/context-layer.md#onboard-a-project), let your agent [create a bot](docs/orca.md#bots) for it in Orca and give the bot an issue.

> Launch issue 12 with Claude.

## How one task grows

<picture>
  <source media="(max-width: 1099px)" srcset="assets/five-steps-phone.webp" width="420">
  <img src="assets/five-steps.webp" width="838" alt="A task grows in five steps. 1 Plan: you say yes first. 2 Build: the small part first. 3 Test: it tries to break it. 4 Review: the other tool looks. 5 Harvest: you say merge.">
</picture>

1. **Plan.** The agent reads the issue and sends you a plan with any open questions. You answer.
2. **Build.** The smallest part that works comes first, then the rest.
3. **Test.** The agent uses the result like a user would and tries to break it. A fresh agent does the same.
4. **Review.** The other tool looks at the change. Real mistakes are fixed and tested again. Then the pull request opens.
5. **Harvest.** You try the result and say merge. The agent merges and tidies up.

[Follow a search box from the first message to the merge.](docs/session-walkthrough.md)

## Where to go next

- [Find the right guide](docs/README.md) for bots, passwords, your phone and more.
- [Help out](CONTRIBUTING.md) with a bug, an idea or a better sentence.

Free under the [MIT license](LICENSE), as is.
