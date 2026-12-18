# Contributing

Build the `slop` command from this workspace. See [architecture](docs/architecture.md) for the module boundaries and [testing](docs/testing.md) for the local gate.

## Set up

Use rustup, Git, Task, ShellCheck and Node from [the host version file](host/.node-version). On Linux install bubblewrap for sandbox checks. Set up [private patterns](docs/context-layer.md#private-identifier-patterns) outside the checkout. Install the locked browser dependencies and Chromium before running the full checks.

```sh
npm --prefix host ci --ignore-scripts
(cd host && npx playwright install chromium)
cargo build --locked -p slop
export PATH="$PWD/target/debug:$PATH"
slop render
slop render --check
task check
```

This runs from the source checkout. [Workstation setup](assets/skills/workstation/SKILL.md) covers installation and sign-in separately.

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

Keep behavior in the owning library crate. Wire it through `crates/slop` and test the public command in `crates/slop/tests`. Keep shared client instructions in `assets/skills`, plot rules in `assets/plots`, globals and bot templates in `assets/home`, and the central command policy in `assets/permissions.toml`. Never commit local renders or launcher copies.

## Rules the gate enforces

Run `task check` before committing. Inspect diagnostics and correct the cause. The [size limits](docs/budgets.md) apply to the delivered text. Keep private identifiers and credentials out of sources, examples, Git history and review text.

## Writing tests

Use the [test purpose rule](assets/skills/implement/SKILL.md#test-purpose). Cover the observable consequence of each changed boundary with the smallest test that reaches it. For a refusal, prove that the correct check ran and that protected state did not change. Use isolated homes, repositories and local peers. Never borrow a running user service.

## Releases

Read [release maintenance](docs/releases.md#publishing). A passing candidate does not publish a release.

## Hand-port maintenance

Port changes by hand into the owning modules, tests and documents. Preserve established interfaces and trust boundaries, select only the required files, and remove environment-specific values before admission. Do not add a synchronization generator or copy generated output. Regenerate `dist/` from the reviewed sources and rerun the affected checks.

## Child processes

Use the bounded process helpers in `slop-core`. Give commands such as `gh` closed standard input unless the caller supplies data. Enforce time and output limits and never log secrets.

## Bias toward less code

When new code makes old code dead, delete the old. When an abstraction has one caller, inline it. Extract after the third duplication. Comment the why of a non-obvious decision, never the history.
