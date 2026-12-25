# Save and recover vault notes

The vault holds the growing memory of your projects as plain Markdown files on your computer, and you can open them in any editor such as Obsidian. Git tracks each saved change, so you can see what an agent changed and bring back an older note. By default the Git history sits outside the vault at `~/.local/share/slop/cellar.git`. Syncing with Google Drive is optional.

[Overview](../README.md) · [All documentation](README.md) · [Context and ownership](context-layer.md) · [Scheduled history](vault-history-scheduled.md) · [macOS vault history access](vault-history-macos.md)

> [!IMPORTANT]
> Keep Git metadata outside the vault. Never copy a Git directory into a mirror.

## Where the vault lives

For a vault on one computer, name it in `~/.config/ikarus/config.toml` before `ikarus cellar init`, or the later commands look in `~/.slop/cellar`. Give that file mode 0600.

```toml
[paths]
cellar = "~/.slopmeister/vault"
```

The doctor then asks for `paths.bundle`, a folder for a copy on another disk. Without a second disk that one line stays. Choose the other paths in [cellar setup](#test-the-rust-cellar). Keep the vault, external history and recovery bundle separate. Use `ikarus doctor --cellar examples/vault` for the public example.

## Enable history before editing

Check the selected folder and Git identity before `ikarus cellar init`. For an existing vault first identify the external history and preserve a recovery copy. Stop on ownership or path errors. Use the same lock for all writers.

## Everyday commands

Run `ikarus cellar status --porcelain -- note.md` before editing. Commit only named paths with `ikarus cellar commit "Update notes" -- note.md`. Confirm a clean result. A busy lease returns exit 75. Retry later. Leave another writer's changes untouched.

### A note committed on the other host

With `cellar.sync = "drive"`, run `ikarus cellar adopt -- note.md` on a change. On every other host, macOS and Linux, compare the note's hash with the one its sender names and commit the note on a match. On mismatch preserve both revisions and compare them before committing.

### Runtime overrides

Use `SLOP_CELLAR` for a temporary choice or configure permanent paths as described below.

## Scheduled history

See [scheduled vault history](vault-history-scheduled.md).

## Merge a conflict copy

When two hosts commit the same note between two syncs, both commits succeed and the sync puts the older text aside as a [conflict copy](drive-access.md#sync-on-linux). Every `ikarus cellar` command except `obsidian` then prints one line per copy on stderr, on each host, until the copy is gone. The line names the note, the copy and `git merge-file --union <note> /dev/null <copy>`. The empty base keeps every line of both versions, so a changed line stands there twice and a deleted line is back. Look at the result, commit the note by name, then remove the copy. If the command fails, for example because the note was moved, keep the copy and merge it by hand.

For a merge without doubled lines take a committed version of the note from before the edits of both files as base instead of `/dev/null` and leave out `--union`. A base that already holds one side's edit makes the merge revert that edit without a mark. When unsure take an older version, which only marks more overlaps. `task vault:lint` also reports numbered copy candidates such as `note (1).md` when `note.md` exists. Compare them and keep both until reviewed. A matching filename is not deletion authority.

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

`task vault:init` stops with `repository already exists` when the vault's Git directory exists. That directory is `~/.local/share/slop/cellar.git` or the path in `paths.cellar_git`. If it is damaged, move it elsewhere and keep it for diagnosis. To restore from a bundle, also move any notes still in the vault folder to a safe place. `--from-bundle` needs an empty vault folder and otherwise stops with `restore needs an empty folder`. Without `--from-bundle`, the command keeps the notes and starts a new history. The old history does not come back.

## Test the Rust cellar

The Rust command defaults to `~/.slop/cellar` with history in `~/.local/share/slop/cellar.git`. Select notes with `SLOP_CELLAR`. Set `paths.cellar`, `paths.cellar_git` and `paths.bundle` in `~/.config/ikarus/config.toml` for permanent paths. Point `paths.bundle` to a folder that syncs to another machine and give each host its own file name, because every host has its own history. `ikarus doctor` reports a missing setting. Drive mode on macOS uses the synced `Backups` folder without it. To share the legacy lock, use the same external Git directory. If group or others can write there, run `chmod go-w` on that directory first.

Git sync needs an explicit private `origin` and common history. Conflicts stop sync. Set `cellar.sync` to `"none"` for local work or `"drive"` for mirrored files. Give each host a unique `cellar.alias`.

On Linux set `cellar.drive.remote` to the rclone folder and `paths.documents` to the documents mirror. Before initialization run `ikarus cellar drive-sync --resync` into an empty folder. Preserve any previous copy for [recovery](drive-access.md). Later run `ikarus cellar drive-sync` without flags. Keep the Git directory outside the mirror.

Run `ikarus cellar init` with a Git identity. Check `ikarus cellar status --porcelain -- note.md` before editing, then run `ikarus cellar commit "Update note" -- note.md`. Retry exit 75 later. For a change from another host follow [the rule above](#a-note-committed-on-the-other-host).

Run `ikarus cellar sweep` to snapshot notes and refresh the recovery bundle. Test `ikarus cellar init --from-bundle <bundle>` in a spare home with an empty folder and unused Git directory. Compare `ikarus cellar log` and restored files. `ikarus cellar log -- note.md` lists only the commits of that note, also after its deletion. Run `cargo test --locked -p slop-cellar` for disposable examples.
