# Contributing

Good that you are here. A garden needs more than one pair of hands, and small changes are welcome.

- **Found a bug?** [Open an issue](https://github.com/Ellebam/slop-meister/issues/new?template=bug.yml). Say what you did, what you expected and what you got. Leave out passwords, private names and private paths.
- **Found a security problem?** [Use the private report form](https://github.com/Ellebam/slop-meister/security/advisories/new). Do not open a public issue. See [SECURITY.md](SECURITY.md) for what to include.
- **Have an idea?** [Open an issue too](https://github.com/Ellebam/slop-meister/issues/new?template=idea.yml) and tell us which problem it solves. Please do this before you write a lot of code.
- **Want to fix a sentence?** Edit the file and open a pull request. For a text change you need no build.
- **Want to change the program?** Follow the four steps below.

1. Fork the repository, clone your fork and make a branch.
2. Build and try it. This needs Git and Rust with a C compiler.

   ```sh
   cargo build --locked -p slop
   target/debug/slop --version
   ```

3. Make one small change with a test that fails without it. Run the tests of the part you changed, for example `cargo test --locked -p slop-core`.
4. Open a pull request. Say what is different for a user and how you tested it. The automatic checks run there.

[Architecture](docs/architecture.md) shows which part does what, and [Testing](docs/testing.md) explains the checks. The rest of this page is for people who run every check or build releases.

## Set up

This is the full setup for all local checks. Use rustup, Git, Task, ShellCheck, jq and Node from [the host version file](host/.node-version). On Linux install bubblewrap for sandbox checks. Install the locked browser dependencies and Chromium before running the full checks.

`task check` stops without a file with private patterns. That file lists words that must never appear in the project, such as the name of your computer, using the rules in [Private patterns](docs/context-layer.md#private-identifier-patterns). If you have no such words, the lines below create a file with one made-up pattern and leave an existing file alone.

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

Then run the checks.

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

Copy the binary into a disposable Tart guest. Run `slop --version` there and expect `slop 1.1.0 (<commit>)`. The local build has no workflow attestation. Use a CI artifact for the attestation check below.

The [Rust workflow](.github/workflows/slop.yml) stages Apple silicon and Linux x86-64 candidates for pushes to `main` and pull requests from this repository, retained for 7 days. Use the matching attested candidate in an isolated environment. Keep the existing Python installation. Build the installer from a reviewed checkout. Use a current GitHub CLI with `gh attestation verify` and obtain the expected digest, commit and source (`main` or pull request number) from the reviewed build. For a pre-merge pull request candidate, manually confirm the test merge's parents and tree match the reviewed base, head and candidate before installing.

```sh
cargo build --locked -p xtask
root=$(mktemp -d)
target/debug/xtask install "$artifact_dir" "$root" "$sha256" "$commit_sha" main
"$root/current/slop" --version
```

Replace `main` with `$pr_number` to verify a pull request candidate. Expect `slop 1.1.0 (<commit>)`. The installer checks the platform file against the supplied digest, checksum list and signed build provenance before switching `current` to `releases/<digest>`. A later successful switch retains the old target as `previous`. A digest or attestation refusal leaves both links unchanged. Keep this test directory private.

### Fix a blocked worker

For rules or prompts loaded from files, edit the runtime input and check the next invocation first. For embedded defaults or Rust, use the [signed two-host trial](docs/releases.md#try-a-fix-before-release). The [isolated timing check](docs/testing-rust.md) uses a disposable key.

### Hotfix drill before switching workstations

Use two isolated accounts with a working previous release selected, Rust installed and `~/.local/bin/slop` first on PATH. Warm both checkouts. Linux also needs a signed-in GitHub CLI. Record the original `current` target under `~/.local/share/slop` on each host. Check that `slop launch --help` shows the old text. Use an authorized one-line fix to that help in `crates/slop/src/main.rs` so both hosts can prove the switch even though the version stays the same.

1. Review the diff and record the full base and head commits. Start one timer immediately before pushing a `hotfix/` branch and open a pull request against `main` in this repository. Include queue time. Only Rust source files under one crate's `src/` qualify. Use a regular branch for other changes.
2. Manually confirm the test merge has those parents in order and the same tree as the head before installing, since CI no longer blocks on a merge-tree diff step. Stop if either commit changes. Linux CI runs the changed crate's tests, builds the static binary and checks its version. The dependency check and these steps must pass before signing. The signed candidate is available when `attest` succeeds. This creates no tag or public release.
3. On Apple silicon, check out the same test merge in a clean trusted tree. Run `bash .github/scripts/hotfix.sh "$base"` with the full base commit. Confirm that the Mac attestation and Linux attestation both passed.
4. On each host set the following fields in `~/.config/slop/config.toml` using the reviewed run. Use the commit SHA and Actions run ID, and include `pr` only for a pull request build (omit `pr` for a `main` build). Replace the example values.

   ```toml
   [update]
   revision = "0123456789abcdef0123456789abcdef01234567"
   pr = 123
   run = 456
   ```

   Take the SHA-256 from the digest step of that host’s `attest` job. Run `slop update --to "$sha256"` to download, verify and select it. Check that `readlink ~/.local/share/slop/current` prints `releases/<sha256>`.

5. Stop the timer only after `slop launch --help` shows the fix on both hosts. Require less than 600 seconds. On each host time `slop update --rollback` through verification of the original link and help. Require less than 60 seconds each. Record the run, commits, both digests, observations and elapsed times in the readiness results. A missing result or missed limit blocks the switch.

For an emergency candidate, skip waiting for the full PR checks and full Mac tests before installation. After signing, `followup` runs the full Rust checks against the same revision and tests the uploaded binary. Complete the Mac checks above and the independent and maintainer reviews before merging. Wait for all checks, including the ordinary PR checks. On any failure stop, roll back each switched host once and verify the original behavior. A second rollback would select the failed build again.

## Where things go

Keep behavior in the owning library crate. Wire it through `crates/slop` and test the public command in `crates/slop/tests`. Keep shared client instructions in `assets/skills`, plot rules in `assets/plots`, globals and bot templates in `assets/home`, and the central command policy in `assets/permissions.toml`. Never commit local renders or launcher copies.

## Rules the gate enforces

Run `task check` once before the pull request. On Linux its tests wait until no other full test of yours runs. A launched worker follows the gate in its agreement instead. Inspect diagnostics and correct the cause. The [size limits](docs/budgets.md) apply to the delivered text. Keep private identifiers and credentials out of sources, examples, Git history and review text.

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
