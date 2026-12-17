# Test the Rust candidate

Run [Rust checks](../CONTRIBUTING.md#rust-candidate) separately. After `cargo build --locked -p slop`, run `PYTHONPATH=. python3 crates/slop-setup/tests/doctor.py target/debug/slop` on both hosts. On Linux with bubblewrap, substitute `fixture.py` for `doctor.py` to check [four clients](../fixtures/minimal-workspace) and single faults. Check [private patterns](context-layer.md#private-identifier-patterns) with `slop check --mutate`. Run `cargo test -p slop-setup tart_twenty_reloads -- --ignored` only in Tart.

Time local update and rollback with `python3 crates/slop-setup/tests/local.py target/debug/slop`. The [two-host drill](../CONTRIBUTING.md#hotfix-drill-before-switching-workstations) also includes push, signing and verification.

Run `cargo test --locked -p slop --test adversarial --test session_launch`. [Refusal fixtures](../fixtures/security/refusals.json) check proof roles, guards, prompts and disabled services before external contact. Workspace tests cover approval, transport, write receipts and ownership. On disposable launches, expect occupied release and dirty removal to fail. Release open claims, reconcile closed issues with `slop claims close`, then remove the worktree. Verify the branch survives and the pin disappears.

`cargo run --locked -p xtask -- record kickoff` preserves differences. Compare with `cargo test --locked -p slop-testkit --test parity -- --nocapture`. Both implementations must match. Select one with `SLOP_PARITY_BIN=python` or `slop`.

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
