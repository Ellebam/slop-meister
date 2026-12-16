# Save and recover vault notes

The Markdown notes are ordinary local files. Drive sync is optional. Obsidian is the preferred editor, but correctness and history do not depend on it. Their Git repository stays outside the vault, at `~/.vault-git/obsidian.git`.

[Overview](../README.md) · [All documentation](README.md) · [Context and ownership](context-layer.md) · [Scheduled history](vault-history-scheduled.md) · [macOS vault history access](vault-history-macos.md)

> [!IMPORTANT]
> Keep Git metadata out of the vault, including `.git`, `.gitignore` and gitfiles. The `vaultgit` wrapper supplies the external Git directory and vault work tree. Excludes come from the installed [runtime source](../slopmeister/vault/runtime/exclude).

## Where the vault lives

Every tool finds the vault at `~/.slopmeister/vault`. `SLOPMEISTER_VAULT` overrides it for a command or session, and the doctor's `--vault` selects a read-only inspection target. A local directory or a link to one is valid. All notes must be readable locally.

For a first read-only check from the checkout:

```bash
bin/slopmeister workstation doctor --vault examples/vault
```

Inspect the returned `vault` and `vault-local` rows. An overall exit zero is not an assertion that every unrelated tool or login is ready. On a fresh machine this check requires neither Drive nor vault Git history. Once a history repository or commit job exists, the doctor also checks history. Installed Linux sync commands or units enable the Drive checks, including rclone. Partial or broken configured integrations remain errors.

Use the [workstation procedure](../src/skills/workstation/SKILL.md) to copy the example into a new local vault without replacing an existing one. Before agents edit that vault, enable history below. For optional mirroring and cloud-backed recovery, follow [Drive setup](drive-access.md).

On macOS, `find ~/.slopmeister/vault/ -flags +dataless` must print nothing. The trailing slash enters a symlink. On either platform the doctor's `vault-local` row checks local readability. If using Obsidian's optional CLI, pass the vault name registered in that app.

To move the vault, copy it and repeat `rsync -a --checksum --dry-run --itemize-changes <old>/ <new>/` until it prints nothing. Update the local path only while no prepared session is active or paused. Prepared sessions keep their old fixed grants, so resume through a fresh preparation after the move.

## Enable history before editing

