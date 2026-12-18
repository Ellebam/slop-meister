# agy reviewer

An agy reviewer runs only when the caller asks for it, such as the Neon review in [Review a done result](../plot-session/manage.md#review-a-done-result). Everything else in the [review procedure](SKILL.md) applies.

Use the pinned agy route only in plan mode with its sandbox and paid credits off. Stop on paid credits or missing evidence. Never treat a read-only review as proof of guide execution. Keep the independent guide check when required.

Check the reviewed subject against the frozen candidate. With CI, start the end review on the pushed head when CI starts per [Review a done result](../plot-session/manage.md#review-a-done-result), and if CI requires a new commit, discard the old head's result and replace it for the new head. Use `slop review replace` only under the replacement rule in the review procedure. Keep the round cap and require the matching board receipt for any exception.

```
slop review replace --mode diff --direction <worker>-to-agy --cwd <reviewed checkout> [--board-answer <number>]
```
