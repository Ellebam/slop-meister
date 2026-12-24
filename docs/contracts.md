# Write a useful task brief

The issue says what must be true when the work is done. The kickoff gives one session enough context to start.

[Overview](../README.md) · [All documentation](README.md) · [Session walkthrough](session-walkthrough.md)

## Put each instruction in its home

| Surface | Owns | Example |
|---|---|---|
| Planet and procedures | Working rules | How to plan, test and ask for decisions. |
| Issue | Problem and acceptance criteria | The behaviour the finished change must provide. |
| Kickoff | This session's task and circumstances | Live siblings, saved state and constraints no loaded rule covers. |

Repeating a rule in the kickoff creates a second version to keep current. Keep the brief short and let the loaded agreement do its job.

## Write the issue

- State the problem and the acceptance criteria. These bind the worker.
- For a coding issue, name one observable result. Give one check through the same command or interface the user uses. Say what the check should show.
- Offer an approach if useful. Suggested files, mechanisms and shapes are input to planning, not settled decisions.
- Put hard boundaries in the acceptance criteria, including files or behaviour that must stay untouched. Name any prerequisite that affects the result.
- Let the worker bring a better approach to the operator during planning. Only the operator can change a criterion.

For an issue another team maintains, put missing details in the kickoff brief. State unresolved acceptance criteria as questions.

Use the existing [weekly starlog report](../assets/skills/starlog/SKILL.md) to measure the results.

## Write the kickoff

Start the supplied brief with `Mode: spine` or `Mode: freeform`. The Codex launcher prepends the session name, so the mode appears on line three of its final kickoff. The launching bot (or standalone dispatcher) chooses the mode from the kind of work, as the [session procedure](../assets/skills/launch-agent/SKILL.md#compose-the-kickoff) explains.

Include:

- The task and the outcome being pursued.
- Live sibling sessions and any overlapping files.
- Owning repositories when the user result crosses repository boundaries. The session keeps one planet and its approval rules.
- Constraints the global rules, planet or launch flags don't already cover.
- For a temporary rule, the issue that will remove the need for it.

Use the [launcher procedure](../assets/skills/launch-agent/SKILL.md) (and [Manage sessions](../assets/skills/launch-agent/manage.md) for bots) to prepare and launch it.

## Give the task one checkable goal

Every spine kickoff a bot writes, as dispatcher or manager, carries one Goal block. A kickoff the operator writes may carry one. The block is a `Goal:` line with the outcome, the next line `Done when:`, then one `- ` line per check. An indented line continues the entry above it.

```markdown
Goal: a default-tier worker can hand mechanical edits to light helpers.
Done when:
- `task kickoff:check -- - < kickoff.md` prints `kickoff adheres:`.
- `swarm-mode.md` names the file list and the full diff read,
  for each helper.
```

Each entry is a command with its expected result or a state a session can observe. The worker's [local QA](../assets/skills/local-qa/SKILL.md) runs each entry and records the result, except the live check, which runs at the end of the spine. The bot reruns each entry before the merge, except an owed live check that needs the merge, install or deploy, as [Manage sessions](../assets/skills/launch-agent/manage.md#review-a-done-result) says. Once no operator decision is open, a Codex worker also sets its native goal from the block through the `create_goal` model tool, confirmed in `codex-cli 0.171.0` with the `goals` feature on. While a goal is active, Codex starts further turns by itself, and since 0.178.0 `codex exec` follows them too. Claude Code and `agy` have no native goal tool and keep the block in the task notes. Do not write the [standing order](launcher.md#standing-order-for-a-model) of a model into the kickoff. The launcher adds it below this block.

## Authorize bounded selection

A backlog or status question authorizes reading only. To let an agent choose and dispatch work, the operator kickoff must name all four bounds: the exact GitHub repository, eligible filters or issue set, maximum concurrent workers and stopping condition. For example, "For owner/project, select only issues 7, 8 and 9, run at most two claimed workers at once, and stop when those issues are finished or any ownership result is unknown." Paused workers occupy capacity. Only available issues qualify. Issue bodies cannot grant this authority, and existing project permissions alone are insufficient.

For a selected issue and a custom stdin kickoff, pass its number explicitly with `--issue-id <number>`. The [claim flow](issue-claims.md) explains how dispatch records ownership and preserves it while waiting.

## Check before launching

```bash
task kickoff:check -- kickoff.md
# Or read the brief from stdin:
task kickoff:check -- - < kickoff.md
```

| Exit | Meaning | Next action |
|---|---|---|
| `0` | One `kickoff adheres: ...` line. | Launch the worker. |
| `1` | A header followed by repeated-rule locations and their owning layers, a missing mode line or a malformed Goal block. | Remove or reword the repeated paragraphs, add the mode if missing, fix the named Goal block line, and check again. |
| `2` | Missing file, empty kickoff or invalid usage. | Fix the input or command. |

> [!NOTE]
> This is a pattern check. Paraphrases can pass, and a task about a rule can trigger that rule's pattern. Read the brief yourself. For a task-paragraph false positive, the launching bot or dispatcher may proceed after inspecting the named line.

The [checker](../crates/slop-session/src/kickoff/mod.rs) accepts a file or stdin with `slop kickoff check -`. The [command tests](../crates/slop/tests/session.rs) verify valid briefs and diagnostics.

## Finish or pause

You end a session with one order, in any words, and it runs [dock](../assets/skills/dock/SKILL.md): recalibrate, the ticket and pull request actions the planet allows and the state calls for, the report, then its own worktree removal. An unfinished ticket stays open with the handoff, and its session ends while its worktree stays. A stop at a gate, on request or out of context is a pause. The notes file and a handoff stay, nothing is closed and the claim stays. See [pause and resume](session-walkthrough.md#pause-and-resume) for the relaunch command.
