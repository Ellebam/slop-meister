# Test the Rust candidate

Run [Rust checks](../CONTRIBUTING.md#rust-candidate) separately. After `cargo build --locked -p slop`, run `PYTHONPATH=. python3 crates/slop-setup/tests/doctor.py target/debug/slop` on both hosts. On Linux with bubblewrap, substitute `fixture.py` for `doctor.py` to check [four clients](../fixtures/minimal-workspace) and single faults. Check [private patterns](context-layer.md#private-identifier-patterns) with `slop check --mutate`. Run `cargo test -p slop-setup tart_twenty_reloads -- --ignored` only in Tart.

Time local update and rollback with `python3 crates/slop-setup/tests/local.py target/debug/slop`. The [two-host drill](../CONTRIBUTING.md#hotfix-drill-before-switching-workstations) also includes push, signing and verification.

Run `cargo test --locked -p slop --test adversarial --test session_launch`. [Refusal fixtures](../fixtures/security/refusals.json) check proof roles, guards, prompts and disabled services before external contact. Workspace tests cover approval, transport, write receipts and ownership. On disposable launches, expect occupied release and dirty removal to fail. Release open claims, reconcile closed issues with `slop claims close`, then remove the worktree. Verify the branch survives and the pin disappears.

`cargo run --locked -p xtask -- record kickoff` preserves differences. Compare with `cargo test --locked -p slop-testkit --test parity -- --nocapture`. Both implementations must match. Select one with `SLOP_PARITY_BIN=python` or `slop`.

## Prove a delivery

Use `slop spine resolve --plot PLOT` before launch. The shipped coding plots provide standard gates. For a custom plot set `[plot.PLOT.gate]` in `~/.config/slop/spine.toml`. High stability requires `[plot.PLOT.mutation]` instead. Set `command` to the reviewed argument array and `timeout_s` to a positive integer. Retry the original launch with `--preflight`. Changes apply only to new pins. Inspect the active pin and registered Runs with `slop spine explain`.

In each workspace run `slop candidate freeze` and `slop spine gate`. For high stability launch an independent tester with `--proof-for OWNER`. Give the tester the candidate ID from `slop candidate status`. After testing, use the proof terminal to run `slop spine receipt tester --candidate ID --verdict pass --evidence-file FILE` with private observations (mode 600). Use `--verdict fail` for a failed test. The receipt contains a digest of the observations. In the corresponding owner workspace run `slop spine receipt tester --run RUN` with the confirmed proof Run. A failure blocks delivery. After a fix freeze and prove the new candidate and also send and pick up `recheck`.

Run one `slop review run --mode diff --candidate ID --prompt-file PROMPT --guide GUIDE` from the primary with its ID. The reviewer gets clean copies of all frozen members. A changed member or new repository requires a fresh combined review. After committing the frozen trees run `slop --json deliver --check` to check every member without pushing. Run delivery separately from each target workspace. Check this flow against local Git remotes with `cargo test --locked -p slop --test session_launch gate_and_proof_delivery`.

## Stage the Rust workspace

The installer reads `dist/` in its working directory. Running it from the source checkout selects the legacy instructions even if `slop render --check` passes. From the matching source root, use a trusted `slop` on PATH and a fresh private directory. Stop on any error.

```sh
stage=$(mktemp -d)
mkdir -p "$stage/src/claude"
cp -R assets/skills "$stage/src/"
cp -R assets/plots "$stage/"
cp -R assets/home "$stage/plots/"
cp src/permissions.toml "$stage/src/"
cp src/claude/settings.json "$stage/src/claude/"
cd "$stage"
slop render
slop render --check
slop install --diff .claude/CLAUDE.md .codex/AGENTS.md
```

Check both rendered global files for `slop cellar status`. After approval run `slop install .claude/CLAUDE.md .codex/AGENTS.md` there. Compare each installed file with its counterpart under `dist/claude` or `dist/codex`. Repeat the preview and expect no changes. Use a disposable home for tests.

## Developer tasks

For a focused mutation check, put `cargo-mutants` 27.1.0 on the developer PATH. Run `cargo run --locked -p xtask -- mutate --file crates/slop-tools/src/ci/mod.rs --re 'replace text .*xyzzy'`. Expect one caught mutation. Omit `--re` for the entire file. A failed baseline, empty selection, timeout, missed or unbuildable change fails the check.

On macOS only, `cargo run --locked -p xtask -- vm-gh-login <machine>` requests GitHub web login inside a running macOS Tart guest created after the launched workspace. The same worker must start the guest and call the task. Host login stays blocked.
