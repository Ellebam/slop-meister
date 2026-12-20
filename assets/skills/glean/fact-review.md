# Fact review

Step 5 of [glean](SKILL.md). The other tool traces every claim of the recap to a saved source before the note is written.

## The review

Save the output of every source read in glean's steps 1, 2 and 4 to a file in the Git-ignored scratch directory. Write the page data of glean's step 6 as JSON next to them. Before writing the note, run [cross-tool-review](../cross-tool-review/SKILL.md) once as an ad-hoc plan-mode review, with `--read-dir` for the scratch directory, the minimum set of approved source directories. The prompt names the JSON, the source files, the week bounds and each plot's read route, never your judgement. It asks the reviewer to trace every opening sentence, headline, Done and Next line, `waiting_on`, figure, number and link to a quoted source, and to report each claim it cannot trace.

Verify and prune the findings as that skill says, then apply them. Correct each claim from its source, remove it or mark its source `not read`. Never publish a claim the review could not trace. A failed review is no review, so publish nothing and name that blocker. End the Summary with `Fact review: <tool>, <claims> claims checked, <changed> fixed or removed.`
