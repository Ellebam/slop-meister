# Test the Rust candidate

Run [Rust checks](../CONTRIBUTING.md#rust-candidate) separately. After `cargo build --locked -p slop`, run `PYTHONPATH=. python3 crates/slop-setup/tests/doctor.py target/debug/slop` on both hosts. On Linux with bubblewrap, substitute `fixture.py` for `doctor.py` to check [four clients](../fixtures/minimal-workspace) and single faults. Check [private patterns](context-layer.md#private-identifier-patterns) with `slop check --mutate`. Run `cargo test -p slop-setup tart_twenty_reloads -- --ignored` only in Tart.

Time local update and rollback with `python3 crates/slop-setup/tests/local.py target/debug/slop`. The [two-host drill](../CONTRIBUTING.md#hotfix-drill-before-switching-workstations) also includes push, signing and verification.

Run `cargo test --locked -p slop --test adversarial --test session_launch`. [Refusal fixtures](../fixtures/security/refusals.json) check proof roles, guards, prompts and disabled services before external contact. Workspace tests cover approval, transport, write receipts and ownership. On disposable launches, expect occupied release and dirty removal to fail. Release open claims, reconcile closed issues with `slop claims close`, then remove the worktree. Verify the branch survives and the pin disappears.

`cargo run --locked -p xtask -- record kickoff` preserves differences. Compare with `cargo test --locked -p slop-testkit --test parity -- --nocapture`. Both implementations must match. Select one with `SLOP_PARITY_BIN=python` or `slop`.

## Developer tasks

For a focused mutation check, put `cargo-mutants` 27.1.0 on the developer PATH. Run `cargo run --locked -p xtask -- mutate --file crates/slop-tools/src/ci/mod.rs --re 'replace text .*xyzzy'`. Expect one caught mutation. Omit `--re` for the entire file. A failed baseline, empty selection, timeout, missed or unbuildable change fails the check.

On macOS only, `cargo run --locked -p xtask -- vm-gh-login <machine>` requests GitHub web login inside a running macOS Tart guest created after the launched workspace. The same worker must start the guest and call the task. Host login stays blocked.
