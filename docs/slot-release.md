# Release a slot

[Slots](slots.md) · [All documentation](README.md)

Applications record their owned process groups under the slot state directory's applications folder. Release runs the declared stop phase before deleting their records, stack or worktree. A failed stop or nonempty registry keeps the slot intact.

An independent test holds an exclusive lease on its worker slot. Ordinary release refuses while that check runs. Recovery of a retained check lease restores the worker without releasing its stack or allocation. Follow [Independent checks](slots.md#independent-checks) before ordinary teardown.

Run `task slot:down` outside the worktree. It verifies the plot and session allocation, refuses occupying workers and applies the checks of [workspace removal](workspace-removal.md#allowed-paths-and-checks) for unsaved work, HEAD and nested checkouts. A slot without a valid Git link follows [Finish a stopped release](#finish-a-stopped-release). `--force` confirms only the loss of unsaved work. An issue association outside `released` or `closed` refuses and names the abandon command. Its Git metadata preserves this check even without a worktree or Git link. Harvest or abandon first.

A worker occupies the worktree when a `claude`, `codex`, `agy`, or `opencode` client process has its working directory at the worktree or beneath it. `ikarus workspace occupants` is the one definition, shared with the launcher's redispatch, and the refusal names every occupant. Use launcher redispatch or abandonment to close a known worker before `slot:down`. That path records its descendants before signalling, stops them child-first and verifies every recorded process has gone. Manually closing a terminal must stop that worker's descendants too, because resource teardown cannot reconstruct ownership after the client disappears. When a slotted launch fails, the launcher's message stands and no cleanup command is printed, because the launcher can fail after its worker has started.

A worker ends through [harvest](../assets/skills/harvest/SKILL.md). Its single `ikarus workspace remove --self -- <primary-worktree>` entry verifies the slot before shutdown, then releases it after the worker stops. Finished and unfinished harvests share the [report and shutdown contract](workspace-removal.md#a-worker-removes-its-own-worktree) and unique result logs.

| Removed | Kept |
|---|---|
| Exact-label Compose containers, volumes and networks | Git branch |
| Slot data directory | Launcher kickoff files and trust entries, until the next launch removes them |
| Worktree | |

> [!WARNING]
> Teardown deletes slot data and Docker resources selected by the exact `com.docker.compose.project` label. Neither the editable environment file nor the worker-editable manifest selects deletion targets.

Teardown removes the worktree, then the slot data directory and last the launch reference. Git removes what it can, and teardown then deletes what Git left behind, including files and directories without write permission. It changes permissions only inside that worktree and follows no symlink inside it. It refuses a symlink at the worktree path. When Git refuses the removal, teardown stops with Git's reason and keeps the worktree. When the deletion fails, the message names the cause. In both cases the slot data directory stays and the slot stays claimed, while Compose resources are already removed.

## Finish a stopped release

`ikarus slot status <repo>` lists a slot that a stopped removal left behind, with its number and the command that releases it. For a folder without Git's link that command has `--force`, and the line says to inspect the folder first. When that folder still has its `.slot.env`, the slot shows as in use, and `ikarus slot down` without the number prints the command. `ikarus slot up` prints the same line when that slot blocks an allocation. A launch that is still preparing can show the same line for a moment. Its lock then refuses the release.

The slot state directory holds an equal copy of `.slot.env`. With `--slot <n>` the release takes the identity from there. That copy must name this plot, number and workspace, and a copy in the worktree must equal it. The session record in Git must confirm that this worktree used a slot for this plot. When Git's record is gone, the launch reference must name this exact path and folder. The state names no repository, so a workspace with the same name in another repository also refuses, and so does a stack file outside this workspace. A slot without any launch record stays, and `ikarus slot up` names it.

| What is left | Command |
|---|---|
| Worktree with a valid Git link, some files missing, companions included | `--slot <n>`. Missing tracked and delivered files do not block, because Git still holds their content. Changed, staged or new files refuse. |
| Worktree whose Git link is gone or leads nowhere | `--slot <n>` refuses, because nobody can tell whether unsaved work is lost, and prints the exact command with `--force`. Inspect the folder first. |
| No worktree | `--slot <n>` |
| Nothing | `--slot <n>` changes nothing and exits 0. |

While Git still records a lost worktree, its HEAD must be on the expected branch, also with `--force`. The refusal names the commit and the command that returns HEAD to the branch. For a detached HEAD it first names the commands that save the commits as branches, also the start of a paused rebase. A damaged record refuses and names the folder to inspect.

An occupying worker, an active issue claim, a Git worktree lock, a check lease, a nested checkout that [holds work](workspace-removal.md#scratch-repositories) and any mismatch refuse in every row, also with `--force`. Worker, claim, lock and HEAD are checked again after the stack stopped. Without the number, teardown refuses, names the missing part and, while the slot is still taken, the command that finishes the release. A companion that lost its own Git link refuses. Run `git -C <companion repo> worktree repair <path>`. When Git no longer lists it, inspect that folder, delete it by hand and run the release again.