Configure your Git name and email, then run `task vault:init`. It commits the initial notes into `~/.vault-git/obsidian.git` and leaves the vault free of Git metadata. For an existing history, use [recovery](#recover-after-loss) instead. The installed runtime and wrappers come from workstation setup.

Install the shared history entries after initialization:

```bash
task home:install -- .vault-git/bin/vault-commit.sh .vault-git/obsidian.git/info/exclude
```

On macOS, install `.vault-git/VaultCommit.app` and `Library/LaunchAgents/local.vault-commit.plist` through the same named-entry command, then complete [applet consent](#give-the-applet-access). On Ubuntu:

```bash
task home:install -- .config/systemd/user/vault-commit.service .config/systemd/user/vault-commit.timer
systemctl --user start vault-commit.service
```

The job creates the first recovery bundle. On macOS, use the immediate-job command in [scheduled vault history](vault-history-scheduled.md) after consent. Check the log and `vault-history` result before treating backup as ready. A fresh baseline protects subsequent edits, but it cannot restore history from before initialization.

## Everyday commands

```bash
task vault:status
task vault:log
task vault:lint
```

Optional Obsidian index queries use the installed read-only boundary:

```text
slopmeister-vault obsidian -- vault=<registered-name> search query='<keywords>'
```

It accepts only read-only search, link, property, orphan, tag and open operations, terminates their process group on timeout and never retries. Exact reads, writes, lint and commits use the Markdown filesystem directly.

To commit work, name the exact vault-relative paths:

```text
task vault:commit -- "One line message" -- <vault-relative path>...
```

The command commits only those literal paths, preserving another session's staged files. It refuses a named directory, which would commit every changed note inside it, and a path with control characters. It commits the whole named file, so check the named path’s status before editing, run `adopt` on a dirty note, as below, and leave a change it does not adopt alone. It prints the commit stat. A failed add or commit returns nonzero, names the failed phase and paths, and leaves the Markdown and Git index dirty for inspection and recovery. A commit can succeed before printing its stat fails, so inspect HEAD and the named paths' status before retrying an uncertain commit. `task vault:commit` is the repository convenience form, and installed `slopmeister-vault commit` is the same contract from any worktree or directory session. A session commits each named note after its edit and confirms that it is clean, so the delivered session settings allow `slopmeister-vault commit` and `slopmeister-vault adopt` without an approval question. That exception covers the `commit` and `adopt` subcommands under that exact name on `PATH`, nothing else.

| Exit | Meaning |
|---|---|
| `0` | Named changes committed. |
| `1` | Nothing to commit, a helper is missing or Git failed. |
| `2` | Invalid message, paths or separator. |
| `75` | The commit lease is busy. |

Manual named commits and the scheduled sweep share `~/.vault-git/obsidian.git/slopmeister-coordination/commit.lock`. The holder keeps the lock until its owned writer processes stop, including cancellation and the default 300-second execution deadline. A timeout returns `124`, and cancellation reports a nonzero status. Inspect partial writes before retrying. Ordinary reading and editing stay outside the lock. Busy manual commits refuse immediately, the scheduled job skips that run.

Status and log tasks use `~/.vault-git/bin/vaultgit`. `slopmeister-vault lint` prints vault-wide counts. Add `--area <vault-relative folder>` to resolve that folder's wikilinks and relative Markdown links against the vault. Local and cross-note heading fragments must resolve by decoded heading text or ordinary Markdown slug. Unsupported block references and nested heading paths are reported. Frontmatter `status: published` marks a live-page-owned mirror. Its unresolved `protected links` do not fail area lint but remain in vault-wide counts. Add `--shallow` to leave the folder's subfolders out, which harvest uses for a field folder whose project and ticket folders are areas of their own. Plots requiring [groom](../src/skills/groom/SKILL.md) maintain content before review or handback. Harvest also finishes authorized routine document gaps through groom. Run area lint after maintenance and retain protected findings. `SLOPMEISTER_VAULT` points the command at another vault, which is how `tests/integration/vault/test_lint.py` uses a disposable one.

### A note committed on the other host

Each host keeps its own history, and only the files sync. A note that the other host committed by name therefore shows as changed here until this host commits it. A named commit writes `vault-head-<alias>.json` to `Backups/` in My Drive, next to the bundles. It lists the blob of every committed path and the commit time. On Linux it reaches the other hosts through the documents sync. `<alias>` comes from the [machine alias](agent-hosts.md#set-the-machine-alias). Without an alias or a Drive folder, the commit still succeeds and prints a warning.

```text
~/.vault-git/bin/slopmeister-vault adopt -- <vault-relative path>...
```

`adopt` runs under the commit lease. It commits, in one commit, each named note whose exact bytes another host's listing names and whose modification time is not later than that listing's commit time. Drive keeps the modification time of the source, so an edit made after the listing never counts as proven, even when it restores the listed bytes. It prints `adopted from <alias>: <path>` or `left: <path> (<reason>)` and never stages a left path. The reasons are `no listing`, `not in listing`, `different content`, `changed after the listing`, `staged change` and `unreadable`. A left note is another session's change. Exit `0` means every path was adopted, `1` that any was left or the commit failed, `2` invalid paths and `75` a busy lease. Scheduled sweeps write no listing, and a deletion is never adopted.

### Runtime overrides

`SLOPMEISTER_VAULT`, `VAULT_GIT_DIR`, `VAULT_LOCK`, `VAULTGIT` and `SLOPMEISTER_VAULT_LAUNCHER` remain supported. The runtime resolves the selected paths before lock re-entry and preserves them. Child commands discard Python and Git startup injection variables while retaining the selected public paths and Git author identity. The installed launcher uses isolated Python and suppresses shell startup injection. No command installs or migrates a vault automatically.

Quoted Markdown link titles are excluded from destination lookup. Area lint reads locally available regular Markdown files and never follows note symlinks. Confirm the dataless check above prints nothing before treating zero as complete coverage. Zero lint counts still require a separate check that retained notes remain reachable through the area's navigation.

## Scheduled history

See [the schedule, installed files and failure recovery](vault-history-scheduled.md).

## Merge a conflict copy

`task vault:lint` counts conflict copies and prints the merge steps. The base is a committed version of the note from before the edits of both files, taken from the history of the machine that merges. `git merge-file <note> <base> <copy>` then joins both edits and marks only those that overlap. A base that already holds one side's edit makes the merge revert that edit without a mark. When unsure take an older version, which only marks more overlaps. For the append-only retro log add `--union`, both machines append at the end and every entry stays. Then remove the copy and commit by name. Lint also reports numbered copy candidates such as `note (1).md` when `note.md` exists. Compare them and keep both until reviewed. A matching filename is not deletion authority.

## When the job stops

Use the [job diagnostics](vault-history-scheduled.md#when-the-job-stops) before retrying.

## Compare a numbered copy

`task vault:lint` fails on numbered candidates such as `x (1).md` beside `x.md`. A candidate can hold unique content. Compare both files and keep both until the operator decides. These are not bisync conflicts. For duplicates still in Drive, follow [sync recovery](drive-access.md#sync-on-linux).

## Give the applet access

Follow [macOS applet consent](vault-history-macos.md#give-the-applet-access).

## Recover after loss

Use the lost machine's own verified bundle when available. Check a surviving peer bundle before using it, because it can lack commits the lost machine made. Recover with this command.

```text
task vault:init -- --from-bundle <bundle>
```

Then install the [history entries](#enable-history-before-editing). Without a bundle, `task vault:init` creates a fresh baseline. The package initializer requires `_system/` in the vault and refuses a vault containing `.git`.

It returns untouched while any `~/.vault-git/obsidian.git` directory exists. A corrupt remnant must therefore be handled explicitly before rebuilding. Preserve it for diagnosis before deciding to remove it.

## Test the Rust cellar

The Rust command uses `~/.slop/cellar` and keeps history in `~/.local/share/slop/cellar.git`. Set `SLOP_CELLAR` to select the notes. In `~/.config/slop/config.toml`, set `paths.cellar`, `paths.cellar_git` and `paths.bundle` to choose permanent locations. Use absolute paths or start with `~/`. To share the Python writer's lock, both writers must point to the same external Git directory.

Run `slop cellar init` with a configured Git identity. An empty folder gets a starter note. Check `slop cellar status --porcelain -- note.md` before editing, then run `slop cellar commit "Update note" -- note.md`. Retry exit 75 later. After an interruption inspect the history and index first.

Git sync is the default. Initialization never sets a remote. Configure one private `origin` for the external repository before using `slop cellar sync`. Two copies need a common history. Divergent edits merge only when Git can integrate them safely. If a conflict stops sync, keep both histories for review.

Set `cellar.sync` to `"none"` for local work or `"drive"` for mirrored files. Set `cellar.alias` to a unique host name. On Linux set `cellar.drive.remote` to the rclone folder and `paths.documents` to the local documents mirror. Run `slop cellar drive-sync` on an initialized mirror. Keep Linux bundles outside it. Use `slop cellar adopt -- note.md` to commit a matching peer copy.

Run `slop cellar sweep` to snapshot notes and refresh the recovery bundle. Test `slop cellar init --from-bundle <bundle>` in a spare home with an empty folder and unused Git directory. Compare `slop cellar log` and the restored files. Run `cargo test --locked -p slop-cellar` for disposable examples.
