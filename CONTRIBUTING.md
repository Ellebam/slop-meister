# Contributing

This page shows where things are, how to build and test, and what a pull request needs. The [README](README.md) explains what Ikarus is.

A small fix goes straight into a pull request, and a text fix needs no build. Before a bigger change, [open an idea](https://github.com/Ellebam/ikarus/issues/new?template=idea.yml) and say which problem it solves. Report a [bug](https://github.com/Ellebam/ikarus/issues/new?template=bug.yml) as an issue, but a security problem only through the [private form](SECURITY.md).

## The folders

| Folder | What is in it |
| --- | --- |
| `crates/` | The Rust program. `crates/slop` connects the commands and holds their tests. [Architecture](docs/architecture.md) says what each crate does. |
| `assets/` | The instructions for agents in `skills`, `plots` and `home`, the allowed and blocked commands in `permissions.toml`, the web pages in `web` |
| `docs/` | The guides |
| `host/` | The optional services and the browser tests |
| `xtask/`, `taskfiles/` | Tasks for developers |

`dist/`, `CLAUDE.md`, `AGENTS.md`, `.claude/skills` and `.agents/skills` come from `target/debug/ikarus render` or link to its output. Change the source in `assets/` instead, [build](#build), run that command and stay within the [size limits](docs/budgets.md).

## Build

Fork the repository, clone your fork and make a branch. You need Git, a C compiler and Rust from [rustup](https://rustup.rs), which reads the right version from `rust-toolchain.toml`.

```sh
cargo build --locked --bin ikarus
target/debug/ikarus --version
```

<a id="set-up"></a>

## Run the tests

Test the crate you change. The crate that builds the program is still called `slop`.

```sh
cargo test --locked -p slop-core
```

GitHub runs all checks on your pull request, so you can stop here. To run them yourself, also install [Task](https://taskfile.dev), ShellCheck, jq, Node at the version in [host/.node-version](host/.node-version) and, on Linux, bubblewrap and Zsh.

`task check` stops without a private file of words that must never appear in the project, such as your computer name. [Private identifier patterns](docs/context-layer.md#private-identifier-patterns) explains it. These lines create one with a made-up word and leave an existing file alone.

```sh
(
    umask 077
    set -C
    mkdir -p ~/.config/slopmeister
    cd ~/.config/slopmeister || exit
    [ -e private-patterns ] ||
        { echo '[m]ade-up-private-name' > private-patterns && chmod 600 private-patterns; }
)
```

Then install the browser for the page tests and run everything.

```sh
npm --prefix host ci --ignore-scripts
(cd host && npx playwright install --with-deps chromium)
task check
```

`task check` runs `task lint`, `task quality`, `task test:portable` and `task host:test`. [Testing](docs/testing.md#which-command) says what each one checks.

## What a pull request needs

- **One small change** with a test that fails without it. The [test rule](assets/skills/implement/SKILL.md#test-purpose) says when a test is worth adding. For a refusal, also test that nothing changed.
- **A description** of what changes for a user and how you tested it.
- **Nothing private.** Leave names, addresses and passwords out of code, examples, commits and the pull request. Tests use a temporary home folder and made-up data, never your own services or logins.
- **Green checks.** A pull request from a fork runs the Linux checks, but not the macOS job.

For Rust code, these rules also count.

- Crates use each other only through the `api` module. `task lint` refuses a dependency that is not on its list. Without Task, run `cargo run --locked -p xtask -- graph`.
- Shared types are in `slop-core`, test helpers in `slop-testkit`.
- Start other programs with the process helpers in `slop-core`, which limit time and output. Never write a secret to a log.
- Delete code your change makes useless. Do not add an abstraction with only one caller. Comment why, not what changed.

Maintainers find the signed builds and the hotfix drill in [Rust testing](docs/testing-rust.md#rust-candidate) and the releases in [Releases](docs/releases.md#publishing).
