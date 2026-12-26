# Install the chosen home entries

These files give every agent on this computer the Ikarus rules, permissions and hooks. `~/.local/bin/slop --version` must work first, because the hooks call that program and commands can be refused without it. After a source build, do the [First install](releases.md#install-or-update-from-a-release) with your own file.

Run the commands from `~/.local/share/slop/current`, or from a rendered checkout of the same version. In another folder the preview can miss files. On a first install the preview often offers a merge for `.claude/settings.json`, because Claude Code has already written that file. That is normal, and your own settings stay. Use the `--adopt` command from the preview. A plain install skips that file. If the preview asks for `chmod go-w`, run it on the named file in your home folder, for example `chmod go-w ~/.claude/settings.json`. On Ubuntu your group can change new files, and the install refuses that.

## The settings folder

Your own settings for Ikarus are in `~/.config/ikarus`. A computer that has only `~/.config/slop` keeps using that folder. There, read `~/.config/slop` wherever a guide says `~/.config/ikarus`, and do not create the new folder beside it. As soon as `~/.config/ikarus` exists, only that folder counts and `ikarus doctor` reports that both exist. Versions before 1.2.0 read only `~/.config/slop`, so rename the folder only when no worker runs one of them. The folder `~/.config/slopmeister` is a different one and stays.

## Preview and install

Use the [two-host trial](releases.md#try-a-fix-before-release) for binary fixes. Merge and validate each fix on both hosts before publishing a batch. Binary rollback leaves home entries alone. Preview them again before restoring any settings.

Use a verified release. Check the target home and review the intended files before installing.

Outside a source checkout, if your overlay has a [bot manifest](orca.md#bots), run `ikarus install --diff` to preview the combined built-in and private planets. Preview, install, `ikarus install drift` and `ikarus doctor` can save and reuse a private copy under `~/.local/share/slop/dist/<hash>/`. Preview leaves installed settings unchanged. Keep copies that supply linked bot skills. Deleting them breaks those links. `ikarus update` refreshes existing bot folders' delivered skill links from the newly selected release while leaving local files, own skills and unreviewed roster edits untouched. If `paths.skills` is configured in `config.toml`, bot links continue pointing to that custom directory.

To install from [matching sources](testing-rust.md#stage-the-rust-workspace), render and preview from the checkout root.

```sh
ikarus render
ikarus render --check
task home:diff
ikarus install --diff .claude/CLAUDE.md .codex/AGENTS.md
```

The preview keeps one line per pending action. For `bot.json` and `settings.json`, indented lines show added, modified and removed fields after any merge. For example, a change to `release` alone shows the new digest and, if the installed file still matches the install record, the old digest. The preview hides old digests from edited or untracked manifests. Permission lists show added and removed rules. `ikarus install --diff --json` includes the same lines in `message`.

The preview shows only known field names, selected settings, digests and recognized public rules. It marks other data as `[redacted]`. Invalid global client settings stop the merge. If a replacement can proceed but the old JSON cannot be compared, the preview reports that the summary is unavailable. It marks truncation after 512 detail lines across files. Review hidden changes locally before approval. Select fewer files to narrow a long preview.

If the preview shows only plain install, merge or link actions, use `ikarus install` with the same selection after approval. For example, run `ikarus install .claude/CLAUDE.md .codex/AGENTS.md` for the selection above. When the preview offers `--adopt`, use `ikarus install --adopt <digest>` with the same selection only after reviewing the replacements and merges. Repeat the preview if the files change.

With a release installed, `ikarus install --diff .local/bin/op` previews the Rust [1Password wrapper](1password-access.md). A full install or `ikarus install .local/bin/op` links a missing entry to the active release. For the original Python launcher, review the preview and run `ikarus install --adopt <digest> .local/bin/op` to back it up and replace it. Other files and links stay in place with `preserve foreign`. Use `ikarus install --rollback .local/bin/op` to restore the previous launcher or undo a new link.

A full `slop install` or `slop install .local/bin/ikarus` links `~/.local/bin/ikarus` to the active release. It leaves any other file or link there untouched and prints `preserve foreign`. Debian and Ubuntu have a Scheme compiler package with the same name. `slop doctor` warns you when another `ikarus` comes first in `PATH`. Run `slop install --rollback .local/bin/ikarus` to undo a new link.

Use `task home:install` only for an approved full installation. It checks the render and then does the same as `ikarus install --all`. Review the [permissions](permissions.md) and [bot definitions](orca.md#bots) separately.

After editing `bots.toml`, refresh all local bot profiles. Every profile records the hash of the whole roster. Run `ikarus install --diff` and review each changed `.orca/bots/<folder>/.slop/bot.json`. To refresh just these files, pass their paths to the preview and then to `ikarus install`. Check the registered name and host against the roster. A [settings change in Orca](orca.md#switch-a-bot-or-restore-its-defaults) needs no refresh. A stale roster, a changed identity or an edited profile blocks bot access to 1Password.

Repeat the preview and run `ikarus install drift` and `ikarus doctor`. Preserve existing edits, backups and private files. Review any adoption request against the live content. Stop on unsafe paths or changed ownership. Use `ikarus install --rollback <managed-path>` only after confirming the prior content and the replacement target. Never print live settings or saved approvals.

Use `ikarus install clean` to preview retired files. Apply only an approved cleanup with `ikarus install clean --apply`. Changed, linked or referenced wrappers need separate review. Leave running sessions on their pinned releases.

## Refresh a copied private overlay

Use a trusted local Git checkout with the complete private overlay under `slop/`, including `bots.toml` and the jobs it names. Use a reviewed full commit ID. A linked checkout stays under Git control and cannot use this command.

```sh
ikarus render --overlay /path/to/private-checkout --revision <full-commit-id>
```

The command reads committed data only, checks and renders it privately, then switches `~/.config/ikarus/overlay` and records the commit in `overlay.source` beside it. It accepts regular Markdown, JSON and TOML files without execute bits, up to 1,024 files and 16 MiB in total. It leaves public output and installed profiles alone. Review `ikarus install --diff` outside the checkout before installing. If the roster changed, refresh profiles as above.

Run `ikarus render --rollback` to swap back to the prior copy and revision. Repeating the same refresh keeps that backup. Each new switch saves the previous files in a private `overlay-backup-*` directory. The `overlay.previous` file identifies the latest backup and checksums. If either copy changed, save your edits separately and restore the expected files before retrying. After interruption, check both copies and their revision markers before any further changes. After rollback, preview and install again if you applied the newer files.

### When a worker still uses an older version

An ordinary restart of a worker runs the stored version that started it. That version reads today's overlay (the private settings). If it cannot read the overlay, the worker cannot restart this way. Before `ikarus render --overlay` and `ikarus render --rollback` write anything, they check each stored version that a worker on this host still uses. They ask if it can read the new overlay and still finds the planets of its workers. If a version can read the live overlay but not the new one, the command stops and changes nothing. It names the version, its workers and the file. For `bots.toml`, it also names the line. Fix the overlay, or restart those workers with `--redispatch --upgrade`, and run the command again.

A version that already cannot read the live overlay stops nothing. The output names that version, the reason and its workers. When a version has more than three workers, the output gives their number and three names. The same applies when a stored version is gone, has changed or cannot answer. A worker whose folder is gone counts as finished, so the check skips it.

`ikarus install` never stops for this reason. A restart reads the live overlay directly, also when it is a linked checkout, so an install takes no restart away. `ikarus install` only tells you which versions already cannot read the overlay, for example after a linked checkout moved. `ikarus install --diff` and `ikarus install --rollback` do not ask. In versions up to 1.2.0, a skill name in `bots.toml` that the version does not know stops a worker from restarting. Later versions restart the worker. An install still refuses such a name.

## macOS job logs

Before enabling or updating generated jobs such as `slop-meter`, `slop-weekly` and `slop-glean`, check that `~/Library/Logs` is a real directory you own and can write to. Other users must not be able to change its contents. Prepare two regular files per job, for example `slop-weekly.out` for output and `slop-weekly.err` for errors. Only your account should be able to read or write them. Stop if a path uses a link or has unexpected ownership or permissions.

`ikarus node units --check` compares the job definitions. Activation does not validate the log destinations. Check both files after the first run.

## Optional weekly sessions

On macOS, check the [job logs](#macos-job-logs) before setup or updates. Use `ikarus node schedule weekly` for updates or `ikarus node schedule glean` for a recap. These commands can start workers. Each requires an owner-only file in `~/.config/slopmeister/` named `weekly.json` or `glean.json`. Use absolute directories and a declared planet.

```json
{"checkout":"/Users/demo/dev/ikarus","repository":"/Users/demo/dev/shop","plot":"example-app"}
```

Without its file the job ends with an error that names the file. To pause it, create a matching `weekly-paused` or `glean-paused` marker under `~/.config/ikarus/` or `~/.config/slopmeister/`. Check managed services with `ikarus node units --check`. Review [weekly sessions](weekly-sessions.md) before enabling a schedule.
