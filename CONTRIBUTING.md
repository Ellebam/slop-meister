# Contributing

The installed Slopmeister runs on Python. The Rust workspace builds a separate test candidate. This page is the short form of [the architecture](docs/architecture.md) for someone about to change it.

## Set up

Follow the [workstation skill](src/skills/workstation/SKILL.md) for macOS or Ubuntu prerequisites, including uv.

Portable browser-consumer tests need Node with built-in WebSocket support. Use the version in [host/.node-version](host/.node-version). When Node is absent, the tests can use an installed Orca runtime instead. This requirement also applies to `task test:portable` on a machine without the desktop tools. New Chrome page-control proof additionally uses the pinned package and a real Chrome process, as [browser setup](docs/browser-login.md) describes. Installing that package is an explicit operator action. Use synthetic credentials and an owned local HTTPS fixture for tests.

Sync the committed environment and run the checks:

```bash
task tools          # uv sync --locked creates the exact .venv from uv.lock
task check          # the complete deterministic gate on a workstation
```

Python 3.14 is the development and runtime floor. The checkout runs through `bin/slopmeister`. The self-contained vault runtime is the narrow exception: the workstation installer copies its reviewed bytes behind `~/.vault-git/bin/slopmeister-vault` so repository and directory sessions use the same command without a checkout. Repository checks use only `.venv`; `task tools` also removes packages that are not in the lock.

