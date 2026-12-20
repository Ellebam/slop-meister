# Session testing and evidence

## The diff check and readable handoff

The worker and support each run the [test guide](../assets/skills/test-guide/SKILL.md) and [delivery proof](testing-rust.md#prove-a-delivery) independently. Both must exercise the real user path before readiness or merge, including when end review is off. Reviews are advisory and cannot substitute for test results. Record each candidate, host, observable outcome, refusal and remaining operator action. Keep full logs with their producer. Follow the [task summary](../assets/skills/execute-plan/task-summary.md).

## Run real session QA

Run `task test:live` once with approval and existing Claude and Codex sign-ins. It uses one paid session per tool. Each gets the same notes app in a disposable worktree with a synthetic home and a stopped local board. The opening must explain the local or synced choice, recommend one option, identify the locked device and leave a plan with three proof routes and a live check. Product edits fail the test. Stop if either client needs a fresh login.

### Live read matrix

Selected reads need real sessions, because a scripted model cannot show that a worker reads on the first try. Use a sample plot declaration kept outside the repository that selects `jira-read` and `confluence-read`, with the machine-local sample profile. Run proof sessions with `--proof-for` from a worktree of the pushed branch on each workstation. Each row is one fresh session that runs one `--issue` read and one Confluence page or search read with no human input:

- Codex, default and light model, reasoning high.
- Claude Code, default and light model, effort high.

Run all four rows on each workstation. Record the session record and success code only, never provider content. The matrix never runs in `task check` or CI.

## Evidence and diagnosis

Keep proof in the task notes and raw test output in private scratch storage until acceptance. Do not copy customer data, credential values or native transcripts into a pull request.

## Automatic post-plan workflow checks

Run the [delivery test](testing-rust.md#prove-a-delivery) to check candidate identity, receipt ownership and rejection of changed files.

## Issue claim fixtures

The [claim tests](../crates/slop/tests/session_launch/claims.rs) use a synthetic issue service and local Git repositories.
