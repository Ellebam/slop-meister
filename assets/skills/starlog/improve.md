# Try one change

Part of step 4 of [starlog](SKILL.md), after [Repeated problems](retros.md). Only the weekly run does this, with at most one trial a week. `ikarus improve` compares, asks the operator, applies the change after a yes and checks it again in the round after that. Never edit the target or post the question yourself. Put every result into the section Repeated problems of the report.

## 1. Take up last week's answer

Run `ikarus improve settle`. When it says that improvements are switched off, note that and stop. Otherwise report the `outcome`, if there is one, and act on `next`.

| `next` | What you do |
|---|---|
| `wait` | The question is still open. Report its number and link, and stop. |
| `later` | The yes is taken up. The second comparison belongs to next week. Report the outcome and stop. |
| `check` | Run `ikarus improve run --run <own Orca Run>` without a folder. It repeats the comparison of the change agreed last week. Report its result and stop. |
| `case` | Go on with step 2. |

After the outcome `applied`, commit a vault note with `ikarus cellar commit`. Leave a file of a repository uncommitted and name it in the report. When the result holds `put_in`, the yes came with a note or from an unconfirmed device. Report the file, both texts and the note, and write nothing.

## 2. Choose one problem

Take a repeated problem without an owner that a better instruction or note can solve. Its comments must come from the operator's own planets, never from a client planet. An agent must be able to run into it with file tools alone, because a trial has no shell and no network. When no problem fits, say so in the report and stop.

The target is the one `.md` file that owns the text. Take the source, never a delivered copy below `.claude`, `.agents` or `dist`.

## 3. Write the case

Make a new folder in scratch.

- `sources/<issue number>.md` holds one closing comment word for word. You need at least two.
- `project/` is a small made-up project. It contains no real name, host, client or text of a real project except the instruction itself.
- `case.json` has exactly these fields.

```json
{
  "problem": "Agents write a change note in the old form, and the release stops.",
  "quotes": [
    {"source": "38.md", "text": "a part of this comment, word for word, 20 characters or more"},
    {"source": "40.md", "text": "a part of another comment about the same problem"}
  ],
  "target": "/full/path/to/the/real/file.md",
  "file": "AGENTS.md",
  "old": "The text that stands once in the target and once in the made-up file.",
  "new": "The text that replaces it.",
  "task": "What a person would ask the agent to do.",
  "expect": [{"file": "changes/42.txt", "has": ["kind: fix"], "lacks": ["type:"]}],
  "number": "solved"
}
```

- `file` plays the target. The agent gets `AGENTS.md` of the made-up project at its start and finds every other file only by reading.
- `new` may not be longer than `old` in a text that every agent loads at its start. A note or a skill page may grow up to 8 KB.
- `task` describes everyday work. It never hints at the problem or the change.
- `expect` names what the finished files contain. The agent never sees it.
- `number` is `solved` when the problem spoils results and `tokens` when it only wastes work. Choose it before the trial.

Build the project so that the old text leads into the problem the way the comments tell it. An agent looks around before it writes, so keep the misleading examples and put the right answer where the real project has it. Never make it easier for the new text than real work is.

## 4. Run it once

Run `ikarus improve run <folder> --run <own Orca Run>` and give it up to 25 minutes. It runs the task 8 times with each text. When the message names a mistake in the case, nothing was spent, so repair it and run again. An error that says `after the runs:`, or any other error, can come after the paid runs. Report it and stop, because `ikarus improve settle` posts a saved question next week.

- `clear gain` means that one question is on the board. Report both sides, the cost, the number and the link. Do not wait for the answer.
- `dropped` means that nobody was asked. Report the `reason` and both sides. Never change the case to try again in the same week.

When the old text solves the task too often, your project did not show the problem and the change was not tested. The evidence stays usable. Report also what may have led the agents to the right way, such as a document that explains it, so that a later week can build a harder project.
