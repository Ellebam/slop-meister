---
description: "Allocate, inspect or release an isolated worktree and stack."
---

# Slot

One worktree, task and slot per session under `<repo>/.worktrees/`. See `plots/<plot>/plot.toml` (shipped default in `assets/plots/<plot>/plot.toml`), `.slot.env` and `docs/slots.md`. Independent check borrows the same slot exclusively, resets disposable data before and after and restores before worker resumes.

## Select the route

Follow [dispatcher](../launch-agent/dispatcher.md#choose-the-worker-command). Use a slot for freeform stack work unless declared none. Inactive freeform may launch plain. Prefix new names per launcher, retain saved names for recovery and release. Remote allocation adds `--host <alias>` and quoted paths per `docs/remote-dispatch.md`. Check and release on owner host.

## Check the work before acting

Determine unfinished work from fresh Git and tracker evidence, separately from allocated resources. Compare the slot branch with its actual target branch using `git rev-list --left-right --count <base>...<branch>`, then read its dirty state, pull request and ticket status. Check the ignored task notes explicitly. Zero ahead, zero behind and a clean tracked tree can be a live planning session. A branch far behind a fresh base with a done ticket can be a merged remnant, but verify the merge, including squash merges. No count alone proves a slot idle.

Containers and worktree presence prove neither active work nor availability. Keep the allocator's listener, ownership and cleanup checks. Before acting on a dispatcher's claim about your slot, recheck it locally. A stale premise invalidates only the dependent part of the instruction. Report the mismatch and continue independent authorized work. No state check grants permission to overwrite, reassign or remove a slot.

## The ritual

1. From the Slopmeister root, run `ikarus slot up <repo> <plot> <name> [--slot <n>] [launcher args]` with the kickoff on stdin. Require the launcher's confirmed delivery. Allocation selects the lowest free number, checks actual listeners, and reports any collision. Fixed configuration, the allocation, declared commit permission, ready Compose services and successful declared repository setup must precede worker opening. Setup output remains ordinary untracked or ignored work. Inspect it before any explicit removal.
2. Read back and report the returned allocation with the launcher's report, including the slot, worktree and ports. Do not infer resources from another slot.
3. Run `ikarus slot status <repo>` only when asked. It reports live resources, listeners, stray ports and workers. Without a repository it lists expanded definitions and permitted cross-plot overlap. Never poll it on a loop.
4. Release only under the operator's order or through docking. From the main checkout, use `ikarus slot down <repo> <plot> <saved-name>`. A worker ends through docking, whose `ikarus workspace remove --self -- <primary-worktree>` entry also releases its slot. Other live workers and active issue claims refuse release. Stop or dock/abandon them through their owning route first. Uncommitted tracked changes, also those an index flag hides, require `--force` with accepted loss. If its worktree was removed by hand, use the explicit `--slot <n>` recovery from the contract. Teardown targets only resources with the allocation's exact project label, data and worktree. The branch, trust entry and kickoff stay.

If Compose or setup fails, the worker stays closed. Keep the slot and worktree for inspection. Check the branch and services, then follow the recovery steps in `docs/slots.md`. After an opening attempt, check for a live worker before any cleanup. The release rules above still apply.

A definition is written once per planet, by a person, and reviewed at commit like a planet fragment. Before writing a definition, read the project's Compose files and environment examples. Reuse its variable names. Every declared port must move with the slot number. The shared validator requires a slots table for every repository and checks intra-plot collisions. Allocation checks live listeners. Cross-plot overlap alone is not an error.

A successor's handoff keeps every unanswered operator question verbatim.
