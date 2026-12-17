# Weekly sessions

## Weekly dependency updates

Set up the target plot and repository first. Its contributing guide should describe the eligible dependency changes and their checks. From your Slopmeister checkout, use an unused session name and your repository path.

```sh
bin/slopmeister plot-session /path/to/shop example-app shop-updates-20261116 --weekly-update --tool claude < plots/home/launchd/update-kickoff.md
```

The worker prepares and tests one eligible batch under the plot’s normal permissions. Review its report before ordering publication or deployment. To run a recap manually, omit the update flag and supply the recap kickoff.

```sh
bin/slopmeister plot-session /path/to/shop example-app shop-recap-20261116 < plots/home/launchd/glean-kickoff.md
```

The recap compares the last complete week with its predecessor. Unread sources are labeled in the report. Set up a recurring run with the [optional weekly sessions](home-install.md#optional-weekly-sessions).

## Rust plan for weekly improvements

The Rust `slop-session` crate will look for repeated problems each time [Glean](../assets/skills/glean/SKILL.md) runs, on request or on the weekly schedule. The existing recap will do this work without a new service.

Suppose agents keep asking how to run a project's checks. Glean could try linking the project index to the existing instructions. If ten verified runs need six questions now and ten matched trials need one, the expected saving is five questions per ten completions. You would see the link change and the results on the Board and could accept or reject it.

### What counts as a gain

For each user and project, the loop will combine three kinds of evidence.

- Session usage, the census and stage timings show tokens and elapsed time per verified completion. Count all participants and attempts, including retries and failures.
- Board questions and manual interventions show how often you had to help. Count required approvals and account steps separately.
- Review results and test records show whether the work passed. Check for later fixes or reverts using Glean's 72-hour window.

Replay one change in an isolated copy with synthetic inputs and no live writes. Stay within the time and token limits you authorize. Use the [same workload](../fixtures/baseline/workloads.toml), input, machine image, resources, client, model, effort, policy and cache state for both runs. Missing data stays unknown. Skip the suggestion if the evidence is incomplete, the gain is unclear, safeguards weaken, data changes unexpectedly or error, timeout or follow-up fix rates rise.

Keep a rolling window of weekly totals, proposal hashes, decisions and outcomes in owner-only meter state under `~/.local/state/slop/`, separate for each user and project. Exclude prompts and transcripts. Only approved lessons belong in your configuration or cellar. Suppress repeat proposals until the evidence changes.

### Who reviews the change

The Board will show the target, exact diff, sample sizes, baseline and trial results, expected saving per completion and safety checks. Rejection or silence leaves your setup intact. The loop will verify your answer against the exact action and use it only once. If the base or target changed, stop for fresh review.

- **Your configuration repository or fork.** Open a change for normal review. Render it, run `slop check` and preview the installation with `slop install --diff`. Commit only the reviewed change and apply only the installation you authorize.
- **Your cellar.** Put project knowledge in the one note that owns it. Check its Git status first and stop if it has other edits. Check links and cited headings, run `slop cellar lint` and commit only the reviewed note with `slop cellar commit`.
- **Product code or shared defaults.** Prepare a minimal example with synthetic data, the proposed fix and measured gain. Scan it for secrets and private identifiers. Keep it local unless the scan passes and you separately approve the exact report and destination on the Board. Send only that report to the developer for review.

### How the setup stays small

Prefer an existing runtime flag or setting that needs no rebuild. Replace duplicate guidance with a link and verify that agents still find the answer. Reject changes that exceed byte or token budgets or add to the text loaded on every turn. Keep details in notes under 8 KB, read on demand. Never create a skill per lesson or automatically rewrite personas or rules.

On the next matched sample, compare the actual gain with the estimate. If the gain disappears or quality falls, propose removing the override or reverting the commit through the same review. Never roll back silently.
