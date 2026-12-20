# Test the Rust candidate

Run the [workspace checks](../CONTRIBUTING.md#rust-candidate) first. Use `cargo test --locked -p slop --test setup` for doctor, drift, signed history and [four-client fixtures](../fixtures/minimal-workspace). Set `SLOP_SETUP_BINARY` to an absolute path to check a built release. On Linux use bubblewrap for sandbox checks. Run `slop check --mutate` with [private patterns](context-layer.md#private-identifier-patterns).

Build with `cargo build --locked -p slop`. Time the local update, failed build and rollback with `bash crates/slop-setup/tests/local.sh "$PWD/target/debug/slop"`. The [two-host drill](../CONTRIBUTING.md#hotfix-drill-before-switching-workstations) also checks signing and verification. Run `cargo test -p slop-setup tart_twenty_reloads -- --ignored` only in Tart.

Run `cargo test --locked -p slop --test adversarial --test session_launch`. [Refusal fixtures](../fixtures/security/refusals.json) check proof roles, guards, prompts and disabled services before external contact. Workspace tests cover approval, transport, write receipts and ownership. On disposable launches, expect occupied release and dirty removal to fail. Release open claims, reconcile closed issues with `slop claims close`, then remove the worktree. Verify the branch survives and the pin disappears.

Run `cargo test --locked -p slop --test session` to check kickoff input, rule diagnostics, plot permissions and slot assignments. Run `cargo run --locked -p xtask -- assets` to check the tracked asset inventory, file types, executable bits and commands in instructions.

## Prove a delivery

Use `slop spine resolve --plot PLOT` before launch. The shipped coding plots provide standard gates. For a custom plot set `[plot.PLOT.gate]` in `~/.config/slop/spine.toml`. High stability requires `[plot.PLOT.mutation]` instead. Set `command` to the reviewed argument array and `timeout_s` to a positive integer. Retry the original launch with `--preflight`. Changes apply only to new pins. Inspect the active pin and registered Runs with `slop spine explain`.

In each workspace run `slop candidate freeze` and `slop spine gate`. For high stability launch an independent tester with `--proof-for OWNER`. Give the tester the candidate ID from `slop candidate status`. After testing, use the proof terminal to run `slop spine receipt tester --candidate ID --verdict pass --evidence-file FILE` with private observations (mode 600). Use `--verdict fail` for a failed test. The receipt contains a digest of the observations. In the corresponding owner workspace run `slop spine receipt tester --run RUN` with the confirmed proof Run. A failure blocks delivery. After a fix freeze and prove the new candidate and also send and pick up `recheck`.

Run one `slop review run --mode diff --candidate ID --prompt-file PROMPT --guide GUIDE` from the primary with its ID. The reviewer gets clean copies of all frozen members. A changed member or new repository requires a fresh combined review. After committing the frozen trees run `slop --json deliver --check` to check every member without pushing. Run delivery separately from each target workspace. Check this flow against local Git remotes with `cargo test --locked -p slop --test session_launch gate_and_proof_delivery`.

Run `cargo test --locked -p slop-spine --test workflow diff_` for guide notes, sandbox repeats and [waiver pickup](board-answers.md#diff-review-waivers). The tests use disposable Git remotes and a synthetic board. Check that failed tests, missing proof and product or security findings prevent delivery even if the reviewer reports success.

## Stage the Rust workspace

Use a fresh checkout matching the trusted `slop` binary on PATH. The public renderer reads `assets/` and composes instructions in a private temporary directory. It writes local output to `dist/`. The installer reads that output. Stop on any error.

```sh
slop render
slop render --check
preview=$(mktemp -d)
HOME="$preview" slop install --diff .claude/CLAUDE.md .codex/AGENTS.md
```

Read both global files and inspect `dist/{claude,codex}/plots/slopmeister.md`. The preview must leave the disposable home unchanged. For a real setup follow [home install](home-install.md). Keep machine-specific overlays outside the public tree.

## Developer tasks

For a focused mutation check, put `cargo-mutants` 27.1.0 on the developer PATH. Run `cargo run --locked -p xtask -- mutate --file crates/slop-tools/src/ci/mod.rs --re 'replace text .*xyzzy'`. Expect one caught mutation. Omit `--re` for the entire file. A failed baseline, empty selection, timeout, missed or unbuildable change fails the check.

On macOS only, `cargo run --locked -p xtask -- vm-gh-login <machine>` requests GitHub web login inside a running macOS Tart guest created after the launched workspace. The same worker must start the guest and call the task. Host login stays blocked.
