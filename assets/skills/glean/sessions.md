# Session measurements

Run the census once per host, from the Slopmeister checkout, with `--since` on the start of the week before and `--until` on the end of the measured week. The end is exclusive. W1 is the week before and W2 the measured week.

```
slop meter census --since <W1 start Sunday>T18:00:00Z --until <W2 end Sunday>T18:00:00Z --host <host label>
```

Request the same command on the paired host by peer mail, as [Read both machines](../workstation/SKILL.md#read-both-machines) describes, and ask for the `messages`, `cells`, `vault` and `coverage` fields only, and for the lint line of [Vault](#vault). A missing or failed reply makes that host's figures `not read`.

From each output take:

- `messages`, the prompts per kind and the requests each kind triggered. The kinds are `operator` (the operator's own messages), `relay` (a manager or dispatcher relay), `notice` (an inbox notice), `kickoff` (the first prompt of a session) and `autoreview` (automatic approval reviewer prompts). `none` counts requests before any prompt. Only `operator` is operator load.
- `cells`, the requests, input and output tokens per plot, role and `model`. Sum the tokens per model and week over both hosts, and report each model's input share.
- `coverage`. Name any unreadable files or roots, and the number of `left_out_files`. The census reads at most 5,000 logs per source that changed since `--since`.
- `vault`, the four vault counts of [Vault](#vault).

## Session speed and cost

For each week on paired hosts run `task measure -- START END PEER PLOT=OWNER/REPO` from the trusted Slopmeister checkout. Use those UTC bounds, the pinned alias and one argument per selected plot. Append `=OWNER/REPO` per additional GitHub repository. Omit repositories for other forges. Report counts and timings only, by host and combined. Mark null or unread sources as unknown. Compare with about 70 minutes to PR and over 10 merges per day.

## Acceptance wait

On each host run `slop spine timing --since '<W1 start Sunday>T18:00:00Z' --live` in each recorded workspace. This reports local stage durations. Use only explicit operator wait records for the acceptance measure. Report missing start, plot or wait data as unknown. Do not count the entire stage as a wait. Keep rows on their host and send only grouped counts and seconds.

Group spine tasks by the week they started. A redispatch joins its task, so each task is one session here. Include a session once it reaches acceptance, even if its wait continues into the next week. A wait still open when the command runs counts up to that time and counts as complete. For each plot and week, sum both hosts' seconds and divide by their combined session count and by 3600. Show hours per session, the count, and how many sessions lack a recorded end to acceptance. A completed session with zero wait counts. An incomplete cohort gives an observed average so far. Compare the two weeks only when both have sessions and complete coverage. Show N/A for a plot with spine sessions if none reached acceptance. Report a null plot as unknown and a missing host as not read. Either gap prevents an all-plots claim. Use the exposure dates to say which cohorts used the change.

## Vault

The census `vault` field counts vault calls per week, tool and plot. Keep each host apart and never pool them. A vault call is a file, search or command tool call in Claude, or an `exec` or function call in Codex, whose input names `.slopmeister/vault` or `SLOPMEISTER_VAULT` or whose working directory is in the vault. Edits and patches are not vault calls. A call is a search when its tool is Grep or Glob, or when every command in it starts with `rg`, `grep`, `find`, `ls`, `fd` or `tree`. Commands split at `&&`, `||`, `;`, `|` and line ends outside quotes, so the global vault search with its quoted `'<one>|<two>'` pattern stays a search, and `cd`, `echo`, `export`, `printf`, `head`, `tail`, `sort`, `uniq`, `wc`, `cut` and `true` do not count. Every other call is a read. One call is one result, also a command or a Codex batch that prints several notes. Its bytes are the UTF-8 length of the result. The cohort is the main sessions with a vault call in the week. A Claude helper counts under its parent session for exposure only, and a Codex helper is a session of its own. A call without a result counts under `no_result`, and its session counts under `incomplete` and stays out of the byte figures.

- Exposure, the safety count. `exposure.plots.<plot>` covers the client plot sessions and other clients' fields and has two numbers, each with its `sessions` and its session and field `pairs`. `named` is a call whose target names `fields/<id>/` or `_archived/<id>/`, also as a path that ends at the field folder such as a `cd` target. This is a wrong read, target 0. `listed` is a field path that only stands at the start of a result line, as search and list output print it, also inside a Codex result that packs its output into escaped JSON. This is mostly a harmless search result, so report it beside `named` and never add the two. A pair that a call named is not counted as `listed`. A path or link inside note text is a pointer and does not count. A compound read can carry a listing, so `listed` leans high. A call with an error or without a result does not count. Codex logs mark no error in one fixed shape, so a Codex call counts as without an error. The client fields are the IDs of the Engagements, Paperwork only and Archived tables of `fields/_INDEX.md`. `null` means that the census could not read that index.
- Large reads. `reads.all.share` is the share of reads with a result above `large_read_bytes`, 8,000 bytes. `reads.plots` gives it per plot. Target under 10%.
- Bytes. `bytes.<plot>` gives the complete sessions and their median, p90 and total vault bytes. Target, client plots 30% below the first report with this section.
- Lint. Run `slop cellar lint` and `slop cellar log | head -1` on each host. Report the `unresolved links` count with the host and the revision. Unknown property values and oversized entry notes are `not checked`. Target 0.

Report counts and plot names only, never a note path or note text of a client field.
