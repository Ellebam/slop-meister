# Weekly sessions

Two jobs can run every week. The recap looks at your own work, lists problems that came back and proposes one improvement. The update job prepares and tests dependency updates for one project. You decide which changes to apply. Set up a schedule with [optional weekly sessions](home-install.md#optional-weekly-sessions) or start a run by hand.

## Weekly dependency updates

Set up the target planet and repository first. Its contributing guide should describe the eligible dependency changes and their checks. From your Ikarus checkout, use an unused session name and your repository path.

```sh
ikarus launch /path/to/shop example-app example-app-updates-20261116 --weekly-update --tool claude < assets/home/launchd/update-kickoff.md
```

The worker prepares and tests one eligible batch under the planet’s normal permissions. Review its report before ordering publication or deployment.

## Weekly recap

The recap compares the last complete week with the week before. It measures your sessions and deliveries, lists each problem that two or more finished tasks named, says what became of the problems in the last report, and proposes one change for the next week with the number it should move. It writes its report into the vault and leaves your setup as it is. The report also names any source the recap left unread.

To run a recap by hand, start it from your Ikarus checkout.

```sh
ikarus launch /path/to/shop example-app example-app-recap-20261116 < assets/home/launchd/glean-kickoff.md
```

## Measure speed and cost

From a trusted Ikarus checkout, use Task and Node 22 or later. Give the UTC start and exclusive end as dates at midnight or whole seconds ending in Z. Use a peer alias from `~/.ssh/slopmeister-remote.conf`. The command runs its reader in memory on both hosts over the [existing SSH route](remote-dispatch.md). Nothing is installed.

```sh
task measure -- 2026-11-29T18:00:00Z 2026-12-06T18:00:00Z agent-host shop=example/shop personal
```

Give one argument per planet. Append `=owner/repository` for each GitHub repository that both hosts can read with `gh`. Use a bare planet for sessions only. Each host matches branches locally. The peer sends counts and times only. Keep the report private because it names the selected planets.

Read the JSON by planet under `local`, `peer` and `both`. Use sample counts ending in `_n`. Null means unknown. A missing peer, unsupported forge, failed read, search at the 1,000-result limit or inconsistent forge results prevents a combined delivery estimate. Check `unread` on each host for skipped logs, roots and review records. Missing or deleted sessions can bias all measures.

- `sessions` counts top-level Claude and Codex worktree or directory logs started in the interval with a spine or freeform kickoff within 90 seconds and an assistant action. Restarts count. Events stop at the end of the interval. Use the longest selected planet prefix.
- `first_s` is median seconds from log start to first action including tool calls. `launcher_s` starts at the saved launch command when it precedes the log by at most 90 seconds. Neither includes earlier preparation. `input` is median input tokens per session with usage, including cache reads and writes for Claude and cumulative input for Codex.
- `wait_h` sums completed gaps from turn end to the next user event, including automated replies. `stall_h` sums gaps over 30 minutes between assistant actions. These can overlap and include tests or sleep. `stalls` counts the gaps.
- `green_push_min` is median minutes from a successful local check or spine gate to a confirmed push in that session. `pushes` counts pairs with an observed command result and a delivery receipt. Wrapped commands and missing results can leave few matches.
- `pr_min` is median minutes from the first matching launch or log start to a PR opened in the interval. Match unique branch to workspace and repository to the `origin` address of the checkout. The old and the new name of a renamed GitHub repository both work. A deleted checkout gets no match. The earliest host gets the match. Ties and ambiguous matches stay unattributed. `diff_per_pr` averages observed diff rounds over matched PRs with evidence. Count the results in the [cost record](host-meter.md#cost-record), or older saved results and observed diff runs when it has none. Treat this as a lower bound.
- `merges_day` divides merged PRs by elapsed days. Host rows count attributed merges only. The combined count includes unmatched merges once, even for PRs opened before the interval. Compare like planets and intervals against about 70 minutes to PR and over 10 merges per day.

## One tested improvement a week

You get at most one tested change a week to one instruction or note. Many weeks have no repeated problem or clear gain. The [weekly report](../assets/skills/starlog/SKILL.md) reads closing comments of finished tasks. When two or more name the same problem, it writes one small test case.

In a measured example, a made-up shop's instructions pointed to an outdated note. The old text solved 0 of 8 tasks and the new text all 8. That round took about 380,000 tokens, mostly cached reading, and 72 seconds. Writing the case comes on top.

### How trials run

`ikarus improve` copies a small made-up project. The same task runs 8 times with the old text and 8 with the new, using the same model and effort. Runs read and edit files in their copy, without a shell, network tools, or your rules, notes and connected services. They use your Claude Code login and the model set for workers. Only the restricted mode of Claude Code keeps them inside the copy, no separate sandbox does.

Each case picks one number before the trial, solved tasks or new tokens without cached reading. Solved tasks count as a gain only in these results.

| Old solved (of 8) | New solved needed (of 8) |
| --- | --- |
| 0 | 4 or more |
| 1 | 6 or more |
| 2 | 7 or more |
| 3 | 8 |
| 4 | 8 |
| 5 or more | The trial stops at once, because the case does not show the problem |

New tokens must fall by 20 % or more, with under 5 % chance that luck explains it. For each change, text every agent loads at start may not grow. A note or skill page may grow up to 8 KB.

Unclear gains, more failed runs, fewer solved tasks or a limit drop the change without asking. A finished trial uses up its evidence, so the same problem returns only with a new quote. A trial stopped early, because the case did not show the problem, a limit was reached or a run gave no token numbers, leaves its evidence usable for a later week.

### How you answer

A clear gain puts one question on your decision board with the problem, quotes, file, both texts, both results, cost and task. Numbers come from made-up work, and the same session wrote the change and the task, so read both before you answer.

A yes from your confirmed phone or computer without a note replaces that exact text in that one file. If the file was changed or moved since the question, nothing is written and the round ends. A yes on a local board or with a note shows the change to put in yourself. A no or no answer leaves the file unchanged. No new trial starts while a question is open. The weekly session that finds your yes puts the change in and stops there. The weekly session after that one repeats the comparison once. It asks to take the change back if the gain is gone.

### Limits and switching off

One trial stops at about 1,500,000 tokens or 20 minutes. Each limit must be at least 1. To change limits or switch everything off, create `~/.config/ikarus/improve.json`, writable only by you. If `~/.config/ikarus` does not exist, put it in `~/.config/slop`. All fields are optional. A broken file or a link to a missing file stops everything with an error.

```json
{"enabled": false, "max_tokens": 1500000, "max_minutes": 20}
```

`ikarus improve status` shows the switch, limits, settings file in use, open question and past rounds. `ikarus improve settle` takes up your answer at once without waiting for the next weekly session. The record in `~/.local/state/slop/improve/` is readable only by you, with no transcript.

### Known limits

- The token limit is checked before each pair of runs, so the last pair can pass it. A run that ends without token numbers, such as one stopped after five minutes, stops the trial. Its unknown cost is not in the total, and the result counts it as `runs_without_numbers`.
- The program itself counts no weeks. The weekly session keeps to one trial, but a trial that you start by hand runs at once.
- If the computer stops during a trial, the trial is not recorded and can run again. If it stops right after a change went in, the report can miss it. Check the file and `ikarus improve status`.
- If you save the file in the same moment as Ikarus writes the change, your save can be lost. The changed file keeps its mode but not its access lists or extended attributes.
- The second comparison uses the worker model of that day. If you changed the model in between, a gain can look lost although the text is still good.

## Repeat real failures by hand

`ikarus improve suite` repeats failures that agents had in real sessions. Use it before and after you change a rule, a skill, a setting, an `ikarus` command or the version of the client. It asks nobody and changes nothing. Each run starts the full Claude Code client with its shell in a made-up project, and a script decides the score.

Fill a new folder with the rendered texts first. It needs `jq` and an installed or built `ikarus`.

```sh
ikarus render
task eval:setup -- ~/setup-old
```

If your sessions use your own global rules, copy your installed `~/.claude/CLAUDE.md` over the `CLAUDE.md` in the new folder. Otherwise the round tests the public rules and says little about your sessions. Then start the round.

```sh
ikarus improve suite evals/cases --setup ~/setup-old
```

The folder holds plain files. Edit one, or edit `assets/`, render again and fill a second folder. Then run the same cases with `--setup` of that folder and compare.

| File | What an agent gets from it |
| --- | --- |
| `CLAUDE.md` | The rules for all sessions |
| `system.md` | The rules of the planet, added to the system prompt with the `AGENTS.md` of the case |
| `skills/` | The skills |
| `settings.json` | The client settings, without hooks |
| `shell/.zshenv` | The profile of the shell |
| `bin/ikarus` | The program that the agent calls |

`--case <name>` runs one case and can stand several times. `--runs <number>` sets the tries for each case, 4 if you name none. `--keep <folder>` saves the record of each run, so that you can read what the agent did.

### Read the score

- `done` counts runs that finished the task.
- `failed_as_before` counts runs that showed the old failure, and `seen` shows where.
- `clean` counts runs that finished without the failure. The score is their share.
- `complete` is false when a limit stopped the round. The limits of the weekly trial count for each case.
- `models` lists what the client reported. Compare two rounds only when they show the same entry.

Few tries say little. With 8 tries, 2 more clean runs can be luck. The cases in `evals/kept` tell you if a change helps beyond the cases you worked on. Do not read them or their records while you look for a change. With 8 tries for each case, both folders take about 10 million tokens, 2 million of them new.

### Write a case

A case is a folder with `case.json`, a made-up `project/` and, if the task needs it, a made-up `home/`. A `start.sh` prepares the project before the agent starts. It runs on your computer without the fence, so read a case before you run it.

```json
{
  "problem": "What goes wrong in real sessions, in one sentence.",
  "task": "What a person would order. It never hints at the failure.",
  "expect": [{"file": "answers.txt", "has": ["slot"]}],
  "failure": {"result": "no matches found", "call": "docs/"}
}
```

`failure` needs `result`, a rule for the text of a tool result, or `result_bytes`, the largest size that is still good. `call` is optional and limits both to calls whose input matches. Keep a case only when the present texts show the failure again in several tries. Use invented names only, because the cases are public.

### What a run can reach

A run can write only to its own made-up project and a scratch folder. It cannot read your home folder, the scratch of other sessions or another disk, and it cannot reach the network, other sessions or connected services. It uses the stored login of Claude Code, which the agent cannot read. A login by an environment variable does not work here, because the shell of the agent could print it. The shell runs in the sandbox of Claude Code, and the file tools reach only the throwaway folder. The settings file cannot open this fence. Hooks are off, and a settings file that names a program, such as a hook or `apiKeyHelper`, is refused, because it would run outside of the fence. So is a case whose project brings its own `.claude/settings.json`, and a proxy address with a password. On Linux the sandbox of Claude Code needs `bubblewrap` and `socat`.
