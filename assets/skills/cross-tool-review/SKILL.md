---
name: cross-tool-review
description: Independent review by the other tool, automatically at spine steps 3 and 6 and before a freeform delivery's push, or explicitly for an ad-hoc review. Verify and prune the findings.
---

# Cross-tool review

The other tool reviews the plan or proved diff like a colleague's pull request, running what it needs in the real implementation and changing nothing. Review every new spine plan at step 3 (unchanged follow-ups follow `execute-plan`). Run one diff check for every delivery changing executed behavior (including skills, plots and globals) at spine step 6 and in freeform before first push (including harvest's `deliver`), unless the operator excepts that named delivery (`deliver` step 2). Documentation-only work changing no executed instruction records `Independent review: N/A`.

Support, the independent tester and the Reviewer each prove the change in the real implementation (including any declared end-to-end environment, from a clean checkout of the frozen head before the push question) and add at least one input or flow of their own beyond the worker's guide. For changes with a visible UI, capture and verify phone (`390x844`) and desktop (`1440x900`) screenshots (for `desktop`-skill windows, keep its no-copy rule and describe the viewed screenshot in text).

Reviews stay short and end: check real gaps and bugs affecting acceptance, users or data. Minor style points and unlikely edge cases never start another fix round, and reviewing a fix checks only that fix. Fix tool-catchable defects by adding that tool check instead of rule text.

## Result boundary

One completed result exists per canonical subject, launcher-confirmed task identity and mode. Repeating a command replays that result even if prompt, direction or model changed. A candidate-bound result replays only that candidate identity and blocks substitution. A separate launched phase has its own launcher task and result.

Failed or interrupted runs write no result. Retry once when the log shows a network or capacity failure and the process exited. Diagnose any other or second failure. Inspect uncertain process state and stop, never reinvoke while the original call may be live. Add no marker, lock, attempt ledger, fingerprint or collection phase.

Replace a result only on operator order or for a new subject or delivery, never from findings alone or to recheck a fix pass. `review replace` archives the result, counts rounds per mode and delivery (agy apart per [agy reviewer](agy.md), keeping the count on a squash merge or Git error) and refuses round 3 without `--board-answer <number>`. On refusal, mail it to your manager for one board question (or post it yourself without one) naming what still fails and what abandoning loses, with choices "One more review round" and "Abandon this attempt and restart the task" (abandon via [recovery](../plot-session/recovery.md)). No manager, bot or Hypergrowth grant may open round 3 alone. Each board answer opens one round, and the command records used numbers without checking the board.

## Procedure

1. Write a compact prompt naming the notes or diff, acceptance criteria, PR text, concerns, required read directories and `groom` document list (when required). Both plan and diff reviews check missing affected documents, actions or justified `none`, ownership and duplication. Plan review cuts any new rule, process, document, test, file kind or recurring record that does not name what it replaces or deletes, or why nothing can go. A diff prompt names the absolute notes path and asks the reviewer to check every `## Validation` proof against its `Proof route:` (rerunning PASS routes it can and verifying named files/commands exist. Copied output, skipped runs or failing PASS routes are findings, while Weak entries with recommendations are not). Keep `--mode` explicit.
2. Run the command via the native tool, logging to the worktree's Git-ignored scratch directory (adding its exact path to Git `info/exclude` if needed, and Git-free sessions use their own scratch directory, never the harness scratchpad). Wait in the foreground or a native managed background task covering the runner timeout. Never use `nohup` or shell `&` and never resubmit while live. Add `--exempt-reason` for eligible N/A exemptions.
3. Read the complete sanitized gate and preserve exact verdict, severities, Security Lens, scenario statuses and guide findings. A diff check is clean only when every scenario passed (`TEST_FAIL` = failed scenario and `TEST_INCOMPLETE` = unrun or unverified evidence).
4. Verify each finding by reproducing its failure from quoted evidence. Use `prune` to separate product bugs, broken setup/guide, reachable extra defects and unsupported probes. Prefer the smallest behavior-preserving remedy, refute unsupported claims and escalate every security must-fix class or scope/product drift.
5. Invoke `prune` over verified findings (its default is drop). At spine steps 3 and 6 and freeform delivery checks, apply surviving findings (in `## Plan` at step 3, one scoped fix pass after a diff check, adding a tool check when a tool can catch the defect). Record every finding as one short line in the worker's notes marked `open`, `fixed` or `refuted` with its reason or proving check. If an order names a check focus (e.g. secret data), only surviving findings in that focus block the push. Other survivors use the one fix pass if unused or go to the handoff as a proposed follow-up (`deliver` counts them as operator-accepted, while security must-fix findings never defer). Halt only on the working agreement's halt conditions. An ad-hoc review presents findings and stops without editing.

Security must-fix classes and scope or product drift always escalate. Review grants no ticket, remote, release, deploy, merge or replacement authority.

## Commands

Multi-repository sessions invoke one combined review from the primary workspace covering all recorded members and their shared guide layout.

Run ordinary review and replacement with the reviewed worktree as CWD and pass that same worktree to `--cwd`. Read `source_root` from the saved launcher state (`$(git rev-parse --absolute-git-dir)/slopmeister-config/state.json`, or `.slopmeister-config/state.json` in a directory session). Use that checkout's expanded absolute `bin/slopmeister` and confirm it matches the delivered ordinary-review allow in `.codex/rules/review.rules` or `.claude/access-settings.json` (stop and report any mismatch):

```bash
/absolute/path/to/slopmeister/bin/slopmeister review review --direction codex-to-claude --mode plan --cwd /absolute/path/to/reviewed-worktree --prompt "Inspect <paths> for <concerns>. Cite paths relative to the checkout root." > "$log" 2>&1
```

Run `review review` outside the tool's filesystem and process sandbox (its narrow native allow admits it). Never disable the sandbox for `review replace`.

To review a final candidate, supply `--candidate` with the frozen digest and keep that snapshot through the independent check.

Pair format: `<worker>-to-<reviewer>` (`claude`, `codex` or `agy`, where default reviewer is Codex for Claude/agy and Claude for Codex. Run same-tool pairs or [agy reviewer](agy.md) only when requested). Step 6 uses `--mode diff --guide <absolute guide>` (clones committed HEAD and refuses uncommitted changes with commit allowed, or with commit denied pass `--candidate` plus `--read-dir` for the notes directory). Add `--slot-target <plot>` when the guide needs a local service slot (`execute-plan` and `docs/slots.md`). Directory subjects replace `--cwd` with `--subject-manifest <absolute subject.json>` (never combined with `--read-dir`).

Exact replacement (archives the result, launches nothing):

```bash
<slopmeister checkout>/bin/slopmeister review replace --mode <plan|diff> --cwd <reviewed checkout> [--board-answer <number>]
```

Claude runs in auto mode with `Bash,Read,Grep,Glob` and `--add-dir`, Codex runs unsandboxed and agy reviews read-only ([agy reviewer](agy.md)). The runner validates JSON, redacts secrets, refuses worktree or tested-file mutations, owns the reviewer process group and persists the rendered gate, exit code, runtime and usage. Quotes must appear in cited files under the review root, a read dir or `evidence/` (otherwise scenarios count as `could_not_run` and non-Security-Lens findings are withheld). Exit 0 is clean, advisory or N/A. Exit 1 is MUST-FIX, non-passing scenario or BLOCKED. Keep the printed result path in task notes for replay.
