# Session measurements

Run the census once per host from the Ikarus checkout. The end is exclusive. W1 is the week before and W2 the measured week.

```
ikarus meter census --since <W1 start Sunday>T18:00:00Z --until <W2 end Sunday>T18:00:00Z --host <host label>
```

Request the same command on the paired host by peer mail, as [Read both machines](../workstation/SKILL.md#read-both-machines) describes, and ask for the `messages`, `cells`, `stops`, `failures`, `limit_only_runs`, `vault` and `coverage` fields only, and for the lint line of [Vault](#vault). A missing or failed reply makes that host's figures `not read`. Counts with status 1 stay valid.

From each output take:

- `messages`, the prompts per kind and the requests they triggered. `operator` is an own message and the only operator load, `relay` from a manager or dispatcher, `notice` an inbox notice, `kickoff` the first prompt and `autoreview` an automatic approval review. `none` counts requests before any prompt or of Claude helpers. Compare only weeks counted by one version.
- `cells`, requests, input and output tokens per planet, role and `model`. Sum tokens per model and week over both hosts and report each model's input share.
- `coverage`. Name unreadable files or roots and `left_out_files`, changed logs over 5,000 per source, helpers first. Helper figures are then too low.
- `stops`, refused Claude actions per week, planet and cause.
- `failures`, known failures of agents per week, tool, planet and kind, counted once per call by the exact error line. `file-pattern` is a file pattern without a match and `shell-alias` a function with the name of an alias, both only in the standard shell of macOS. `ikarus-command` is a command, option or argument that Ikarus does not know or misses, and `mail-address` a refused receiver. A missing kind is zero. An error that the agent cut or filtered out of the output is not counted. Codex and Claude count, `agy` and OpenCode do not.
- `limit_only_runs`, per week the runs whose only answer in both weeks was a usage limit. Add `unnamed`, the runs without a name.

## Session speed and cost

For each week on paired hosts run `task measure -- START END PEER PLOT=OWNER/REPO` from the trusted Ikarus checkout. Use those UTC bounds, the pinned alias and one argument per selected planet. Append `=OWNER/REPO` per additional GitHub repository. Omit repositories for other forges. Report counts and timings only, by host and combined. Mark null or unread sources as unknown. Compare with about 70 minutes to PR and over 10 merges per day.

## Acceptance wait

On each host run `ikarus spine timing --since '<W1 start Sunday>T18:00:00Z' --live` in each recorded workspace. Use only explicit operator wait records for the acceptance measure. Report missing start, planet or wait data as unknown. Do not count the entire stage as a wait. Keep rows on their host and send only grouped counts and seconds.

Group spine tasks by the week they started. A redispatch joins its task, so each task is one session here. Include a session once it reaches acceptance, even if its wait continues into the next week. A wait still open when the command runs counts as complete up to that time. For each planet and week, sum both hosts' seconds and divide by their combined session count and by 3600. Show hours per session, the count, and how many sessions lack a recorded end to acceptance. A completed session with zero wait counts. An incomplete cohort gives an observed average so far. Compare the two weeks only when both have sessions and complete coverage. Show N/A for a planet with spine sessions if none reached acceptance. Report a null planet as unknown and a missing host as not read. Either gap prevents an all-plots claim. Use the exposure dates to say which cohorts used the change.

## Vault

The census `vault` field counts vault calls per week, tool and planet. Never pool hosts. A vault call is a file, search or command tool call in Claude, or an `exec` or function call in Codex, whose input names `.slopmeister/vault` or `SLOPMEISTER_VAULT` or whose working directory is in the vault. Edits and patches are not vault calls. A call is a search when its tool is Grep or Glob, or when every command in it starts with `rg`, `grep`, `find`, `ls`, `fd` or `tree`. Commands split at `&&`, `||`, `;`, `|` and line ends outside quotes. `cd`, `echo`, `export`, `printf`, `head`, `tail`, `sort`, `uniq`, `wc`, `cut` and `true` do not count. Every other call is a read. One call is one result, also a command or a Codex batch that prints several notes. Its bytes are the UTF-8 length of the result. The cohort is the main sessions with a vault call in the week. A Claude helper counts under its parent session for exposure only, and a Codex helper is a session of its own. A call without a result counts under `no_result`, and its session counts under `incomplete` and stays out of the byte figures.

- Exposure, the safety count. `exposure.plots.<plot>` covers the client planet sessions and other clients' fields and has two numbers, each with its `sessions` and its session and field `pairs`. `named` is a call whose target names `fields/<id>/` or `_archived/<id>/`, also as a path that ends at the field folder such as a `cd` target. This is a wrong read, target 0. `listed` is a field path that only stands at the start of a result line, as search and list output print it, also inside escaped JSON of a Codex result. This is mostly harmless, so report it beside `named` and never add the two. A pair that a call named is not counted as `listed`. A path or link inside note text is a pointer and does not count. A compound read can carry a listing, so `listed` leans high. A call with an error or without a result does not count. Codex logs mark no error in one fixed shape, so a Codex call counts as without an error. The client fields are the IDs of the Engagements, Paperwork only and Archived tables of `fields/_INDEX.md`. `null` means that the census could not read that index.
- Large reads. `reads.all.share` is the share of reads with a result above `large_read_bytes`, 8,000 bytes. `reads.plots` gives it per planet. Target under 10%.
- Bytes. `bytes.<plot>` gives the complete sessions and their median, p90 and total vault bytes. Target, client planets 30% below the first report with this section.
- Lint. Run `ikarus cellar lint` and `ikarus cellar log | head -1` on each host. Report the `unresolved links` count with the host and the revision. Unknown property values and oversized entry notes are `not checked`. Target 0.

Report counts and planet names only, never a note path or note text of a client field.
