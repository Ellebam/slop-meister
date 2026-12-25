# Session testing and evidence

## The diff check and readable handoff

The worker and support each run the [test guide](../assets/skills/test-guide/SKILL.md) independently. The worker also runs the [delivery proof](testing-rust.md#prove-a-delivery) with the full gate, support does not. Both must exercise the real user path before readiness or merge, including when end review is off. Reviews are advisory and cannot substitute for test results. Record each candidate, host, observable outcome, refusal and remaining operator action. Keep full logs with their producer. Follow the [task summary](../assets/skills/execute-plan/task-summary.md).

## Run real session QA

With approval run `task test:live` once on the Mac and once on the Linux workstation from the same clean commit. Each run uses one paid session each for Claude, Codex and agy. Stop if a client needs a fresh login. Each gets the same notes app in a disposable worktree with a stopped local board. Claude uses the login home at startup and a disposable home for tools. Codex uses the signed-in profile. agy uses the existing login with its sandbox and credits off.

The test first prints the host and the launch arguments checked by local test clients for workers, proof sessions, dispatchers and guided reviewers. It checks full permission, explicit opt-outs and the refusal of agy proof sessions. These checks make no model calls. The signed-in notes exercise uses disposable workspaces and its own edit limits.

With separate approval, run `cargo test --locked -p slop-spine --test workflow live_guided_reviewers_run_tests -- --ignored --show-output` in the same private proof environment. Each host uses one real guided reviewer per tool. Check the mode, build number, test receipt, advisory result and test status for each tool.

Check the first opening even if a status follows it. For agy, use the final completed answer step because the combined result can include earlier tool updates. Keep any introduction inside that answer when checking the first line. Failures report only known heading names, counts or fixed diagnostics. A forbidden summary token reports its category and section without printing the text. Start with Goal and allow 20 to 650 words across seven nonempty sections. The goal must restate note persistence. The choice must compare local and synced storage and recommend an option. Repeated support and alternative wording are fine. Require the device unlock, task notes with three proof routes and a live check. Product edits fail the test. For Codex a second turn also fails it, because the session must wait for the answer.

Set `SLOP_PROOF_COMMIT` to the full commit SHA. On each host build that commit and install its test binary under `SLOP_PROOF_HOME`, a private directory with mode `0700` directly below a directory named by the SHA. Use a separate home per tester. The test compares the installed binary with the build and leaves the normal installation in place. Any exact commit works, including one without a remote. CI runs only offline checks.

Keep the private home outside Git checkouts. If a signed-in opening returns a reply and the reply or workspace check fails, read `$SLOP_PROOF_HOME/failed-<tool>-<pid>-<timestamp>.txt` on that host. Each failure creates a separate file with mode `0600`. Keep the text out of repositories, tickets, logs and mail. A client failure before a reply is available leaves no reply file.

For a private worker start, set `HOME` to that private installation and `SLOP_PROOF_LOGIN_HOME` to the signed-in home. Every Claude start uses the account that is active in Orca. `CLAUDE_CONFIG_DIR` counts only while no account is active and never for a folder of an Orca account. For the signed-in openings use the same profile as the Orca terminal. Setting `CLAUDE_CONFIG_DIR` on a host that normally leaves it unset can select a different trust store. Keep the launcher records and sessions inside the private home. The host command `ikarus --json worker live-starts --paid SHA256 UUID` needs the installed binary’s digest and the same fresh run ID on both hosts. Check both receipts for the run ID, host digest, tools and modes. The test checks Claude’s `bypassPermissions` and Codex’s `never` and `danger-full-access` in their native transcripts. agy reports no transcript mode, so the launcher checks its `always-proceed` settings before starting.

### Six first replies before release

Use the local release command from a clean trusted release tag on the Mac. It verifies and installs both signed candidates before calling the following check. The SSH alias must name the same Linux workstation for install and launch in `~/.ssh/slopmeister-remote.conf`. Both hosts need Orca, installed guards and signed-in Claude Code, Codex and agy. This uses up to six paid sessions. Keep host logins and this check outside GitHub Actions.

```sh
SLOP_LINUX_HOST="$host" cargo run --locked -p xtask -- live-starts "$mac_sha256" "$linux_sha256"
```

The release command checks the tag and supplies lowercase SHA-256 digests. The live check verifies the clean checkout and installed candidates without looking up remote refs. The installed `~/.local/bin/slop worker live-starts --paid` helper starts fresh directory workers. Each must confirm the candidate, prompt and model, then answer the notes exercise in its first reply. The same opening checks apply without file edits. A missing or wrong answer, a tool call, an incomplete host result or a cleanup error stops publication. Inspect both hosts for unfinished `slopmeister-start-*` sessions after interruption. Rerun the whole release check. The command reports success only after all six replies and prints no reply text. A failure names the tool, the stage and, for a wrong first reply, the rule it broke. A failure on the other host starts with `Linux:`. Native client histories stay on their hosts.

### Live read matrix

Selected reads need real sessions, because a scripted model cannot show that a worker reads on the first try. Use a sample planet declaration kept outside the repository that selects `jira-read` and `confluence-read`, with the machine-local sample profile. Run proof sessions with `--proof-for` from a worktree of the pushed branch on each workstation. Each row is one fresh session that runs one `--issue` read and one Confluence page or search read with no human input:

- Codex, default and light model, reasoning high.
- Claude Code, default and light model, effort high.

Run all four rows on each workstation. Record the session record and success code only, never provider content. The matrix never runs in `task check` or CI.

## Evidence and diagnosis

Keep proof in the task notes and raw test output in private scratch storage until acceptance. Do not copy customer data, credential values or native transcripts into a pull request.

## Automatic post-plan workflow checks

Run the [delivery test](testing-rust.md#prove-a-delivery) to check candidate identity, receipt ownership and rejection of changed files.

## Issue claim fixtures

The [claim tests](../crates/slop/tests/session_launch/claims.rs) use a synthetic issue service and local Git repositories.
