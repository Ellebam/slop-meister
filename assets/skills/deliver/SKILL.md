---
description: "Commit, push and sync one PR per branch under saved permissions. Never merge."
---

# Deliver

Deliver once per branch. Repeat without duplicate commits or PRs.

Read the fixed session permissions. Commit and shipping allow grant standing authority for ordinary commit, push and PR create/update through the fixed helper on the saved owned repository and current non-default task branch after proof. The helper refuses main and the default branch. An operator order can authorize an exact commit when commit permission is denied. A saved shipping denial blocks the helper. Stop and hand off without pushing. Only a [restart with the option](../launch-agent/recovery.md#allow-shipping-in-one-session) changes it. If the client asks for approval, follow that request. Approval changes no saved permission. Directory sessions cannot ship. Merge needs the operator's order or [routine steps](../merge/SKILL.md#routine-steps).

Use GitHub via `gh`. Other forges use push-only and the planet’s change request route. Keep one open request per branch and report mergeability.

Use supplied message or PR hints, else infer from the changes.

## Process

### 1. Assess

List the primary and companions with the invoking Ikarus's `ikarus workspace repository status --workspace <primary>`. Apply this procedure to each changed repository under its own saved permission and remote. Run the fixed helper inside each member with that member’s absolute path as `--cwd`. Check every member’s test records before the first push. The helper refuses foreign sessions and mismatched permissions.

Run a companion's direct Git history writes and any push outside the fixed helper as `cd <companion> && git <command>`, never through `git -C <companion>`. This keeps the bare Git command spelling for clients that check it.

Run in parallel, `git status`, `git diff --stat`, `git log --oneline -5` to match the existing message style, `git branch --show-current`, `gh pr list --repo <saved owner/repository> --head <branch> --json number,url,state,body,baseRefName`, and a lookup of the task notes file if any.

Guard rails. On the default branch, stop and warn, never commit or push there. Nothing to commit, nothing unpushed, and no PR change to sync, report "There is nothing to ship."

### 2. Tests and security

Reviews are advisory. Only failing tests and open security must-fixes block a push on quality grounds. Keep permissions, branch protection, workspace checks and the test record guard. A required command that fails during setup is a failed test. Run it again after repair. Report tests that did not run and missing reviews plainly. Never count them as passed.

When only the newest default branch came in after a green `ikarus spine gate`, no second gate is needed. Fetch, merge it with a merge commit, run `ikarus candidate freeze` and deliver. The helper keeps the record, also over several such merges, when each merge is exactly what Git makes without a conflict and no file changed on both sides. In every other case it names the reason and the gate runs again. The benchmark, tester and recheck records never carry over. CI tests the merged head, so wait for it before a merge.

Anyone can flag a security must-fix. Give the location, reachable harm and evidence without private data. The worker records each finding on its own line under `## Validation` in the primary task notes, starting with `**Security Lens:** open must-fix`. The helper checks those lines on every delivery. Keep each open across candidate changes until that specific finding is resolved.

After repair, reproduce the original case on the fixed candidate. Only after that check passes, change that finding to `**Security Lens:** fixed` and include the input and result. An unrelated passing test or generic review cannot close it. Only the operator can dismiss a proven false alarm. Verify that decision through the usual operator route and record `**Security Lens:** refuted` with the counterevidence and decision for that finding. The worker verifies this evidence and authority, the helper does not authenticate notes.

### 3. Commit and push

1. Read the diff, `git diff` and `git diff --cached`.
2. If shipping is denied, stop and hand off. With commit denied, require an exact operator order for each unapproved action and verify the resulting commit against the frozen candidate before delivery.
3. If the changes span logically distinct concerns, make separate commits, one concern, one commit.
4. Inspect every `git status` entry, untracked files included, and stage only needed files. Check planet rules, run `filter` on the commit message and published text, and stop on any secret.
5. Stage the needed files by name, `git add <specific files>`, never `git add -A` or `git add .`.
6. Commit messages follow the global layer, one imperative line, no body, no attribution trailer, unless the project's log shows another convention, then match the log. A denied commit uses the native exact-command approval boundary.
7. Prepare the title and exact body under step 4 and check them with `filter`, then run `ikarus deliver --cwd <absolute worktree> --title <title> --body-file <absolute body file>`. Follow any approval the client actually requests. The fixed helper checks the declaration, the saved repository, remote and branch, and PR identity. It pushes without force or tags only when the remote branch differs from HEAD, creates or edits the PR only when its title or body differ, and reads each write back. It then reads mergeability up to five times two seconds apart and reports the answer without failing on it. It accepts no stronger action or arbitrary Git flags. Success prints one JSON line with `pr`, `sha`, `pushed`, `pr_action` (`created`, `updated` or `unchanged`) and `mergeable`. Failure prints `SPINE BLOCKED: shipping:` with the failed check or command and exits 1.
   When origin is not GitHub, run `ikarus deliver --push-only --cwd <absolute worktree>` as its own command, with nothing chained before or after it. It pushes HEAD without force to the remote branch recorded at launch, which may differ from the local branch name, creates that branch when origin lacks it and prints one JSON line with `sha`, `branch` and `pushed`. Add `--tag <name>` to also push a new pre-release version tag such as `0.2.1-dev1` that points at HEAD. It never moves or deletes a tag and refuses a release tag. For every other push, including a release tag, follow the global agreement's Real-world changes rule and any approval the client requests. The planet's own route opens the merge request.
8. Without CI run the plan's focused check in a clean checkout of that commit. Wait for all required results in the same turn. Freeze and retest CI fixes. On GitHub, find the run with `gh run list --repo <owner/repo> --branch <branch> --commit <sha>`, then run `gh run watch <run-id> --repo <owner/repo> --exit-status --interval 60`. On another forge, read the pushed SHA's pipeline through the planet's read route until it finishes. A refused push or a failed check means not finished. Record the PR URL, or the pushed branch where the helper writes no PR, and the shipped SHA in the notes. Git is the shipping state, the remote branch at HEAD with its open PR, or with no PR after `--push-only`, is shipped, anything else is not. After a failure or interruption, fix the named cause and rerun the same authorized command with the same inputs, a confirmed push or PR write is never repeated. Never bypass the helper or infer success from a launch line.

### 4. The pull request

For a session spanning repositories, record each confirmed PR URL in the task notes. After creating the eligible PRs, add links to the other session PRs in each exact body, run `filter`, and update through the same fixed helper. Read back every link. Preserve already confirmed writes on a retry and report any member still unshipped. No repository's permission authorizes another repository's write.

Pin every GitHub read and write to the saved owner/repository. The helper validates PR base and head identity against that repository. If an open PR already exists, do not create another. After earlier PRs are merged, include exactly one `Follows #<number>` line naming the latest merged PR in the new body. Keep that line on updates and retries. While the live check is pending, and always with [routine steps](../merge/SKILL.md#routine-steps) on, remove closing keywords from new and existing bodies. The helper refuses closed unmerged or ambiguous history and requires new commits on the merged PR head before creating a follow-up.

If no PR exists, base it on the default branch unless told otherwise. Read the commits for this request so the body covers the whole change, not just the last commit. For a follow-up, start after the previous merged PR head. Title under 70 characters. The body carries a summary and a test plan. Never add attribution lines.

### 5. Report

Use the [task summary](../execute-plan/task-summary.md). An `UNKNOWN` or `UNAVAILABLE` answer says only that, never that CI is blocked.

## Rules

- Never force-push, never amend, never bypass hooks.
- No secrets in the diff, including env files, credentials and tokens.
