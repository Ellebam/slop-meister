# Session measurements

Run the census once per host, from the Slopmeister checkout, with `--since` on the start of the week before and `--until` on the end of the measured week. The end is exclusive. W1 is the week before and W2 the measured week.

```bash
bin/slopmeister context-census --since <W1 start Sunday>T18:00:00Z --until <W2 end Sunday>T18:00:00Z --host <host label>
```

Request the same command on the paired host by peer mail, as [Read both machines](../workstation/SKILL.md#read-both-machines) describes, and ask for the `messages`, `cells`, `tasks`, `vault` and `coverage` fields only, and for the lint line of [Vault](#vault). A missing or failed reply makes that host's figures `not read`.

From each output take:

- `messages`, the prompts per kind and the requests each kind triggered. The kinds are `operator` (the operator's own messages), `relay` (a manager or dispatcher relay), `notice` (an inbox notice), `kickoff` (the first prompt of a session) and `autoreview` (automatic approval reviewer prompts). `none` counts requests before any prompt. Only `operator` is operator load.
- `cells`, the requests, input and output tokens per plot, role and `tier`.
- `coverage`. Name any unreadable files or roots.
- `vault`, the four vault counts of [Vault](#vault).

## Tiers

Each cell names the `tier` of its model, `default`, `advanced`, `light`, `cheapest` or `other`, as [Swarm mode](../plot-session/swarm-mode.md) defines them. Sum input and output tokens per tier and week over both hosts, and report each tier's input share.

A delivery is light when a launch record with the light tier names its head branch. Records written before the rename name that tier `cheap`. Run the first command from the main checkout on this host. Request the second in the census peer mail to the paired host. The second prints only branches of the slopmeister plot whose names start with that plot, because a branch of another plot can be a field fact. The split of other plots' deliveries on the paired host is `not read`.

```bash
find tmp/plot-session -name '*.tier' -exec jq -r 'select(.tier == "light" or .tier == "cheap") | .branches[]' {} +
find tmp/plot-session -name 'slopmeister-*.tier' -exec jq -r 'select(.tier == "light" or .tier == "cheap") | .branches[] | select(startswith("slopmeister-"))' {} +
```

Every other delivery counts as default. A host that did not answer makes the split `not read`.

## Routes

A route says how a delivery of the slopmeister plot was worked. The census `tasks` field has one row per task workspace of that plot only, with its `start`, its `input` and `output` tokens over every request read, and its `route`. `goal` means the kickoff carried a valid Goal block, as `docs/contracts.md` describes it. `helpers` means a subagent on the light model made an edit with its file edit tool, as [Swarm mode](../plot-session/swarm-mode.md#subagents-inside-a-session) defines it. `goal+helpers` means both and `plain` means neither. Code mode has no signal yet and is `not recorded`.

The baseline is the fixed week from 2026-11-15T18:00:00Z to 2026-11-22T18:00:00Z, the last full week before the first route launch. Run the census a second time on each host with `--since 2026-11-15T18:00:00Z` and the same `--until`, and keep only `tasks`. Ask the paired host for that `tasks` field in the same census peer mail.

Take the merged deliveries of the two plots from step 2 whose merge falls in W1 or W2. Read the merged deliveries of the baseline week the same way, with its start and end as the merge dates. Join each delivery to the row whose `name` is its head branch, or else to the row named after a `.tier` record in `tmp/plot-session` whose `branches` holds that head branch. List each delivery with its route, input plus output tokens, hours from `start` to merge, and whether a fix followed it under the [follow-up fix rule](SKILL.md#follow-up-fixes-the-main-figure). A delivery without a row has the route and figures `unknown`. Then give per route and week the deliveries, median tokens, median hours and fix rate, next to the baseline week.

## Acceptance wait

On each host, run the timing command below. Replace the date in both places with the start of W1. Keep the rows on that host and send only the grouped counts and seconds in the census reply.

```bash
set -o pipefail
bin/slopmeister spine-timing --since '<W1 start Sunday>T18:00:00Z' |
  jq -s --arg start '<W1 start Sunday>T18:00:00Z' '
    ($start | fromdateiso8601) as $w1
    | map(select(.start >= $w1 and .start < $w1 + 1209600 and .entered.accept != null)
          | {week: (if .start < $w1 + 604800 then "W1" else "W2" end),
             plot, seconds: (.stages.accept.wait_operator // 0),
             complete: (.entered.finalize != null or .accept_open == true)})
    | group_by(.week, .plot)
    | map({week: .[0].week, plot: .[0].plot, sessions: length,
           seconds: (map(.seconds) | add), incomplete: (map(select(.complete == false)) | length)})'
```

Group spine tasks by the week they started. A redispatch joins its task, so each task is one session here. Include a session once it reaches acceptance, even if its wait continues into the next week. A wait still open when the command runs counts up to that time and counts as complete. For each plot and week, sum both hosts' seconds and divide by their combined session count and by 3600. Show hours per session, the count, and how many sessions lack a recorded end to acceptance. A completed session with zero wait counts. An incomplete cohort gives an observed average so far. Compare the two weeks only when both have sessions and complete coverage. Show N/A for a plot with spine sessions if none reached acceptance. Report a null plot as unknown and a missing host as not read. Either gap prevents an all-plots claim. Use the exposure dates to say which cohorts used the change.

## Vault

The census `vault` field counts vault calls per week, tool and plot. Keep each host apart and never pool them. A vault call is a Read, Grep, Glob or Bash call in Claude, or an `exec` or function call in Codex, whose input names `.slopmeister/vault` or `SLOPMEISTER_VAULT` or whose working directory is in the vault. Edits and patches are not vault calls. A call is a search when its tool is Grep or Glob, or when every command in it starts with `rg`, `grep`, `find`, `ls`, `fd` or `tree`. Commands split at `&&`, `||`, `;`, `|` and line ends outside quotes, so the global vault search with its quoted `'<one>|<two>'` pattern stays a search, and `cd`, `echo`, `export`, `printf`, `head`, `tail`, `sort`, `uniq`, `wc`, `cut` and `true` do not count. Every other call is a read. One call is one result, also a command or a Codex batch that prints several notes. Its bytes are the UTF-8 length of the result. The cohort is the main sessions with a vault call in the week. A Claude helper counts under its parent session for exposure only, and a Codex helper is a session of its own. A call without a result counts under `no_result`, and its session counts under `incomplete` and stays out of the byte figures.

- Exposure, the safety count. `exposure.plots.<plot>` gives the client plot sessions that received another client's field, and the session and field pairs. A call without an error receives a field when its target names `fields/<id>/` or `_archived/<id>/`, also as a path that ends at the field folder such as a `cd` target, or when its result has a line that starts with such a path, also inside a Codex result that packs its output into escaped JSON. A path or link inside note text is a pointer and does not count. A compound read can carry a listing, so a note line that starts with such a path counts too, and the count leans high. Codex logs mark no error in one fixed shape, so a Codex call counts as without an error. The client fields are the IDs of the Engagements, Paperwork only and Archived tables of `fields/_INDEX.md`. `null` means that the census could not read that index. Target 0.
- Large reads. `reads.all.share` is the share of reads with a result above `large_read_bytes`, 8,000 bytes. `reads.plots` gives it per plot. Target under 10%.
- Bytes. `bytes.<plot>` gives the complete sessions and their median, p90 and total vault bytes. Target, client plots 30% below the first report with this section.
- Lint. Run `~/.vault-git/bin/slopmeister-vault lint` and `~/.vault-git/bin/vaultgit rev-parse --short HEAD` on each host. Report the `unresolved links` count with the host and the revision. Unknown property values and oversized entry notes are `not checked`. Target 0.

Report counts and plot names only, never a note path or note text of a client field.
