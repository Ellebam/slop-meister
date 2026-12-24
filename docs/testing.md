# Testing Slopmeister

From a complete checkout with a current `origin/HEAD`, follow [developer setup](../CONTRIBUTING.md#set-up). Configure [owner-only identifier patterns](context-layer.md#private-identifier-patterns) outside the checkout. Use a fresh checkout for testing a change to the launcher's own managed files. Keep the existing worktree and all other sessions intact.

## Which command

| Command | What it checks |
|---|---|
| `task lint` | ShellCheck, Rust formatting, Clippy, dependency edges and the asset inventory |
| `task quality` | The built command, private identifiers, outgoing Git history, instructions, renders and sandbox |
| `task test:portable` | `cargo test --locked --workspace`, including integration and adversarial tests. On Linux the test homes go to `/run/user/<uid>` instead of the shared `/tmp`. If that folder is missing or open to others, it says so and uses `/tmp` |
| `task host:test` | Approval client, local services, browser views and dashboard against the built binary |
| `task check` | All four groups above |
| `task check:all` | The same gate plus the reviewed backup, push and escape mutations |
| `task test:live` | Three paid openings per host from an exact commit in a [private test home](testing-sessions.md#run-real-session-qa) after approval |

For a quick check run `cargo test --locked -p slop --test session`. Use the [Rust drills](testing-rust.md) to check update, rollback, private overlays, sandbox faults and individual mutations. A passing mutation run prints `intact passed, caught backup, push and escape`.

## Workstation and CI boundaries

Before publication, run the [six first replies](testing-sessions.md#six-first-replies-before-release) from the Mac through the local release command. CI uses offline fixtures for agent startup.

The [check workflow](../.github/workflows/check.yml) runs lint, quality and host jobs. CI uses synthetic patterns. Run the real private scan before committing. Each Node host test file in `task host:test` runs in its own process group with an external 360-second limit so a hanging test fails fast, terminates its child processes and names its file. Keep each browser file below 240 seconds in CI and split a slower one. The orbit page test ends itself after 240 seconds and names the step it was in. The [candidate workflow](../.github/workflows/slop.yml) reports the required tests result after the Linux and macOS workspace suites, including the follow-up suite on a hotfix and the unset `TMPDIR` and short `PATH` check on macOS. It also checks licenses, advisories, static build, setup, main and pull request attestations and installer refusals. See [environment boundaries](testing-environments.md).

When GitHub drops the `mac` job because no machine is free, run it on a local Mac. One run can cover several finished pull requests.

1. Make a scratch clone on current `origin/main` and merge each finished head with `git merge --no-ff <sha>`. Take only heads of this repository. Never run code from a fork on your own machine.
2. Run the commands of the `mac` job in the [candidate workflow](../.github/workflows/slop.yml) unchanged, with its `TARGET`, `CARGO_BUILD_JOBS` and `RUST_TEST_THREADS`. Set `GIT_CONFIG_GLOBAL=/dev/null` for them, because personal Git settings such as commit signing can fail tests that pass on GitHub.
3. Only when all commands pass, run `gh api repos/Ellebam/slop-meister/statuses/<sha> -f state=success -f context=mac-local -f description="Mac job passed locally on <combined commit>, <time> UTC"` for each merged head.
4. Rerun only the `tests` job with `gh run rerun --job <id>`. It accepts the status only when the `mac` job was dropped, never for a tag, a fork or a failed `mac` job.
5. A merge makes a new commit on `main`. When `git diff <combined commit> origin/main` is empty, set the status on that commit too and rerun its `tests` job. Otherwise `main` stays red until a run covers it.

## The diff check and readable handoff

Follow [session evidence](testing-sessions.md#the-diff-check-and-readable-handoff) and [delivery proof](testing-rust.md#prove-a-delivery).

## Test files and cleanup

Put command tests in the [binary crate](../crates/slop/tests). Reuse [isolated homes](../crates/slop-testkit) and synthetic local peers. Keep the Git identity local, use private temporary directories and restore files you changed. Never reuse live token stores or service sockets.

## Run real session QA

See [session testing](testing-sessions.md#run-real-session-qa).

## Evidence and diagnosis

Keep the command, exit result and first actionable diagnostic. See [failure handling](testing-sessions.md#evidence-and-diagnosis).

## Automatic post-plan workflow checks

Check the [proof and review flow](testing-rust.md#prove-a-delivery).

## Issue claim fixtures

Run `cargo test --locked -p slop --test session_launch claims::` to check claim and delivery behavior against local peers.
