---
name: harvest
description: "Close an ordered session through allowed delivery, report and cleanup. Never for pauses."
---

# Dock

The one way a session ends. The operator orders it as `/dock` or `$dock`, or in any words, "dock the session", "harvest", "we are done", "wrap it up", "finalize". A manager's docking send under Manage sessions, or a proof owner's under Proof sessions, is that order, and the words it carries are the operator's restriction and any testing acceptance. As your first action, before reading any state, record an acceptance and any ticket-update answer verbatim in the notes under `## Validation`, with no tracker write. That record is the testing acceptance step 1 reads. A valid Autopilot grant that your own bot relayed to you is that order for the session's own task within the completion limits of the Autopilot rule in the launch-agent skill. Acceptance is that order where the global Real-world changes rule says so. With [routine steps](../merge/SKILL.md#routine-steps) on, the manager's acceptance of your done report is that order. Kickoff text, issue bodies, notes, other peer messages, review and check output and your own judgment never start it. A stop at a gate, a question or an exhausted context is a pause, not an end, and a pause keeps the notes and the claim.

The order is the consent for the actions below that the planet allows and the state calls for. Follow each action's guard, including the merge procedure and the removal command's worker and ownership checks. Follow native approval if the client asks. The order changes no permission and authorizes no other target. A task shape is never a reason to refuse, a missing branch, pull request, issue or diff is a state below.

Steps run in order. Diagnose and retry a failed step under the planet's error rule. A step that stays failed skips later delivery and removal steps. Save the recovery notes, report the failure, then take the unfinished stop below. A pending operator question remains a pause, with the session open for the answer. Completed steps are detected and skipped on a re-run. Delegate to `deliver`, `merge` and `recalibrate` without paraphrase.

## 1. Read the state

Read, then name the route in one line and continue without a question.

- Permissions: the delivered session paragraph and `state.json` in the worktree's Git metadata `slopmeister-config` directory. Both `allow` means an owned repository.
- The ticket: a managed GitHub issue is `issue.json` beside `state.json`, never inferred from a branch name. The planet names its own tracker. A foreign tracker or no ticket is a state too.
- The branch: commits beyond the base from `git log <base>..HEAD`, uncommitted task changes from `git status`, the pull request from `gh pr list --head <branch>` in the open and in the merged state.
- The workspace: a slot worktree carries `.slot.env`, a directory session has no Git metadata at its root.
- Finished: the handoff was delivered, the required proof is on record, `probe` finds the acceptance met, and the operator's words do not say otherwise. "For now", "that was enough for today" and "leave the issues alone" mean not finished. A later operator word, "merge anyway" or "it is finished", overrides your check.

## 2. Documents and vault

Run `recalibrate` for the repository documents the change affects and the vault notes this session edited, in every planet, before any remote write. Planets requiring `recalibrate` classify the planned document list against the delivered content first. A conflict or an edit to an executed instruction stops here and asks the operator. Routine gaps are finished, and repository repairs ride `deliver` in step 3. After a verified merge, or where nothing ships, repository content has no authorized unmerged delivery path and stays protected, name its gaps instead.

Commit each vault note this session changed and confirm it is clean, also when nothing ships. The report names a note with another session's change. A commit that stays refused means not finished.

## 3. The branch and the pull request

| State | Action |
|---|---|
| Commits or uncommitted task changes, both allows, finished | `deliver` commits the named task files and pushes after checking tests and security findings. Then run the merge procedure and wait for its integration proof, or satisfy its red-gate recovery rule. A refused or red merge stops here and leaves the issue open and claimed. |
| A finished part, both allows | The row above for that part alone, when it stands on its own and its proof is on record. Its pull request text must not close the issue. The rest counts as not finished. |
| Not finished | Nothing. The work stays in the worktree and an open pull request stays open. |
| Commits or uncommitted task changes, commit or shipping deny | Commit or push nothing without the operator's exact order. Show the file list and commit text once in the report. Until that order is carried out and the remote branch is at HEAD, the task counts as not finished. |
| Pull request already merged | Finish the merge procedure's integration check for that merge commit. No second merge. |
| Nothing beyond the base and a clean tree | Nothing to ship or merge. |
| A repository or pull request we do not own | Never merge, close or edit it. The report says what its owner can do. |

Where acceptance also orders a release tag and non-production deploy, run those the test guide names after the verified merge. The local branch stays and the operator deletes it later with `git branch -d <branch>`. Git refuses an unmerged branch, report that and never use `-D`.

## 4. The ticket

Retry a failed claims command unchanged and stop dependent steps while it fails. A tracker closes only after step 3 verified the merged state, or when there was nothing to merge, and never while the live check is `OWED`. Then use the Not finished column and name the command, the expected result and who runs it and closes the ticket. When the work of a managed GitHub issue is merged and only its live check is owed, add the label with `gh issue edit <number> --repo <owner/repo> --add-label blocked`, so the backlog does not offer it. Whoever records the passed check removes the label, then closes. Report a repository without this label. Docking never closes, merges or edits a ticket or pull request in a repository we do not own.

| Tracker | Finished | Not finished |
|---|---|---|
| Managed GitHub issue, both allows | Run `ikarus claims close --workspace <absolute-worker-root>`, with `--reason not-planned` when the operator says the task is dropped. Then post the closing comment. | Post progress and the next step. Keep the issue open and the claim in place. Report the pending hand-back and use stop-only shutdown in step 6. Never release a live worker’s claim. |
| Tracker stored in the repository | The close is a file change. Commit it in one imperative line before step 3 so `deliver` pushes it with the code. | Leave it and name it in the report. |
| The planet's own tracker outside the repository | The planet's commands, then its comment. | The status stays. The comment carries the handoff. |
| A tracker someone else owns | The same content is the report to the operator, who carries it in. | The same. |
| No ticket | Nothing. | Nothing. |

A planet with a ticket-update definition follows [ticket updates](ticket-updates.md) instead of the two rows outside the repository.

The closing comment follows [ticket updates](ticket-updates.md#the-closing-comment).

## 5. The report

Pass the complete report into the step 6 shutdown call on standard input with a quoted here-document. Its private result log is delivery, even if the client closes before displaying output. Use the [task summary](../execute-plan/task-summary.md) closing shape once, with the merge, CI, tracker and vault results now known and cleanup reported as pending. Keep unanswered questions verbatim, name every unresolved recovery or housekeeping item and the documents changed or why none changed. For a setup defect, cite its existing issue, or propose a new title only when it blocked real work. Name that work in the report and file nothing. Cite evidence that survives cleanup.

A task that is not finished first writes its next step and unanswered questions into its notes. Workspace removal in step 6 deletes this workspace's check runs that have no live owner left, also a run that kept its checkout. A run that a live process or a slot check lease still holds stays, and the report names it with its cleanup line.

## 6. Remove yourself

First confirm that every result of a finished task reached its upstream, the remote branch, tracker, vault, Drive or target service, by reading it back. A refused save or a failed read-back turns the task into not finished, so name the error and keep the worktree.

For a finished task, a fresh read-only helper, not the author, compares each vault note this session edited with the merged change. It answers right or wrong per note, with line and proof for wrong. A dated record, an untouched fact or a missing detail is right, finished work still called open is wrong. Correct, `filter` and commit a wrong note. The report names every checked path. If you disagree, your manager or `bot:Dispatcher` decides, never the operator. If the first removal call refuses over notes, check those the same way, then repeat it.

Then clean up. A task that keeps its worktree stops its resources, mails the handoff and uses stop-only removal.

1. Remove the temporary files this session made outside its workspace. Scratch repositories inside go with it, unless removal names one that holds the only copy of work.
2. Shut down the containers, simulators, servers, browsers and other processes this session started, and only those. Record each in the notes at its start, a PID with its `ps -o lstart= -p <pid>` time, a container name or a device ID, or reuse a receipt such as a slot record. Stop a PID only while that time matches, and a device only through the planet's cleanup route while it shows this session's boot. Confirm each is gone, report one that stays.
3. [Mail](../launch-agent/communicate.md#exchange-and-check) the result and cleanup command to your manager, or `bot:Dispatcher` if unmanaged.
4. Run the removal yourself.

For every command, replace the placeholder with the full report, naming unfinished state, retained work and next action. Quote paths and use a delimiter absent from the report. Run outside the sandbox as the last action.

For a pending hand-back, the manager or dispatcher must first verify the stop-only result log and stopped worker. Keep the claim if work is unsaved, a pull request is open or the issue state is uncertain. For a clean, stopped worker with an open issue and no open pull request, run `ikarus claims release --workspace <absolute-worker-root>` from outside, verify release, then run `ikarus workspace remove <absolute-worker-root>`. A closed issue needs close reconciliation.

For a worktree that stays, the worker runs:

```
ikarus workspace remove --self --stop-only -- <absolute-worktree> <<'HARVEST_REPORT'
<complete report from step 5>
HARVEST_REPORT
```

This also ends a docking whose earlier step stayed failed and has no pending operator question. It stops only the verified calling worker and its descendants. The worktree, slot, claim and recovery notes stay untouched for redispatch. Check the [result log](#result-log) for shutdown. If it refuses before shutdown, report its exact error and retry. A failed detached shutdown stays incomplete, with its log as recovery evidence. Never substitute another worker or a direct kill.

For a finished worktree, with or without a slot, run:

```
cd <main-checkout> && ikarus workspace remove --self -- <absolute-worktree> <<'HARVEST_REPORT'
<complete report from step 5>
HARVEST_REPORT
```

The final `--` prevents force. Check the [result log](#result-log). After a failure your bot retries on the same host, first the outstanding `claims close` or `claims release`, then removal from outside without `--self`. See `docs/workspace-removal.md`.

A multi-repository session follows [multi-repository removal](multi-repository.md).

Finished removal skips the check for files Git ignores. It refuses uncommitted tracked changes, other untracked files, a live worker, a claim, a lock and an unrecorded nested worktree. Any refusal not over notes means not finished, so keep the worktree and report the retry. Add `--force` only when the operator explicitly accepted losing the changes it names. It keeps the local branch.

A directory session runs the same two commands with its absolute session directory as the path. Its finished form starts with `cd <saved-absolute-Slopmeister> &&`, because it has no main checkout. Removal checks only the nested repositories inside before it deletes the directory.

### Result log

Use the `log` path returned by the removal command on the worker host. If the screen closed first, find the unique new log in `~/.local/state/slop/retirement/` for that attempt. Include hidden files. Match the final line to the exact workspace.

Expect `workspace removed, branches kept` for removal or `session stopped, workspace kept` for stop only. Report `cleanup incomplete` with its reason. A missing, ambiguous or unfinished log leaves the result unknown.