Core developer tools belong in `[dependency-groups].dev` in `pyproject.toml`. Ansible and host validation tools belong in the optional `host` group. Follow the [host guide](host/README.md#check-without-deployment) for its supported Python version, exact setup commands, browser setup and separate `host:*` checks. After changing a pin, run `uv lock --upgrade-package <name>`, review `uv.lock`, and confirm `uv lock --check`. Normal setup never updates the lock.

## Rust candidate

Install Rust through rustup. The [toolchain file](rust-toolchain.toml) pins the compiler and tools. Use the committed lockfile. The binary in `crates/slop` wires commands from the library crates. Use each crate’s `api` module for cross-crate calls. The binary collects command, doctor and service declarations. Shared wire types live in `slop-core`. Unavailable commands exit 78 without running a service. Keep developer tasks in `xtask` and test helpers in `crates/slop-testkit`. Edit Rust instructions in `assets/skills`, `assets/home` and `assets/plots`. Use registered `slop` commands. Keep interpreters and scripts out of skills. The assets check compares inventory, executable bits and unchanged content against the legacy sources. The CLI tests check command examples. The build embeds regular files under `assets/web` with SHA-256 digests and gzip copies.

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

Copy the binary into a disposable Tart guest. Run `slop --version` there and expect `slop 1.0.0`. The local build has no workflow attestation. Skip the signed install on Mac.

The [Rust workflow](.github/workflows/slop.yml) stages a Linux x86-64 test artifact for pull requests from this repository. It has no release job. Use the signed Linux candidate in an isolated Linux environment. Keep the existing Python installation. Build the installer from a reviewed checkout. Use a current GitHub CLI with `gh attestation verify` and obtain the expected digest, merge commit and pull request number from the reviewed build. Confirm its parents and tree match the reviewed base, head and candidate before installing.

```sh
cargo build --locked -p xtask
root=$(mktemp -d)
target/debug/xtask install "$artifact_dir" "$root" "$sha256" "$merge_sha" "$pr_number"
"$root/current/slop" --version
```

Expect `slop 1.0.0`. The installer checks the platform file against the supplied digest, checksum list and signed build provenance before switching `current` to `releases/<digest>`. A later successful switch retains the old target as `previous`. A digest or attestation refusal leaves both links unchanged. Keep this test directory private.

### Fix a blocked worker

For rules or prompts loaded from files, edit the runtime input and check the next invocation first. Embedded defaults and Rust changes need a build. With Rust installed, warm the checkout once with `CARGO_PROFILE_DEV_DEBUG=0 cargo build --locked -p slop`. From that trusted checkout run `slop update --local .` after the edit. It builds, runs a version check and selects the result for subsequent calls. Run `slop update --rollback` once to switch back. Both commands use the installation behind `~/.local/bin/slop`. See [testing](docs/testing.md) for the isolated timing check.

### Hotfix drill before switching workstations

Use two isolated accounts with a working previous release selected, Rust installed and `~/.local/bin/slop` first on PATH. Warm both checkouts. Linux also needs a signed-in GitHub CLI. Record the original `current` target under `~/.local/share/slop` on each host. Check that `slop launch --help` shows the old text. Use an authorized one-line fix to that help in `crates/slop/src/main.rs` so both hosts can prove the switch even though the version stays the same.

1. Review the diff and record the full base and head commits. Start one timer immediately before pushing a `hotfix/` branch and open a pull request against `main` in this repository. Include queue time. Only Rust source files under one crate's `src/` qualify. Use a regular branch for other changes.
2. Confirm the test merge has those parents in order and the same tree as the head. Stop if either commit changes. Linux CI runs the changed crate's tests, builds the static binary and checks its version. The dependency check and these steps must pass before signing. The signed candidate is available when `attest` succeeds. This creates no tag or public release.
3. In parallel on Apple silicon, check out the same test merge in a clean trusted tree. Run `bash .github/scripts/hotfix.sh "$base"` with the full base commit, then `slop update --local .`. This builds and smoke-tests on the Mac. No Mac runner or downloaded Mac binary is involved.
4. On Linux, set the following fields in `~/.config/slop/config.toml` using the reviewed run. Use the merge commit, pull request number and Actions run ID. Replace the example values.

   ```toml
   [update]
   revision = "0123456789abcdef0123456789abcdef01234567"
   pr = 123
   run = 456
   ```

   Take the SHA-256 from the digest step of that run's `attest` job. Run `slop update --to "$sha256"` to download, verify and select it. Check that `readlink ~/.local/share/slop/current` prints `releases/<sha256>`.

5. Stop the timer only after `slop launch --help` shows the fix on both hosts. Require less than 600 seconds. On each host time `slop update --rollback` through verification of the original link and help. Require less than 60 seconds each. Record the run, commits, both digests, observations and elapsed times in the readiness results. A missing result or missed limit blocks the switch.

For an emergency candidate, skip waiting for the full PR checks, full Mac tests and end reviews before installation. After signing, `followup` runs the full Rust checks against the same revision and tests the uploaded binary. Complete the Mac checks above and the independent and maintainer reviews before merging. Wait for all checks, including the ordinary PR checks. On any failure stop, roll back each switched host once and verify the original behavior. A second rollback would select the failed build again.

## Where things go

| You are adding | It goes in | It is run by |
|---|---|---|
| A command | one module with `main(argv)` under the owning subpackage, registered in `slopmeister/cli.py` | `bin/slopmeister <command>` and a Task target in `taskfiles/` |
| Code a session runs on its own | `slopmeister/session/`, standard library only | the installer's snapshot |
| Vault code every workspace can run | `slopmeister/vault/runtime/`, standard library only | `bin/slopmeister vault` in this checkout, installed `slopmeister-vault` elsewhere |
| Linux service deployment or its static tests | `host/`, with explicit tasks in `taskfiles/host.yml` | the optional [host checks](host/README.md#check-without-deployment) |
| A test with no subprocess | `tests/unit/<subsystem>/` | every push |
| A test driving the product through subprocesses with fakes | `tests/integration/<subsystem>/` | every push |
| A test needing the real machine, Orca, the real Codex binary, launchd or systemd | `tests/native/<subsystem>/` | the workstation gate |
| A test that runs real sessions | `tests/live/` | only when the operator invokes it |
| Test inputs | `tests/data/` | never executed |
| A shared test builder | `tests/support/` once two files need it | |
| A check | one `Check` in `slopmeister/check/catalogue.py` with its layer and kind | `task check`, `task lint`, `task quality`, `task test:portable` |
| A procedure every session should have | `src/skills/<name>/` | delivered to every plot |
| A procedure only one plot should have, or a change to a shared one | `plots/<target>/skills/<name>/`, with `SKILL.md` to own it or without to patch it | delivered to that plot |

## Rules the gate enforces

- Follow [size budgets and exceptions](docs/architecture.md#budgets) for code, executable instructions and repository documentation.
- `slopmeister` never imports `tests` or `scripts`. `slopmeister/session/` and `slopmeister/vault/runtime/` each import only themselves and the standard library. No cycles. No launching a repository script by path, no `runpy`, no `sys.path` patching inside the package.
- Ruff for formatting, import order, unused imports and complexity. Shellcheck at warning severity for the bash that remains.
- Field identifiers and plot style findings cannot be waived through an exception.

Run `bin/slopmeister quality` and `task lint` before every commit. When the gate fails, read the whole error, fix the cause, and never edit a passing test to make a failure go away.

## Writing tests

Use the shared [test-purpose rule](src/skills/implement/SKILL.md#test-purpose). Name the caller or input, observable consequence and coverage gap before adding a permanent test. Extend existing coverage first. A negative test must reach its intended guard and observe its diagnostic or preserved state. New behavior gets a valid failing reproducer first where possible. Apply [behavior proof](src/skills/local-qa/SKILL.md#3-the-break-it-pass) to distinct changed behaviors and boundaries, not to every parameter row or wording assertion.

A test that binds a socket or drives a process tree declares `@pytest.mark.xdist_group("<group>")`. The gate uses `--dist loadgroup`, so tests in one group never overlap. Other groups and layers still run beside it. The claims fixture is an exception because it isolates each test's home, sockets, repositories and process records. Raise the 60-second timeout only with a marked reason.

Scratch repositories use `tests/support/repos.py`, which isolates Git identity and configuration. Instruction tests check each safety rule once in source with a short stable token. Render tests keep parity, structure and delivery checks. Avoid assertions that only forbid retired names.

## Releases

Follow [release maintenance](docs/releases.md) to update the version and lockfile. A tested version on `main` receives its tag and GitHub release automatically.

## Hand-port maintenance

Port changes by hand into the owning modules, tests and documents. Preserve established interfaces and trust boundaries, select only the required files, and remove environment-specific values before admission. Do not add a synchronization generator or copy generated output. Regenerate `dist/` from the reviewed sources and rerun the affected checks.

## Child processes

When Python starts `gh` and sends it no input, pass `stdin=subprocess.DEVNULL`. Otherwise `gh` can wait for input until the caller's timeout instead of failing at once. A call that sends a body through `input=` keeps that pipe, because it closes after the body.

## Bias toward less code

When new code makes old code dead, delete the old. When an abstraction has one caller, inline it. Extract after the third duplication. Comment the why of a non-obvious decision, never the history.
