#!/usr/bin/env bash
# The commands of the mac job in slop.yml. mac-local.sh runs the same file on your own Mac.
# GitHub starts each step with bash -e, but a called file does not inherit that.
set -e

# Test the workspace. A crate builds again when RUSTC changes, so this run sets it like the runs below.
rustc=$(command -v rustc)
rustdoc=$(command -v rustdoc)
RUSTC="$rustc" RUSTDOC="$rustdoc" cargo test --locked --workspace --no-fail-fast -- --nocapture

# Test with TMPDIR unset and short PATH
cargo=$(command -v cargo)
node_dir=$(dirname "$(command -v node)")
npm_dir=$(dirname "$(command -v npm)")
env -u TMPDIR PATH="/usr/bin:/bin" RUSTC="$rustc" RUSTDOC="$rustdoc" "$cargo" test --locked -p slop-transcripts -p slop-spine -p slop-session -p slop-serve -p slop-setup -p slop --lib --test workflow --test bots --test workspace
env -u TMPDIR PATH="/usr/bin:/bin" RUSTC="$rustc" RUSTDOC="$rustdoc" "$cargo" test --locked -p slop --test session --test session_remote
env -u TMPDIR PATH="/usr/bin:/bin:$node_dir:$npm_dir" RUSTC="$rustc" RUSTDOC="$rustdoc" "$cargo" test --locked -p slop --test host_conditions -- shared_umask_0002_repairs_keeper_config stray_file_in_worktrees_does_not_break_slot_scan plot_without_gate_refuses_shipping_and_allows_non_shipping launch_failure_never_reports_bare_cannot_run_command review_evidence_keeps_code_braces_urls_and_commit_hashes
env -u TMPDIR PATH="/usr/bin:/bin:$node_dir:$npm_dir" RUSTC="$rustc" RUSTDOC="$rustdoc" "$cargo" test --locked -p slop --test session_launch -- local_cargo_readiness_and_gate_work_without_cargo_on_path gate_isolates_node gate_prepares_slot_and_workspace_dependencies

# Build and start the program
cargo build --locked --release --target "$TARGET" -p slop --bin slop
cp "target/$TARGET/release/slop" "ikarus-$TARGET"
"./ikarus-$TARGET" --version
