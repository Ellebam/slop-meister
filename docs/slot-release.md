# Release a slot

[Slots](slots.md) · [All documentation](README.md)

Applications record their owned process groups under the slot state directory's applications folder. Release runs the declared stop phase before deleting their records, stack or worktree. A failed stop or nonempty registry keeps the slot intact.

An independent test holds an exclusive lease on its worker slot. Ordinary release refuses while that check runs. Recovery of a retained check lease restores the worker without releasing its stack or allocation. Follow [Independent checks](slots.md#independent-checks) before ordinary teardown.

Run `task slot:down` outside the worktree. It verifies the plot and session allocation, refuses occupying workers and refuses uncommitted tracked changes, also those an index flag hides as [workspace removal](workspace-removal.md) counts them, and nested worktrees. A slot without a valid Git link refuses and names the repair command. A detached HEAD refuses, because its commits are on no branch. Untracked and ignored files are not checked. `--force` confirms discarding uncommitted tracked changes, detached commits and the submodule commits and stashes that no remote branch holds, as [workspace removal](workspace-removal.md) describes. An issue association outside `released` or `closed` refuses and names the abandon command. Its Git metadata preserves this check even without a worktree or Git link. Harvest or abandon first.

A worker occupies the worktree when a `claude`, `codex`, `agy`, or `opencode` client process has its working directory at the worktree or beneath it. `slop workspace occupants` is the one definition, shared with the launcher's redispatch, and the refusal names every occupant. Use launcher redispatch or abandonment to close a known worker before `slot:down`. That path records its descendants before signalling, stops them child-first and verifies every recorded process has gone. Manually closing a terminal must stop that worker's descendants too, because resource teardown cannot reconstruct ownership after the client disappears. When a slotted launch fails, the launcher's message stands and no cleanup command is printed, because the launcher can fail after its worker has started.

A worker ends through [harvest](../assets/skills/harvest/SKILL.md). Its single `slop workspace remove --self -- <primary-worktree>` entry verifies the slot before shutdown, then releases it after the worker stops. Finished and unfinished harvests share the [report and shutdown contract](workspace-removal.md#a-worker-removes-its-own-worktree) and unique result logs.

| Removed | Kept |
|---|---|
| Exact-label Compose containers, volumes and networks | Git branch |
| Slot data directory | Launcher kickoff files and trust entries, until the next launch removes them |
| Worktree | |

> [!WARNING]
> Teardown deletes slot data and Docker resources selected by the exact `com.docker.compose.project` label. Neither the editable environment file nor the worker-editable manifest selects deletion targets.

Teardown removes the worktree before the slot data directory. Git removes what it can, and teardown then deletes what Git left behind, including files and directories without write permission. It changes permissions only inside that worktree and follows no symlink inside it. It refuses a symlink at the worktree path. When Git refuses the removal, teardown stops with Git's reason and keeps the worktree. When the deletion fails, the message names the cause and the command that finishes the release. In both cases the slot data directory stays and the slot stays claimed, while Compose resources are already removed.

A leftover is a directory at the worktree path that has neither `.git` nor `.slot.env`, so Git no longer tracks it. Release it with `--slot <n> --force`. Git cannot check a leftover for unsaved work, so teardown refuses without `--force` and prints the exact command. It also refuses while a worker occupies the directory.

When a removal stops halfway and leaves `.git` without `.slot.env`, `--slot <n>` takes the slot identity from the slot state directory only when that state names this plot, slot and workspace. The launcher record in Git must also confirm that this worktree used a slot for this plot. A matching session name in another repository is insufficient. In that recovery, missing tracked files do not block the release, while changed or staged files, an occupying worker or a mismatched state still refuse.

Repeating teardown with `--slot <n>` reports nothing live and exits 0. Without the number, it refuses because neither a removed worktree nor a leftover can identify the slot.
