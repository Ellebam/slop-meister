# Weekly sessions

Two jobs can run every week. The recap looks at your own work, lists problems that came back and proposes one improvement. The update job prepares and tests dependency updates for one project. You decide which changes to apply. Set up a schedule with [optional weekly sessions](home-install.md#optional-weekly-sessions) or start a run by hand.

## Weekly dependency updates

Set up the target planet and repository first. Its contributing guide should describe the eligible dependency changes and their checks. From your Ikarus checkout, use an unused session name and your repository path.

```sh
ikarus launch /path/to/shop example-app example-app-updates-20261116 --weekly-update --tool claude < assets/home/launchd/update-kickoff.md
```

The worker prepares and tests one eligible batch under the planet’s normal permissions. Review its report before ordering publication or deployment.

## Weekly recap

The recap compares the last complete week with the week before. It measures your sessions and deliveries, lists each problem that two or more finished tasks named, and proposes one change for the next week with the number it should move. It writes its report into the vault and leaves your setup as it is. The report also names any source the recap left unread.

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
- `pr_min` is median minutes from the first matching launch or log start to a PR opened in the interval. Match unique branch to workspace and repository to checkout name. The earliest host gets the match. Ties and ambiguous matches stay unattributed. `diff_per_pr` averages observed diff rounds over matched PRs with evidence. Count saved active and archived results or observed diff runs when results are gone. Treat this as a lower bound.
- `merges_day` divides merged PRs by elapsed days. Host rows count attributed merges only. The combined count includes unmatched merges once, even for PRs opened before the interval. Compare like planets and intervals against about 70 minutes to PR and over 10 merges per day.
