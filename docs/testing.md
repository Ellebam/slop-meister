# Testing Slopmeister

Choose the smallest [behavior check](../src/skills/implement/SKILL.md#test-purpose). [Prove each boundary](../src/skills/local-qa/SKILL.md#3-the-break-it-pass), including subject activity and controls for absence claims. Follow [local gates](../plots/slopmeister/local-qa-gates.md). Deterministic tests avoid paid requests. Prove decisions separately in real sessions. Name paths by [layer](architecture.md) and [subsystem](../CONTRIBUTING.md), tests by behavior and failure. Portable browser tests [require Node or Orca](../CONTRIBUTING.md#set-up).

Run [Rust checks](../CONTRIBUTING.md#rust-candidate) separately. Linux CI signs candidates and rejects digest, revision or bundle mismatches. Build locally on Apple silicon. Run `cargo test -p slop-setup tart_twenty_reloads -- --ignored` only in Tart.

From a trusted checkout, `slop update --local .` builds and runs your code with Cargo and selects it for new calls to `~/.local/bin/slop`. It requires an installed release. Use `slop update --rollback` to restore the previous version. Both binaries stay on disk. Time both switches with `python3 crates/slop-setup/tests/local.py target/debug/slop` after `cargo build --locked -p slop`.

Run `cargo test --locked -p slop-setup` for render parity and `PYTHONPATH=. python3 crates/slop-setup/tests/doctor.py target/debug/slop` on both hosts. On Linux with bubblewrap, run `PYTHONPATH=. python3 crates/slop-setup/tests/fixture.py target/debug/slop` to check the [sample workspace](../fixtures/minimal-workspace), including command references, links from all four clients and single faults. Run `slop check --mutate` with [external patterns](context-layer.md#private-identifier-patterns).

`cargo run --locked -p xtask -- record kickoff` preserves differences. Compare with `cargo test --locked -p slop-testkit --test parity -- --nocapture`. Both implementations must match. Select one with `SLOP_PARITY_BIN=python` or `slop`.

## Which command

| Need | Command | What runs |
|---|---|---|
| The developer tools | `task tools` | Exact `.venv` from committed `uv.lock`. Undeclared packages are removed |
| One subsystem while editing | `.venv/bin/python -m pytest tests/unit/<subsystem> tests/integration/<subsystem> -q` | Those tests, in one process |
| Lint | `task lint` | Ruff, format, ty on changed Python files, Vulture and ShellCheck at warning severity |
| Quality | `task quality` | [Size budgets](architecture.md#budgets), import rules and bounded exceptions, [private identifier patterns](context-layer.md#private-identifier-patterns) and plot style outside the allowlist, `render --check`, docs paths |
| The portable layers | `task test:portable` | `tests/unit` and `tests/integration`. The required `tests` check passes only when the unit job and all four integration shards pass in CI. |
| Core workstation gate | `task check` | the core catalogue with bounded concurrency, native layer and installed drift included |
| Optional Linux host layer | `task host:lint`, `task host:syntax`, `task host:test`, `task host:ha:check` | Ansible lint/syntax, synthetic role tests, Chromium panel and Ikarus tests and pinned-image HA configuration validation |
| The command inventory | `bin/slopmeister check --list` | every check with its layer, kind and phase, no execution |
| The real-session smoke | `task test:live` | one `sow` session per tool, only with the operator's consent, see [session testing](testing-sessions.md#run-real-session-qa) |
| Board-fallback live eval | `.venv/bin/python -m pytest -q tests/live/test_board_fallback.py` | opt-in `light`-tier bot eval, two sessions per tool, with a fake Orca item command and a board address that does not exist |

`--jobs` controls process concurrency. `task check -- --jobs 2` reduces machine load, `--jobs 1` serialises for diagnosis. `task check -- --report <report-path>` in the Git-ignored scratch directory in the task worktree keeps the JSON report and logs as evidence.

uv owns Python dependencies. `task tools` runs `uv sync --locked`, which creates `.venv` but refuses stale project metadata instead of rewriting `uv.lock`. Developer dependencies live in `[dependency-groups].dev`. Change a pin there, refresh only that package with `uv lock --upgrade-package <name>`, review the lock diff, and run `uv lock --check`. Install or update uv through the [workstation procedure](../src/skills/workstation/SKILL.md).

The development environment and product runtime are separate. Both require Python 3.14 or newer. Checks use `.venv/bin/python` and `.venv/bin/ruff` exclusively. `bin/slopmeister` runs the uninstalled checkout with system `python3`. Uv does not package the runtime. The workstation installer copies the self-contained vault modules behind an absolute platform-specific Python 3.14 launcher.

The [catalogue](../slopmeister/check/catalogue.py) declares every core check once with a layer, `portable` or `native`, and a kind, `lint`, `quality` or `tests`. Lint and quality run first, the three pytest layers run concurrently where safe, and installed drift runs last. Ordinary workstation invocations wait on one blocking file lock. CI, listing and cleanup bypass it. A failed command, a missing check or an interruption fails the complete gate, and a later pass never hides an earlier failure. The gate judges each check by its exit status alone. A dead pytest worker fails its layer, at the latest at the check's time limit.

`bin/slopmeister quality --inventory` reports runtime `oversized_400` and each exception's metric, ceiling, target and owner. That count excludes generated output, test data and binary fixtures. The [budgets](budgets.md) cap docs, skills and always-loaded renders.

Reviewers and interrupted or failed checks retain an unreaped leader until all non-zombie group members exit, then reap it. This anchors the group identity for repeated cleanup of descendants created during teardown. Children that call `setsid()` or otherwise leave the process group are stopped through their own run folder. Cleanup never signals an unchecked group after reaping its leader.

Every process a job starts inherits `SLOPMEISTER_TEST_ROOT`, its run folder. Nested gates append their folder with `:`. At job end, the runner stops its process group, then this user's processes whose exact `SLOPMEISTER_TEST_ROOT` or `TMPDIR` names that folder. Codex children can retain only `TMPDIR`. The runner checks birth identity before SIGTERM and SIGKILL. It reads environments through `sysctl KERN_PROCARGS2` on macOS and `/proc/<pid>/environ` on Linux. It never reads mixed arguments and variables from `ps` text. A process that exits during inspection or stop is treated as gone. If processes cannot stop or contents cannot be deleted, the folder and its `owner.json` stay. The log records `cleanup failed`. A passing job becomes failed. An already failed job keeps its exit code. Evidence stays in the log beside the report.

Every `task check` first clears leftovers of ended runs, and `bin/slopmeister check --clean` does only that for cleanup and debloat sessions and prints one count line. A run has ended when the gate recorded in its folder's `owner.json` has exited, judged by that process's birth identity. The cleanup stops this user's processes whose named run folders have all ended, then removes each `/tmp/htr.*` entry (`/private/tmp/htr.*` on macOS) that is a real directory owned by this user, holds a regular `owner.json` owned by this user, has ended and is named by no remaining process. A prefix, PID or age alone never authorizes deletion. It never follows a link, never touches a folder without `owner.json`, a folder whose gate is alive or `/tmp/cfd.*`, and it is safe beside another worker's running gate, including one on older code, whose `owner.json` names its live gate. A hard-killed gate cannot finish its own cleanup, and the next gate start covers it. There is no background cleanup process.

Plot declaration and claim tests run in portable layers. Native dispatch needs the platform sleep guard and fixed Python, curl, OpenSSL and 1Password runtime. Native install needs installed clients or host services. Its shared model stand-in returns per-tool `safeguard_results` when Claude requests them, so the real client reaches its native permission rules. An unavailable safety service fails proof with the client's reason, while an explicit flagged verdict proves a classifier refusal. These synthetic verdicts do not prove live classifier decisions. Service context tests with fake credentials and transport run in portable integration. Real client, curl and certificate checks stay native. Native slots need process and socket inspection. Native vault drive-sync needs real rclone. Board tests run in the portable layers on a scratch store at 127.0.0.1. `task host:test` runs the Ikarus tests in Chromium, and one of them answers a question on the Decisions page against the real board from this checkout. Launcher changes use `.venv/bin/python -m pytest -q tests/unit/launch tests/integration/launch`, and live delivery stays a real session test. Launcher fixtures fake `pgrep` with an empty process table.

Vault changes use `.venv/bin/python -m pytest -q tests/unit/vault tests/integration/vault`. Portable fixtures use disposable subject trees and external bare repositories. The optional Obsidian adapter has its own fake-command tests. The scheduled-script overrides select its vault, Git directory, log and notification suppression, and its bundle follows the vault. Production defaults remain the installed paths.

Host checks stay outside the core catalogue and run in their own CI job. Install the optional `host` Python group and pinned browser dependencies through the [host guide](../host/README.md#check-without-deployment). Run executable fixtures inside an isolated container on a shared machine. The separate HA checker controls Docker without mounting its socket into that container. These checks apply no playbook and prove no live account or service.

Use `task check:all` to add mutation testing. `bin/slopmeister mutate --file <changed-python-path> --tests <test-directory>` runs mutmut in a private temporary copy and reports surviving changes on edited lines. A timeout leaves the result incomplete. Narrow the selection or increase `--timeout`. Use `bin/slopmeister check --list` to see selections and `task check -- --report <path>` to keep a machine-readable report and logs.

## Workstation and CI boundaries

The [environment guide](testing-environments.md) names CI, workstation and real-session prerequisites, installed drift behavior and temporary-fixture boundaries. It also says how a flaky test is recorded.

## The diff check and readable handoff

[Repository checks](launcher-recovery.md#repository-checks) cover delivery, recovery and companion push branches.

See [the diff check and readable handoff](testing-sessions.md#the-diff-check-and-readable-handoff).

## Test files and cleanup

Native Codex clients load the project configuration of an enclosing Git checkout by default, so the test fixture disables project root discovery to keep checkout settings out of test runs.

Each deterministic test gets a fresh `HOME`, a private `.local/bin/slopmeister-vault` first on `PATH`, and no inherited vault, client or XDG overrides. Its own test fixtures can replace these defaults. A direct run whose `TMPDIR` the installer refuses as a session parent, such as a launched worktree's `.slopmeister-tmp`, moves its scratch to `/tmp`. The gate's own run folder stays. Each integration test also gets refusing stand-ins for `gh`, `glab`, `claude` and `codex` first on `PATH`, and it fails when it reached one, so a test that needs such a tool prepends its own fake. The failure names the call and the test that started it, because a background process can call after its test ended. The guard applies after the per-test fixture sets `PATH`. A process started by a session-scoped fixture before the guard keeps its original `PATH`. A tool path resolved at import also keeps the original executable. A test or subprocess that replaces `PATH` can leave the stand-ins out. No host tool call is known through the first two paths. Paid live modules declare `real_home` for existing logins. Test finalizers remove owned scratch with locked-tree deletion. Live smoke tests retain logs after removing worktrees. Timeouts bypass finalizers. The gate stops owned processes and removes their scratch. Killed direct runs can retain scratch. Installed drift runs outside pytest. Listener fixtures retain port-0 sockets.

Where a vault is set up, native harvest proof runs create one run folder `slopmeister-<task>-<tool>/` per fresh session in the vault's `_system/test-fixtures/`, planted and driven from the task's test guide. The fresh session maintains the run folder before its handback, and harvest verifies it. Derive any index expectation from the actual file shape and permitted paths, never an assumed README table row. After acceptance and authorized cleanup, remove only exact recorded test files whose bytes match the expected final state, preserving unrelated or changed files. Use `slopmeister-vault commit` for the named vault paths. Whole-vault manifests taken before and after every turn show changes outside the scenario's paths. The [test-guide examples](../src/skills/test-guide/SKILL.md) cover scoped first-turn instructions, attributable operator answers and owned-file cleanup.

No automated test writes into the real vault, vault tests run against disposable subject trees under their own temporary directory. A leftover note in the vault's `_system/test-fixtures/` is removed only by exact path with operator approval, and only while `vaultgit ls-files --error-unmatch -- <path>` succeeds and `vaultgit status --porcelain -- <path>` prints nothing, both checked immediately before the delete, so history can restore it. Commit the removals by name with `slopmeister-vault commit`. A prefix, marker or age alone never authorizes a removal.

## Run real session QA

See [session testing and evidence](testing-sessions.md#run-real-session-qa).

## Evidence and diagnosis

See [session testing and evidence](testing-sessions.md#evidence-and-diagnosis).

## Automatic post-plan workflow checks

See [session testing and evidence](testing-sessions.md#automatic-post-plan-workflow-checks).

## Issue claim fixtures

See [session testing and evidence](testing-sessions.md#issue-claim-fixtures).
