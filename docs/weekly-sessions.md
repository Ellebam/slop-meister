# Weekly sessions

## Weekly dependency updates

Set up the target plot and repository first. Its contributing guide should describe the eligible dependency changes and their checks. From your Slopmeister checkout, use an unused session name and your repository path.

```sh
ikarus launch /path/to/shop example-app example-app-updates-20261116 --weekly-update --tool claude < assets/home/launchd/update-kickoff.md
```

The worker prepares and tests one eligible batch under the plot’s normal permissions. Review its report before ordering publication or deployment. To run a recap manually, omit the update flag and supply the recap kickoff.

```sh
ikarus launch /path/to/shop example-app example-app-recap-20261116 < assets/home/launchd/glean-kickoff.md
```

The recap compares the last complete week with its predecessor. Unread sources are labeled in the report. Set up a recurring run with the [optional weekly sessions](home-install.md#optional-weekly-sessions).

## Measure speed and cost

From a trusted Slopmeister checkout, use Task and Node 22 or later. Give the UTC start and exclusive end as dates at midnight or whole seconds ending in Z. Use a peer alias from `~/.ssh/slopmeister-remote.conf`. The command runs its reader in memory on both hosts over the [existing SSH route](remote-dispatch.md). Nothing is installed.

```sh
task measure -- 2026-11-29T18:00:00Z 2026-12-06T18:00:00Z agent-host shop=example/shop personal
```

Give one argument per plot. Append `=owner/repository` for each GitHub repository that both hosts can read with `gh`. Use a bare plot for sessions only. Each host matches branches locally. The peer sends counts and times only. Keep the report private because it names the selected plots.

Read the JSON by plot under `local`, `peer` and `both`. Use sample counts ending in `_n`. Null means unknown. A missing peer, unsupported forge, failed read, search at the 1,000-result limit or inconsistent forge results prevents a combined delivery estimate. Check `unread` on each host for skipped logs, roots and review records. Missing or deleted sessions can bias all measures.

- `sessions` counts top-level Claude and Codex worktree or directory logs started in the interval with a spine or freeform kickoff within 90 seconds and an assistant action. Restarts count. Events stop at the end of the interval. Use the longest selected plot prefix.
- `first_s` is median seconds from log start to first action including tool calls. `launcher_s` starts at the saved launch command when it precedes the log by at most 90 seconds. Neither includes earlier preparation. `input` is median input tokens per session with usage, including cache reads and writes for Claude and cumulative input for Codex.
- `wait_h` sums completed gaps from turn end to the next user event, including automated replies. `stall_h` sums gaps over 30 minutes between assistant actions. These can overlap and include tests or sleep. `stalls` counts the gaps.
- `green_push_min` is median minutes from a successful local check or spine gate to a confirmed push in that session. `pushes` counts pairs with an observed command result and a delivery receipt. Wrapped commands and missing results can leave few matches.
- `pr_min` is median minutes from the first matching launch or log start to a PR opened in the interval. Match unique branch to workspace and repository to checkout name. The earliest host gets the match. Ties and ambiguous matches stay unattributed. `diff_per_pr` averages observed diff rounds over matched PRs with evidence. Count saved active and archived results or observed diff runs when results are gone. Treat this as a lower bound.
- `merges_day` divides merged PRs by elapsed days. Host rows count attributed merges only. The combined count includes unmatched merges once, even for PRs opened before the interval. Compare like plots and intervals against about 70 minutes to PR and over 10 merges per day.

## Rust plan for weekly improvements

The Rust `slop-session` crate will look for repeated problems each time [Glean](../assets/skills/glean/SKILL.md) runs, on request or on the weekly schedule. The existing recap will do this work without a new service.

Suppose agents keep asking how to run a project's checks. Glean could try linking the project index to the existing instructions. If ten verified runs need six questions now and ten matched trials need one, the expected saving is five questions per ten completions. You would see the link change and the results on the Board and could accept or reject it.

### What counts as a gain

For each user and project, the loop will combine three kinds of evidence.

- Session usage, the census and stage timings show tokens and elapsed time per verified completion. Count all participants and attempts, including retries and failures.
- Board questions and manual interventions show how often you had to help. Count required approvals and account steps separately.
- Use test records for pass or failure. Record review advice separately. Check for later fixes or reverts within three days.

Replay one change in an isolated copy with synthetic inputs and no live writes. Stay within the time and token limits you authorize. Use the [same workload](../fixtures/baseline/workloads.toml), input, machine image, resources, client, model, effort, policy and cache state for both runs. Missing data stays unknown. Skip the suggestion if the evidence is incomplete, the gain is unclear, safeguards weaken, data changes unexpectedly or error, timeout or follow-up fix rates rise.

Keep a rolling window of weekly totals, proposal hashes, decisions and outcomes in owner-only meter state under `~/.local/state/slop/`, separate for each user and project. Exclude prompts and transcripts. Only approved lessons belong in your configuration or cellar. Suppress repeat proposals until the evidence changes.

### Who reviews the change

The Board will show the target, exact diff, sample sizes, baseline and trial results, expected saving per completion and safety checks. Rejection or silence leaves your setup intact. The loop will verify your answer against the exact action and use it only once. If the base or target changed, stop for fresh review.

- **Your configuration repository or fork.** Open a change for normal review. Render it, run `ikarus check` and preview the installation with `ikarus install --diff`. Commit only the reviewed change and apply only the installation you authorize.
- **Your cellar.** Put project knowledge in the one note that owns it. Check its Git status first and stop if it has other edits. Check links and cited headings, run `ikarus cellar lint` and commit only the reviewed note with `ikarus cellar commit`.
- **Product code or shared defaults.** Prepare a minimal example with synthetic data, the proposed fix and measured gain. Scan it for secrets and private identifiers. Keep it local unless the scan passes and you separately approve the exact report and destination on the Board. Send only that report to the developer for review.

### How the setup stays small

Prefer an existing runtime flag or setting that needs no rebuild. Replace duplicate guidance with a link and verify that agents still find the answer. Reject changes that exceed byte or token budgets or add to the text loaded on every turn. Keep details in notes under 8 KB, read on demand. Never create a skill per lesson or automatically rewrite personas or rules.

On the next matched sample, compare the actual gain with the estimate. If the gain disappears or quality falls, propose removing the override or reverting the commit through the same review. Never roll back silently.
