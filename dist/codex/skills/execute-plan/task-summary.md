# Task summary

Use this guidance for the `sow` message, freeform opening and closing, testing handoff, halt, blocked exit, harvest report and tracker closing comment. Turn end alone is not a handoff.

## The operator summary

The operator reads on a phone and must decide in under a minute. Start the message directly with its first label (Goal or Result), with no intro or status line before it, and keep every label before Details in exact order.

- Plain words only before Details, with zero backticks anywhere before Details (not even around single words or names). Use the operator's own term for each existing thing and explain a technical term you cannot avoid in the same sentence. Say what exists today, one real example of the problem and what the user gets. Keep no file path, line number, command, code, link, commit hash or step name before Details. Put identifiers, links, pros and cons and board details under Details.
- Keep the summary before Details within 200 words and the whole message within 350 words. Before sending, check the exact draft with a quick local command for word counts and zero backticks before Details, then send that draft unchanged.
- Move detail that does not fit to the pull request, notes file or linked receipt, and say in one line where it is. Lead with any blocker, failed proof or non-clean merge state, and keep review verdicts and scenario statuses in their exact wording.

Where the decision board is set up, post each open operator decision on the [board](../board/SKILL.md) first. Name the options and the one option you recommend in Your call, and put pros, cons, each board number and the board link under Details.

## The opening message

```markdown
**Goal** <today's problem with one example and what the user gets>
**Plan** <smallest path first, what is cut and why, then what you will do>
**New** <each new rule, process, command, credential, schema, setup step, test, document, file kind or recurring record, what it replaces or why nothing can go, and the existing tool tried and why it fails, or "Nothing new.">
**Your call** <each open fork with its options and the one option you recommend right here, or "There is no open choice. Answer the board question or reply go to approve.">
**Risk** <the main thing that could go wrong>
**Proof** <proof depth and any operator-only action needed>

**Details**
<board numbers and links, option pros and cons, what you read and build, first acceptance command and expected result, what you leave out and the notes path>
```

## The closing message

At testing handoff, lead Result with any failed or blocked check and its effect. Give its exact status and any later fix evidence under Details. Ask for acceptance only when the required proof permits it. When ready, start Result with what the operator needs to try, for example “On your phone, sign in and check that your orders appear.” Open Details with any link, command or steps needed to do this. Keep each action with its expected result. Leave passed scenarios in the evidence. Ask once in Your move. Say in Weak whether the change is easy or hard to undo and what it can break, so the operator knows how closely to check it. If there are no operator-only checks, ask only to accept the evidence. Keep any separate consent on its existing route.

```markdown
**Result** <the outcome in one sentence>
**Proven** <open with "In the real system" or "Local only", then say by what, with the exact review verdicts and scenario statuses>
**Weak** <what is weak or was not checked>
**Your move** <the one thing the operator does next, in plain words>

**Details**
- <At testing handoff, put the remaining operator-only checks here when steps are needed.>
- This work follows <issue link>. <Explain each operator decision that departs from the issue.>
- I <applied or dropped> <review finding or scenario that did not pass> because <reason>. <Use one bullet per finding, or write "There were no findings.">
- Independent review: <value and detail of each delivery's line, one bullet per delivery, verbatim as `deliver` step 2 records it>
- Live check: <for a spine task, PASS, FAIL, OWED or N/A, then the command and the observed result, the exact owed command, or why no live check is possible>
- The pull request is <link>. Its merge state is <state>.
- The changed files are listed in <location, normally the pull request>.
```

## Ticket updates

When the session worked a ticket and the vault has `fields/<plot>/tickets.md` for its plot, the spine testing handoff and the freeform closing propose that ticket's updates. Read the definition and the ticket fresh through its read route. After Details, add **Ticket updates** with one numbered item per update the definition maps to the point this work reached. Each item names the ticket and its last-update time, then the field with its current and new value, or the exact comment text. An item built on a fact or mapping the definition marks unverified says so. The list is outside the word limits. Keep it with its exact texts in the task notes. The operator approves all, some by number, an edited version or none. Record the answer verbatim in the notes. No answer means none. A proposal is not consent. Approval of an item is consent for that exact update, which harvest sends. Without a definition, the handoff stays as above.

A halt or a blocked exit uses the closing shape. **Result** states the blocker and its diagnosis, and **Your move** opens with the recommendation.

The tracker closing comment has a different reader and survives cleanup. It opens with the same summary, keeps the full detail below it and has no limit on the whole. Where the plot does not fully own the project, it leaves out the `Independent review:` line, as `deliver` step 2 does for request bodies. List each changed file with its role in one line, state what a local file would tell the reader instead of pointing at a local path, and add the three retro lines last: went well, went wrong including every operator intervention and any step that changed no decision, worth changing. No taxonomy, score or counter.

## Evidence

Preserve actual review verdicts, scenario statuses and uncertainty. The operator can reopen any finding from its line. Link evidence near the claim it supports and retain unchanged originals with their producers. Missing evidence stays unproven. Never infer approval, regrade a scenario or claim later cleanup has happened. At harvest, cite evidence that survives cleanup.

Record each fact once, from the notes, Git state and existing producer receipts. Carry results into the handoff, not another report file, copied logs, phase or milestone table. At testing acceptance or a halt, give the report in the same response before the request. A completion notice, receipt list or test invitation is insufficient. After an authorized amendment or replacement review, replace stale facts and refresh the next handoff instead of repeating history. This guidance changes no workflow action or permission.
