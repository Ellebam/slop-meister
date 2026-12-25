# Contributing

This page explains how to report a problem and how to send a change. The [README](README.md) explains what Ikarus is and how to build it.

## Report something

- **Bug.** [Open a bug report](https://github.com/Ellebam/ikarus/issues/new?template=bug.yml). Say what you did, what you expected and what happened. Leave out passwords, private names and private paths, because issues are public.
- **Security problem.** [Use the private report form](https://github.com/Ellebam/ikarus/security/advisories/new), not an issue. [SECURITY.md](SECURITY.md) says what to include.
- **Idea.** [Open an idea](https://github.com/Ellebam/ikarus/issues/new?template=idea.yml) before you write a lot of code. Say which problem it solves.

## Send a change

For a text change, edit the file and open a pull request without a build. To change the program, follow these steps.

1. Fork the repository, clone your fork and make a branch.
2. Build the program and run the tests for the part you change. You need Git, Rust from [rustup](https://rustup.rs) and a C compiler. Rustup reads the Rust version from `rust-toolchain.toml`.

   ```sh
   cargo build --locked --bin ikarus
   target/debug/ikarus --version
   cargo test --locked -p slop-core
   ```

   The crate that builds the program is still called `slop`. Replace `slop-core` with the crate you change.
3. Make one small change with a test that fails without it.
4. Open a pull request. Say what changes for a user and how you tested it. Pull requests from a fork run the Linux checks. The macOS job does not run for a fork.

## Where things are

| You want to change | Look in |
| --- | --- |
| A program command | The crate that owns it in `crates/`. [Architecture](docs/architecture.md) lists the crates. `crates/slop` connects the commands, and its tests are in `crates/slop/tests`. |
| An agent instruction | `assets/skills`, `assets/plots` and `assets/home` |
| Allowed and blocked commands | `assets/permissions.toml` |
| A web page | `assets/web`, with browser tests in `host/` |
| A developer task | `xtask/` and `taskfiles/` |
| A guide | `docs/` |

`dist/`, `CLAUDE.md`, `AGENTS.md`, `.claude/skills` and `.agents/skills` come from `target/debug/ikarus render` or link to its output. Change the source in `assets/` and run that command again. The [size limits](docs/budgets.md) apply to agent instructions.

## Rules for code

- Crates use each other only through the `api` module. `cargo run --locked -p xtask -- graph` refuses any dependency not on its list.
- Types shared across crates are in `slop-core`. Test helpers are in `slop-testkit`.
- Start other programs with the process helpers in `slop-core`. They limit time and output. Never write a secret to a log.
- Delete old code your change makes useless. Do not add an abstraction with only one caller. Comment why, not what changed.
- Tests cover what a user or caller can see. For a refusal, also check that nothing changed. Use a temporary home folder and made-up data. Never use your own services or logins. The [test purpose rule](assets/skills/implement/SKILL.md#test-purpose) says when a test is worth adding.
- Keep private names, addresses and passwords out of code, examples, commits and pull requests.

## Set up

This setup covers all local checks. You need it only to run `task check` yourself. The checks on GitHub run for each pull request.

You need Git, Rust, [Task](https://taskfile.dev), ShellCheck, jq and Node at the version in [host/.node-version](host/.node-version). On Linux you also need bubblewrap.

`task check` stops without a private patterns file. It lists words that must never appear in the project, such as your computer name. [Private identifier patterns](docs/context-layer.md#private-identifier-patterns) explains the rules. If you have no such words, these lines create a file with one made-up pattern and leave an existing file alone.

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

Then install the browser for page tests and run the checks.

```sh
npm --prefix host ci --ignore-scripts
(cd host && npx playwright install --with-deps chromium)
task check
```

`task check` runs four groups, and you can run each alone.

| Command | What it checks |
| --- | --- |
| `task lint` | Shell scripts, Rust format, Clippy, crate dependencies and the file list in `assets/` |
| `task quality` | Private words, the Git history you would push and the agent instructions |
| `task test:portable` | All Rust tests. On Linux it waits while another full test of yours runs. |
| `task host:test` | Web pages in a browser |

[Testing](docs/testing.md) explains the checks.

The rest of this page is for maintainers.

## Rust candidate

Install Rust through rustup. The [toolchain file](rust-toolchain.toml) pins the compiler and tools. Use the committed lockfile. The binary in `crates/slop` wires commands from the library crates. Use each crate’s `api` module for cross-crate calls. The binary collects command, doctor and service declarations. Shared wire types live in `slop-core`. Unavailable commands exit 78 without running a service. Keep developer tasks in `xtask` and test helpers in `crates/slop-testkit`. Edit Rust instructions in `assets/skills`, `assets/home` and `assets/plots`. Use registered `slop` commands. Keep interpreters and scripts out of skills. The assets check checks the Git inventory, file types, executable bits and instruction commands. The CLI tests check command examples. The build embeds regular files under `assets/web` with SHA-256 digests and gzip copies.

Run these checks at the checkout root.

```sh
cargo run --locked -p slop -- --version
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo run --locked -p xtask -- graph
cargo run --locked -p xtask -- assets
cargo test --locked --workspace
```

See [Rust testing](docs/testing-rust.md) for the developer-only `mutate` and `vm-gh-login` tasks.

On an Apple silicon Mac, run the checks above and build the same revision locally.

```sh
cargo build --locked --release --target aarch64-apple-darwin -p slop
target/aarch64-apple-darwin/release/slop --version
```

Copy the binary into a disposable Tart guest. Run `slop --version` there and expect `slop <version> (<commit>)`. The local build has no workflow attestation. Use a CI artifact for the attestation check below.

The [Rust workflow](.github/workflows/slop.yml) stages Apple silicon and Linux x86-64 candidates for pushes to `main` and pull requests from this repository, retained for 7 days. Use the matching attested candidate in an isolated environment. Build the installer from a reviewed checkout. Use a current GitHub CLI with `gh attestation verify` and obtain the expected digest, commit and source (`main` or pull request number) from the reviewed build. For a pre-merge pull request candidate, manually confirm the test merge's parents and tree match the reviewed base, head and candidate before installing.

```sh
cargo build --locked -p xtask
root=$(mktemp -d)
target/debug/xtask install "$artifact_dir" "$root" "$sha256" "$commit_sha" main
"$root/current/slop" --version
```

Replace `main` with `$pr_number` to verify a pull request candidate. Expect `slop <version> (<commit>)`. The installer checks the platform file against the supplied digest, checksum list and signed build provenance before switching `current` to `releases/<digest>`. A later successful switch retains the old target as `previous`. A digest or attestation refusal leaves both links unchanged. Keep this test directory private.

### Fix a blocked worker

For rules or prompts loaded from files, edit the runtime input and check the next invocation first. For embedded defaults or Rust, use the [signed two-host trial](docs/releases.md#try-a-fix-before-release). The [isolated timing check](docs/testing-rust.md) uses a disposable key.

### Hotfix drill before switching workstations

Use two isolated accounts with a working previous release selected, Rust installed and both `~/.local/bin/ikarus` and `~/.local/bin/slop` first on PATH. Warm both checkouts. Linux also needs a signed-in GitHub CLI. Record the original `current` target under `~/.local/share/slop` on each host. Check that `ikarus launch --help` shows the old text. Use an authorized one-line fix to that help in `crates/slop/src/main.rs` so both hosts can prove the switch even though the version stays the same.

1. Review the diff and record the full base and head commits. Start one timer immediately before pushing a `hotfix/` branch and open a pull request against `main` in this repository. Include queue time. Only Rust source files under one crate's `src/` qualify. Use a regular branch for other changes.
2. Manually confirm the test merge has those parents in order and the same tree as the head before installing, since CI no longer blocks on a merge-tree diff step. Stop if either commit changes. Linux CI runs the changed crate's tests, builds the static binary and checks its version. The dependency check and these steps must pass before signing. The signed candidate is available when `attest` succeeds. This creates no tag or public release.
3. On Apple silicon, check out the same test merge in a clean trusted tree. Run `bash .github/scripts/hotfix.sh "$base"` with the full base commit. Confirm that the Mac attestation and Linux attestation both passed.
4. On each host set the following fields in `config.toml` in the [settings folder](docs/home-install.md#the-settings-folder) using the reviewed run. Use the commit SHA and Actions run ID, and include `pr` only for a pull request build (omit `pr` for a `main` build). Replace the example values.

   ```toml
   [update]
   revision = "0123456789abcdef0123456789abcdef01234567"
   pr = 123
   run = 456
   ```

   Take the SHA-256 from the digest step of that host’s `attest` job. Run `ikarus update --to "$sha256"` to download, verify and select it. Check that `readlink ~/.local/share/slop/current` prints `releases/<sha256>`.

5. Stop the timer only after `ikarus launch --help` shows the fix on both hosts. Require less than 600 seconds. On each host time `ikarus update --rollback` through verification of the original link and help. Require less than 60 seconds each. Record the run, commits, both digests, observations and elapsed times in the readiness results. A missing result or missed limit blocks the switch.

For an emergency candidate, skip waiting for the full PR checks and full Mac tests before installation. After signing, `followup` runs the full Rust checks against the same revision and tests the uploaded binary. Complete the Mac checks above and the independent and maintainer reviews before merging. Wait for all checks, including the ordinary PR checks. On any failure stop, roll back each switched host once and verify the original behavior. A second rollback would select the failed build again.

## Releases

Read [release maintenance](docs/releases.md#publishing). A passing candidate does not publish a release.

## Hand-port maintenance

Port changes by hand into the owning modules, tests and documents. Preserve established interfaces and trust boundaries, select only the required files, and remove environment-specific values before admission. Do not add a synchronization generator or copy generated output. Regenerate `dist/` from the reviewed sources and rerun the affected checks.
