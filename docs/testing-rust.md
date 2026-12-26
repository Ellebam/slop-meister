# Test the Rust candidate

Run the [workspace checks](#rust-candidate) first. Use `cargo test --locked -p slop --test setup` for doctor, drift, signed history and [four-client fixtures](../fixtures/minimal-workspace). Set `SLOP_SETUP_BINARY` to an absolute path to check a built release. On Linux use bubblewrap for sandbox checks. Run `ikarus check --mutate` with [private patterns](context-layer.md#private-identifier-patterns).

Build with `CARGO_PROFILE_DEV_DEBUG=0 cargo build --locked -p slop` to keep the input binary under the 128 MiB release limit on macOS and Linux. Check the unsigned refusal, wrong key, wrong commit, wrong purpose, damaged bytes, signed switch and rollback with `bash crates/slop-setup/tests/local.sh "$PWD/target/debug/slop"`. The script compiles a separate verifier with two throwaway public keys in a disposable copy. It tries each key for the other purpose and signs a release with the script of the tag build. Run `cargo test --locked -p slop-setup update::` for the local compilation failure and CI verification controls. Run `bash crates/slop-setup/tests/upgrade.sh 1.1.0` to take a made-up home from a published version to the commit of your checkout and back. It downloads the old file, builds the new one with a throwaway key and compares the files of the person after each step. Add a second version to try two published files. The [two-host drill](#hotfix-drill-before-switching-workstations) also checks signing and verification. Run `cargo test -p slop-setup tart_twenty_reloads -- --ignored` only in Tart.

Run `cargo test --locked -p slop --test adversarial --test session_launch`. [Refusal fixtures](../fixtures/security/refusals.json) check proof roles, guards, prompts and disabled services before external contact. Workspace tests cover approval, transport, write receipts and ownership. On disposable launches, expect occupied release and dirty removal to fail. Release open claims, reconcile closed issues with `ikarus claims close`, then remove the worktree. Verify the branch survives and the pin disappears.

Run `cargo test --locked -p slop --test session` to check kickoff input, rule diagnostics, planet permissions and slot assignments. Run `cargo run --locked -p xtask -- assets` to check the tracked asset inventory, file types, executable bits and commands in instructions.

When a test writes a program and then starts it, write it with `slop_testkit::api::write_program`, or the start can fail with `Text file busy`.

## Prove a delivery

Use `ikarus spine resolve --plot PLOT` before launch. The shipped coding planets provide standard gates. For a custom planet set `[plot.PLOT.gate]` in `~/.config/ikarus/spine.toml`. High stability requires `[plot.PLOT.mutation]` instead. Set `command` to the reviewed argument array and `timeout_s` to a positive integer. On Linux a gate with more than 600 seconds is a full test and [waits for a place](testing.md#the-queue-of-full-tests-on-linux) first. Retry the original launch with `--preflight`. Changes apply to new pins, or to an existing workspace on an operator-ordered `--redispatch --repin`. Inspect the active pin, re-pin history and registered Runs with `ikarus spine explain`.

The gate runs in a fresh copy under `$HOME/.slop-gate-<task>`. Gate and review copies read existing Git objects from the source repository, so keep it available and avoid `git gc --prune=now` there during a run. In a copy `origin/*` names the same commits as in the source repository, so before a gate that compares with `origin/main`, run `git fetch origin` in the source repository. If a partial clone lacks files of a remote branch, the copy has no `origin/*`. Codex gets write access to this private task folder outside the worktree. Task names over 20 bytes use a dot and a short digest, so the folder name keeps to letters, digits, dots, underscores and hyphens. Use an absolute home path without symlinks. You must own the home directory and only you may write to it. The gate refuses unexpected entries in the task folder because tools can load packages or settings from a parent directory. Leave only the gate's `.run-*` directories and `failure-*.log` files there. The gate removes each run directory on exit. After a crash the next gate removes it. A copy from a version without a lock file stays. Removing the workspace removes the whole folder. It stays and is named when a workspace with the same name in another repository uses it, a gate still runs in it or it holds other files.

The gate uses umask 077, sets `TMPDIR` to a sibling of the copy and clears `NODE_PATH` so temporary scripts avoid worktree packages. Node can still search home and global package directories.

For a project that needs dependencies or local settings, pin an optional reviewed `setup` command with the gate or mutation command. For example, with Node installed and a tracked preparation script, use the following configuration.

```toml
[plot.example-app.gate]
setup = ["node", "scripts/prepare-check.cjs"]
command = ["npm", "test"]
timeout_s = 900
```

Both commands run directly as your user in the copy and share one timeout. Use the same runtime selection and preparation script as the worktree. Run it once per copy. For npm, have the script run `npm ci` and generate the required settings. Select the runtime for both commands because setup cannot export variables to the next process. In a restricted Mac session, direct package caches to scratch or use a populated cache. Read the allocated `.slot.env` as data to generate ignored settings. Gate setup does not import other ignored files. Keep writes in the copy and scratch. A separate temporary Git index checks the prepared files against the frozen tree. Git's normal ignore rules apply to new files. Changes to tracked files, staged content or the slot file stop the gate.

While a gate, review or delivery runs, `ikarus spine explain`, `ikarus spine timing`, `ikarus candidate status` and `ikarus candidate verify-commit` answer from the saved records. Every other session command is refused until it has ended, so an answer never means that a second gate can start.

On failure, read the step, base, runtime versions, failed `task` names and private log path in the error. The log keeps each output stream with common secret patterns masked. A stream over 1 MiB stops the command and the log keeps no output. Exit 124 can indicate a timeout. Keep secrets out of command output and inspect logs before sharing. Fix the cause and retry `ikarus spine gate`. The gate builds and prepares a fresh copy automatically. The regression tests use Node, npm and local packages only.

In each workspace run `ikarus candidate freeze` and `ikarus spine gate`. For high stability launch an independent tester with `--proof-for OWNER`. Give the tester the candidate ID from `ikarus candidate status`. After testing, use the proof terminal to run `ikarus spine receipt tester --candidate ID --verdict pass --evidence-file FILE` with private observations (mode 600). Use `--verdict fail` for a failed test. The receipt contains a digest of the observations. In the corresponding owner workspace run `ikarus spine receipt tester --run RUN` with the confirmed proof Run. A failure blocks delivery. After a fix freeze and prove the new candidate and also send and pick up `recheck`.

Run `ikarus review run --mode diff --candidate ID --guide GUIDE --prompt-file PROMPT` on the frozen tree or its exact child commit. Give each [guide scenario](../assets/skills/test-guide/SKILL.md#write) a unique ID other than `free_test`. Start each one with exactly `### Scenario`, because the runner refuses the heading in another letter case and names its line. The runner ignores surrounding spaces when checking for duplicates. Use text for each reason and status. The runner puts the guide in the `.git` folder of the review copy and asks for the free test before it. Missing scenarios, `free_test` included, prevent a `passed` test summary. Scratch guide notes appear in `guide_findings`. If a sandbox prevents a rerun, keep it marked `could_not_run` even when the gate passed.

The copies of a review share one folder below `TMPDIR`. It goes when the review ends, also after INT, TERM or a closed terminal, which end the reviewer first. After KILL the next review of the same workspace ends and removes what `review-run.json` names in the private session folder. It ends the reviewer only when process number and start time match, and it names a folder that it leaves in place. When a provider stops the reviewer for safety, the cause is `safety_stop`. Follow the [result boundary](../assets/skills/cross-tool-review/SKILL.md#result-boundary).

The review output and the failure log hide private values. The reviewer is told not to quote a secret and the output stays on the host, so these limits are accepted.

- A value that starts before the last 64 KiB of a log stays readable.
- A value stays readable when only a name that no rule knows marks it, as listed in the comments of [#354](https://github.com/Ellebam/ikarus/issues/354).
- The start of the next JSON field after a double backslash is hidden, and so is a public link of 200 or more characters after a name.
- Points 2 to 7 of [#326](https://github.com/Ellebam/ikarus/issues/326) need a purpose-made input, such as a verdict with the same key twice.

A change that a user can see, or that changes an AI reply, waits until support has really used the running product. Do not call it ready or merge it while `free_test` is missing or `could_not_run`. Make the product reachable and run support again. When support still cannot reach it, start one proof session for the free test alone. Its result on the same candidate then counts as the free test, and you record it in your notes. If that fails too, mail your manager, or ask the operator when you have none, and wait. Documentation and other changes with no observable behavior never wait. Their plan says exactly `Live check: none: no observable behavior`.

The gate record catches accidental delivery of an untested version, but anyone with write access to the private session files can edit the record itself.

Delivery compares each workspace with its selected commit. The following paths are relative to [the spine source](../crates/slop-spine/src/).

| What delivery compares | Where |
|---|---|
| Current branch, clean checkout, saved destination and default branch history | `ship/mod.rs` in `target`, `source` and `remote` |
| Changes to delivered files in the outgoing history and final tree against the launch and common ancestors | `ship/mod.rs` in `rules` |
| Frozen files, base commit or its direct child, and the committed tree | `candidate/mod.rs` in `snapshot`, `at` and `verify`, then `deliver/mod.rs` in `check` |
| Gate, benchmark, tester and recheck records against the candidate | `deliver/mod.rs` in `records` and `receipt/mod.rs` in `Record::check` |
| Parents, default branch history, changed paths and reconstructed trees for a kept gate record | `receipt/carry.rs` in `gate`, `merges`, `paths` and `clean` |
| Previous pull request, landed squash, follow-up changes and published head | `deliver/github.rs` in `current`, `follow_up` and `write` |
| Prerelease object and its commit, remote branch and tag, and repeat checks before further writes | `deliver/mod.rs` in `run` |
| Pushed object against the destination after the push | `ship/mod.rs` in `push` |

Run `ikarus --json deliver --check` after committing the frozen trees. It checks each member without pushing. Run delivery separately from each target workspace. Test against local Git remotes with `cargo test --locked -p slop --test session_launch gate_and_proof_delivery`. See [tests and security](../assets/skills/deliver/SKILL.md#2-tests-and-security) for findings and [independent proof](../assets/skills/cross-tool-review/SKILL.md) for the support check.

## Stage the Rust workspace

Use a fresh checkout matching the trusted `ikarus` command on PATH. The public renderer reads `assets/` and composes instructions in a private temporary directory. It writes local output to `dist/`. The installer reads that output. Stop on any error.

```sh
ikarus render
ikarus render --check
preview=$(mktemp -d)
HOME="$preview" ikarus install --diff .claude/CLAUDE.md .codex/AGENTS.md
```

Read both global files and inspect `dist/{claude,codex}/plots/slopmeister.md`. The preview must leave the disposable home unchanged. For a real setup follow [home install](home-install.md). Keep machine-specific overlays outside the public tree.

## Developer tasks

For a focused mutation check, put `cargo-mutants` 27.1.0 on the developer PATH. Run `cargo run --locked -p xtask -- mutate --file crates/slop-tools/src/ci/mod.rs --re 'replace text .*xyzzy'`. Expect one caught mutation. Omit `--re` for the entire file. A failed baseline, empty selection, timeout, missed or unbuildable change fails the check.

On macOS only, `cargo run --locked -p xtask -- vm-gh-login <machine>` requests GitHub web login inside a running macOS Tart guest created after the launched workspace. The same worker must start the guest and call the task. Host login stays blocked.

## Rust candidate

Install Rust through rustup. The [toolchain file](../rust-toolchain.toml) pins the compiler and tools. Use the committed lockfile. The binary in `crates/slop` wires commands from the library crates. Use each crate’s `api` module for cross-crate calls. The binary collects command, doctor and service declarations. Shared wire types live in `slop-core`. Unavailable commands exit 78 without running a service. Keep developer tasks in `xtask` and test helpers in `crates/slop-testkit`. Edit Rust instructions in `assets/skills`, `assets/home` and `assets/plots`. Use registered `slop` commands. Keep interpreters and scripts out of skills. The assets check checks the Git inventory, file types, executable bits and instruction commands. The CLI tests check command examples. The build embeds regular files under `assets/web` with SHA-256 digests and gzip copies.

Run these checks at the checkout root.

```sh
cargo run --locked -p slop -- --version
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo run --locked -p xtask -- graph
cargo run --locked -p xtask -- assets
cargo test --locked --workspace
```

See [Developer tasks](#developer-tasks) for the developer-only `mutate` and `vm-gh-login` tasks.

On an Apple silicon Mac, run the checks above and build the same revision locally.

```sh
cargo build --locked --release --target aarch64-apple-darwin -p slop
target/aarch64-apple-darwin/release/slop --version
```

Copy the binary into a disposable Tart guest. Run `slop --version` there and expect `slop <version> (<commit>)`. The local build has no workflow attestation. Use a CI artifact for the attestation check below.

The [Rust workflow](../.github/workflows/slop.yml) stages Apple silicon and Linux x86-64 candidates for pushes to `main` and pull requests from this repository, retained for 7 days. Use the matching attested candidate in an isolated environment. Build the installer from a reviewed checkout. Use a current GitHub CLI with `gh attestation verify` and obtain the expected digest, commit and source (`main` or pull request number) from the reviewed build. For a pre-merge pull request candidate, manually confirm the test merge's parents and tree match the reviewed base, head and candidate before installing.

```sh
cargo build --locked -p xtask
root=$(mktemp -d)
target/debug/xtask install "$artifact_dir" "$root" "$sha256" "$commit_sha" main
"$root/current/slop" --version
```

Replace `main` with `$pr_number` to verify a pull request candidate. Expect `slop <version> (<commit>)`. The installer checks the platform file against the supplied digest, checksum list and signed build provenance before switching `current` to `releases/<digest>`. A later successful switch retains the old target as `previous`. A digest or attestation refusal leaves both links unchanged. Keep this test directory private.

### Fix a blocked worker

For rules or prompts loaded from files, edit the runtime input and check the next invocation first. For embedded defaults or Rust, use the [signed two-host trial](releases.md#try-a-fix-before-release). The isolated timing check uses a disposable key.

### Hotfix drill before switching workstations

Use two isolated accounts with a working previous release selected, Rust installed and both `~/.local/bin/ikarus` and `~/.local/bin/slop` first on PATH. Warm both checkouts. Linux also needs a signed-in GitHub CLI. Record the original `current` target under `~/.local/share/slop` on each host. Check that `ikarus launch --help` shows the old text. Use an authorized one-line fix to that help in `crates/slop/src/main.rs` so both hosts can prove the switch even though the version stays the same.

1. Review the diff and record the full base and head commits. Start one timer immediately before pushing a `hotfix/` branch and open a pull request against `main` in this repository. Include queue time. Only Rust source files under one crate's `src/` qualify. Use a regular branch for other changes.
2. Manually confirm the test merge has those parents in order and the same tree as the head before installing, since CI no longer blocks on a merge-tree diff step. Stop if either commit changes. Linux CI runs the changed crate's tests, builds the static binary and checks its version. The dependency check and these steps must pass before signing. The signed candidate is available when `attest` succeeds. This creates no tag or public release.
3. On Apple silicon, check out the same test merge in a clean trusted tree. Run `bash .github/scripts/hotfix.sh "$base"` with the full base commit. Confirm that the Mac attestation and Linux attestation both passed.
4. On each host set the following fields in `config.toml` in the [settings folder](home-install.md#the-settings-folder) using the reviewed run. Use the commit SHA and Actions run ID, and include `pr` only for a pull request build (omit `pr` for a `main` build). Replace the example values.

   ```toml
   [update]
   revision = "0123456789abcdef0123456789abcdef01234567"
   pr = 123
   run = 456
   ```

   Take the SHA-256 from the digest step of that host’s `attest` job. Run `ikarus update --to "$sha256"` to download, verify and select it. Check that `readlink ~/.local/share/slop/current` prints `releases/<sha256>`.

5. Stop the timer only after `ikarus launch --help` shows the fix on both hosts. Require less than 600 seconds. On each host time `ikarus update --rollback` through verification of the original link and help. Require less than 60 seconds each. Record the run, commits, both digests, observations and elapsed times in the readiness results. A missing result or missed limit blocks the switch.

For an emergency candidate, skip waiting for the full PR checks and full Mac tests before installation. After signing, `followup` runs the full Rust checks against the same revision and tests the uploaded binary. Complete the Mac checks above and the independent and maintainer reviews before merging. Wait for all checks, including the ordinary PR checks. On any failure stop, roll back each switched host once and verify the original behavior. A second rollback would select the failed build again.

A passing candidate does not publish a release. Read [release maintenance](releases.md#publishing).

## Hand-port maintenance

Port changes by hand into the owning modules, tests and documents. Preserve established interfaces and trust boundaries, select only the required files, and remove environment-specific values before admission. Do not add a synchronization generator or copy generated output. Regenerate `dist/` from the reviewed sources and rerun the affected checks.
