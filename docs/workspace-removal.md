# Remove a retired workspace

Use one command from outside the selected workspace:

```sh
ikarus workspace remove /absolute/repo/.worktrees/session
```

The Task interface is `task workspace:remove -- <path> [--force] [--self] [--stop-only]`. In another repository, use the absolute Slopmeister entry. This removes one directory and its abandoned check runs. Branches stay. Delete a merged local branch separately with `git branch -d <branch>`.

## Session endings

Claude Code, Codex, `agy`, and OpenCode share these paths on macOS and Linux. Slots add resource release, and companions go before the primary. Directory sessions use both `--self` entries with their own path.

| Entry and state | Result |
|---|---|
| Finished harvest: `ikarus workspace remove --self -- <primary>` | Persist report, detach, stop caller and descendants, verify terminal closure, recheck ownership, remove the saved set and slot. |
| Retained worktree: `ikarus workspace remove --self --stop-only -- <primary>` | Persist report and stop caller. Keep work, notes, registration, slot and claim. |
| Directory session that does not act on its inbox | Stop through `--directory --abandon --handoff <notes>`. Remove separately with `task workspace:remove -- <directory>` when ordered. |
| Pause at a question, gate or context limit | Keep worker and recovery notes available. |
| `task plot-session -- ... --redispatch` | Validate the saved set, close the predecessor, start one replacement. Keep configuration and work. |
| `task plot-session -- ... --abandon --handoff <notes>` | Stop the worker. Keep its workspace. Release a managed GitHub claim, retaining the open issue. Without an association, touch no tracker or claim. |
| Client exit, terminal closure or crash | Retain workspace, allocation and claim. Recover through redispatch or the owning harvest/abandon route. Never adopt orphaned processes for signalling. |
| Retired plain workspace: `task workspace:remove -- <path>` | Apply the checks below. Keep branches. |
| Retired slot: `task slot:down -- <repo> <plot> <name>` | Check allocation, occupancy and claims, then release its resources and saved set. Missing-worktree recovery needs `--slot`. |
| Failed `task slot:up` before worker opening | Roll back only that verified allocation. Retain uncertain live-worker state for inspection. |

Late terminal closure and redispatch use one monotonic ten-second budget for the close request and inventory polls, followed by a final half-second check. A still-listed terminal or unreadable final inventory refuses without deletion or a second conversation.

