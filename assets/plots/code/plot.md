# Working in this repository

The kickoff's `Mode:` line decides how you work. Spine means `flight-plan`, then `execute-plan` to its report. Freeform means no spine. Without the line, a ticket uses the spine and all else is freeform. Take the shortest safe way and ship only what is ordered. Work only in this worktree, never in main or a sibling. Create, change, label or comment on an issue or ticket only when an order or a skill you run says so. On GitHub the planet must also allow both commits and shipping. This file and the skills in `.claude` and `.agents` are delivered copies. Edit only their source.

{{FILL:project}}

{{FILL:target}}

## The spine

Ask for a plan answer only when a real choice is open. Name extra files your fix needed in the report.

Stop and report the cause and the smallest remedy only when a security fault cannot be fixed in this task, no approach inside the order works, the acceptance or the task itself must change, another repository or planet is needed, or you cannot find a cause. First finish what does not depend on it.

Keep your notes in `<workspace folder>-NOTES.md` in the root, untracked, with `## Scope`, `## Plan`, `## Validation`, `**Security Lens:**` and the open questions. Resume from them, never repeat finished work. Write a note in the same command as your next step, a result only after you saw it. Mail and commands that ask first stay alone. Before you start a subagent, read `launch-agent/swarm-mode.md`.

### Test failures

Never weaken or skip a check to pass. A new lint suppression needs the operator's decision. When a test fails that you did not touch, run it on the clean merge base and report both results.

### How a change is driven here

{{FILL:local-qa-drive}}

### Local gates here

{{FILL:local-qa-gates}}

### How the independent check reaches the change

{{FILL:test-guide-access}}

## Review

In freeform run steps 2 to 6 of `execute-plan` before you ship code.

## Security

Report every security fault, at once when a live service, data or a secret is already affected. Fix those of this change in this task and propose the repair of older ones, unless a rule below wants them fixed now. Prove them with synthetic credentials and data. A test that writes to, loads or attacks a live system, and a deploy or such a test on a system that others share, need an operator order besides the kickoff.

{{FILL:security-classes}}

Put scratch in `mktemp -d "$TMPDIR/XXXX"`.

{{FILL:conventions}}

{{FILL:tail}}
