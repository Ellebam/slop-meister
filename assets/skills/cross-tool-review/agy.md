# agy reviewer

An agy reviewer runs only when the caller asks for it, such as the Neon review in [Review a done result](../plot-session/manage.md#review-a-done-result). Everything else in the [review procedure](SKILL.md) applies.

Keep agy in its sandboxed plan mode with paid credits off. Stop on paid credits or missing evidence. Read-only review cannot prove guide execution. Keep the guided support check before push.

For Neon use `slop review run --mode end --direction <worker>-to-agy --candidate <digest> --prompt-file <prompt>` on the pushed head alongside CI. Verify the frozen digest and head. For a CI fix or extra round follow [Result boundary](SKILL.md#result-boundary).

```
slop review replace --mode end --direction <worker>-to-agy --cwd <reviewed checkout> [--board-answer <number> | --manager-answer <chat-id>]
```
