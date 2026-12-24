---
name: rinse
description: "Check every outward draft before showing, sending or pushing and after each edit."
---

# Filter

Read only. Check every finished outward draft in every planet and each revision, including commits, titles, reviews, pages, mail and messages. Exclude operator chat. Always read `_system/guidelines/writing-style.md` and compare the draft with its examples for the same reader. Read current planet output rules, vault guidelines for this text, field context, conventions and approved examples.

Read exact final text including embedded links, images, attachments and macros before publication or notification. For pushes inspect all added lines, names, untracked files and messages including pending commit. Read `git log -p --cc <base>..HEAD` from target remote branch (remote default for new branch), `git diff --cached` and `git diff`.

In projects not fully ours remove workflow, agent, model, attribution, reviewer, notes, scratch, machine and other customer traces including review lines. Product terminology is fine. Everywhere remove private repo addresses including raw, API and assets unless every reader is known to have access. Always remove token URLs. Doubt counts as a trace.

Check plain active language, voice, format, length and reader conventions. Explain terms and tickets even if linked. Give results, omit session details.

Report what you read and each finding's location and kind without its value. Claim clean only after all checks. Block until fixed or operator-accepted. Private repository findings always require repair. Fix only own drafts outside this check, ask before other edits and recheck.