[Test cleanup](testing.md#test-files-and-cleanup) is limited to disposable worktrees owned by the test. After an interruption inspect scratch and confirm ownership before removing anything.

## Allowed paths and checks

For a multi-repository session, name its primary worktree. The command checks every companion with the existing registration, claim, lock, tracked-change and occupancy guards before removing any member. It then unregisters and removes companions, updates the saved set and removes the primary last. A companion is a worktree under `.slopmeister-repos/` whose own launcher state names the primary, on any branch. Other nested worktrees remain refused. Slot teardown uses the same checks and ordering.

The path must be one direct child of a main repository's `.worktrees/` or of `PLOT_SESSION_ROOT`. The session root defaults to `~/.slopmeister/sessions`. Directory sessions must have no Git metadata at their workspace root. Their child Bloom artifact repository is removed with the session. Repository roots, either container root, nested paths and symlinks in the managed path are refused. An ancestor alias above the managed root is resolved before Git registration is checked. Symlinks inside the removed tree are unlinked without following their targets.

External removal of a slot workspace is refused with its named `slot:down` command. A calling worker uses the shared `--self` entry, which checks its allocation and any check lease before stopping it. The local allocation file or the selected workspace's saved allocation flag identifies it. A missing file still needs its slot number. Unrelated global slot records do not identify this workspace. An occupying worker or failed process inspection also refuses removal. An active or unreadable surviving Git-metadata issue association refuses removal. A worker-written local receipt cannot release that claim. Harvest or abandon that task first. `--force` overrides none of these checks or a Git worktree lock.

Git checks every registered worktree, companions included. Changed, staged and untracked files refuse as unsaved work. Ignored files do not, and they go with the workspace. An edited tracked file that `git status` hides through the assume-unchanged or skip-worktree flag refuses too, and the message names it. This includes a tracked `.claude/settings.local.json`. A flag without an edit, a delivered file that matches its launch record and a path that sparse checkout leaves out do not count. A rebase, merge, `git am`, cherry-pick, revert or bisect that has not finished refuses too, also with a clean `git status`. When the folder of a worktree is already gone, Git's record of it gets the same check, and staged files in that record refuse. Use `--force` only to confirm the loss. Commits stay on their branch.

A detached HEAD or a different checked-out branch refuses removal, naming the expected branch and how to switch back. A nested checkout refuses in every case, submodules included, and the message names it. Remove it separately so its records and claims survive. Only a repository in `.slopmeister-tmp` can go with the workspace, as [Scratch repositories](#scratch-repositories) describes. A refusal preserves the directory and registration. Directory sessions skip only the check for unsaved work.

### Scratch repositories

A repository in `.slopmeister-tmp` goes with the workspace when no work is lost with it. Each commit of its references, its stash entries and the HEAD of each worktree must also exist in a repository of the session or on a remote of the clone. The check reads the saved remote branches and asks no server. A remote that is a local folder does not count. Uncommitted changes refuse, also new files that its settings hide. These repositories refuse too, because work in them can be out of sight.

- It has files marked assume-unchanged or skip-worktree.
- It is a shallow clone, Git cannot read it or its `.git` is a link.
- It is a worktree of a repository outside the scratch folder.
- It owns an existing checkout outside the scratch folder or inside a `.git` folder, or its settings name another work tree.
- A rebase, merge, `git am`, cherry-pick, revert or bisect in it has not finished.
- It has a submodule that is or was checked out, or files in the empty folder of one.
- It holds Git LFS files or its settings name Git LFS.
- Its settings name a filter program.

When the main checkout itself is a shallow clone, every scratch repository refuses. The message names the repository and the reason, with the commits.

A repository without a commit goes. So does one that has no remote and shares no first commit with a repository of the session, because tests create such repositories. A directory session has no repository to compare with, so there it refuses. The command names each repository on standard error before it removes anything and lists them in the result as `scratch_repositories`. A worker that removes itself has the names in its result log. Plain files and bare repositories in the scratch folder go without a check.

### Deletion

Git removes the worktree, then the command deletes the rest. The launch files `<name>.md`, `.command`, `.run` and `.orca` go too when the command file names this workspace. The tier record `<name>.tier` stays. Only directories inside the selected tree gain owner write permission. The [delivered service-action lock](service-actions.md) stays unchanged. If Git refuses and still registers the workspace, recursive deletion does not start. After a Git worktree is gone, the command makes Orca forget it, as [Orca's sidebar](#orcas-sidebar) describes.

## Recover a forgotten worktree

A worktree whose Git link is missing or leads nowhere refuses, also with `--force`. While Git still lists it, run `git -C <repo> worktree repair <path>` and retry. Never prune claim or lock metadata to bypass a refusal. When Git no longer lists it, nobody can tell whether unshipped work is lost. Inspect the folder, delete it by hand after accepting the loss and run `ikarus workspace forget <path>`. A slot workspace has its own route in [Finish a stopped release](slot-release.md#finish-a-stopped-release).

The only sweep is the [weekly housekeeping](weekly-sessions.md). Orca trash containers and entries are refused because their placement is not established by this command. An operator can inspect a retired entry and move it to an unused direct child of its repository's `.worktrees/`, then remove it by the same steps. Do not move a live workspace.

## Orca's sidebar

Orca keeps a worktree record after its directory is gone when a tab, saved layout or visit refers to it, so every removed worker would stay in the sidebar with a missing icon. Orca's CLI cannot forget such a record, because `orca worktree rm` looks the worktree up with `worktree show` first, and that lookup fails for a missing path.

Slopmeister therefore puts an empty detached checkout back at the removed path with `git worktree add --detach --no-checkout`, waits until Orca sees it and removes it through `orca worktree rm --worktree id:<repo id>::<path> --force`. Git refuses a path that exists or that it still lists, so a live worktree is never touched. A detached checkout has no branch, so Orca deletes no branch. Orca's CLI removal runs no `orca.yaml` archive hook without `--run-hooks`. Orca also drops its saved tabs and layout for that worktree, and it removes a `pr-*` fork remote that Orca itself created once no workspace uses it. It never removes `origin` or `upstream`.

`ikarus workspace remove`, harvest, `slot:down` and a failed slot launch's rollback make Orca forget the worktree or session folder they removed. Removal still succeeds when Orca is closed or refuses, and prints `stays in Orca's sidebar` and the next step.

Run `ikarus workspace forget` with Orca open to forget every removed local worktree Orca still shows, on each workstation. It reads Orca's `profile-state.db` read-only, from `~/Library/Application Support/orca/profiles/local-default/` on the Mac and `~/.config/orca/profiles/local-default/` on Linux. It prints each forgotten path and exits 1 when Git still lists a missing path or Orca refuses. A missing store or a changed store format refuses and names this page. Only direct children of a repository's `.worktrees/` are forgotten.

## A worker removes its own worktree

For finished or handed-back work, [harvest](../assets/skills/harvest/SKILL.md) runs `cd <main-checkout> && ikarus workspace remove --self -- <absolute-worktree>`. Only the calling worker can occupy it. Removal forgets its saved inbox only if the launch command identifies that workspace.

Finished and unfinished harvests require a nonempty UTF-8 report on standard input. Use a quoted here-document, as below, with a delimiter absent from the report. The parent writes the report to the private 0600 result log and flushes it to standard output before forking. The report counts as delivered in that log. The client may close before showing the output. A manager, dispatcher or proof owner that sent harvest reads the complete report from the exact result log on the worker host and passes it on. Confirm shutdown separately from report delivery. Input must close within five seconds and fit in 65,536 bytes. Terminal control characters other than newline and tab are refused. Missing, blank, unreadable or oversized input and failed report delivery refuse shutdown. Ordinary removal without `--self` reads no report. No removal command reads a session transcript.

Before it detaches, the command looks for notes that the task may have made false. It takes the issue, the merged pull request of the branch, the numbers which that pull request names, the ticket keys in its title and the files it removed. It searches the field of the session's plot, `knowledge` and `_system`, never the field of another plot. It leaves out research notes, `retros`, `_archived` and links. A note whose path stands in the report is not listed. When notes remain, or GitHub or a note cannot be read, the command refuses once with the reason or the list, which names the matched word behind each line, and the next call for the same commit goes through. It changes no note. `--stop-only`, directory sessions and repositories outside GitHub skip the search. In a multi-repository session only the primary repository counts.

The command returns a pending line with that private result log under Slopmeister's `tmp/plot-session/`. If that line never appears, read the newest `<main-checkout>/tmp/plot-session/<worktree-name>.remove.*.log` on the worker host. An empty log does not deliver a report. The cleanup process leaves the worker's process tree, stops the worker and its recorded descendants through the launcher, waits for terminal closure, then runs the ordinary checks again before deletion. A slotted worktree uses the same command and unique result log, with its allocation and check lease checked before shutdown and its resources released afterwards. An active claim always keeps the workspace. Shutdown failure also keeps it. Read the exact log for completion or refusal. A late refusal names the kept workspace and cleanup command.

## Stop an unfinished session

When harvest keeps a worktree, save its recovery notes and include the full report in the shutdown call:

```sh
ikarus workspace remove --self --stop-only -- <absolute-worktree> <<'HARVEST_REPORT'
<full report naming the unfinished state, retained work and next action>
HARVEST_REPORT
```

Run outside the tool's sandbox. The delivered permission binds the saved executable and the session's own workspace. Claude matches the exact spelling. Codex matches it as a prefix, so the command itself rejects trailing arguments after `--`. Stop-only requires `--self` and refuses `--force`.

The sole calling worker is identified before detachment and checked again by process ID and birth identity before shutdown. A different caller, a nested reviewer, another occupant, a replacement worker or failed inspection refuses the stop. The existing shutdown closes that worker and its recorded descendants. Finished worktree and slot self-cleanup use the same identity check.

Stop-only preserves the worktree, registration, branch, tracked and untracked work, locks, slot and claim. It skips deletion guards and resource release. The unique result log must contain `session stopped, workspace kept:`. A pending line proves neither shutdown nor removal. A refusal preserves the workspace. Resume through redispatch. A pending harvest question remains a pause.
