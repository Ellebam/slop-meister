# agy reviewer

An agy reviewer runs only when the caller asks for it, such as the Neon review in [Review a done result](../plot-session/manage.md#review-a-done-result). Everything else in the [review procedure](SKILL.md) applies.

agy runs in plan mode inside its sandbox on plan quota, so it reads and runs no changing command. The runner refuses to start it when agy's user settings enable paid credits. agy runs no guide, so the runner refuses `--guide` and `--slot-target` for it, and the step 6 diff check stays with Claude or Codex. In diff mode agy reviews the committed head of `--cwd`, a copy of the frozen candidate with `--candidate`, or a copy of a directory subject with `--subject-manifest`.

An agy result is saved apart as `<task>-<mode>-agy.json`. In diff mode its `candidate` field binds it to the reviewed head, frozen candidate or directory subject. It never replays a Claude or Codex result, and a new head, candidate or subject refuses it. It counts apart from the Claude or Codex result of the same mode for the replacement limit. After its findings, replace it once for the fix head, so a task gets at most two agy rounds per mode. Replacement takes `--direction <pair>` to remove the agy result:

```bash
<slopmeister checkout>/bin/slopmeister review replace --mode diff --direction <worker>-to-agy --cwd <reviewed checkout>
```
