# Releases

## Try a fix before release

Merge a reviewed fix, update local `main`, then run this command in an operator terminal at the root of a trusted checkout on an Apple silicon Mac. Set `HOST` to the SSH alias of the paired x86-64 Linux host in `~/.ssh/slopmeister-remote.conf`. Use a single explicit `Host` with 1 to 32 lowercase letters, digits or hyphens, starting with a letter or digit. The install and release check use the same file. To test a reviewed pull request before merging, replace `main` with its number.

```sh
bash .github/scripts/release.sh --try main "$HOST"
```

Both hosts need Rust, OpenSSH and an installed version that contains the [trial key](#the-trial-key). For an older version follow step 6 there. Keep the existing current and previous links on an installed host. The Mac needs GitHub CLI for pull requests, a verified SSH host key, batch SSH access and the 1Password desktop CLI. Local main works without fetching from GitHub when dependencies are cached.

Confirm the exact commit before building. Build scripts execute on both hosts as your account. Only use code you trust, including dependencies. Never use an unreviewed fork. The command builds the same archive on both hosts in parallel, brings the Linux binary back to the Mac and shows both hashes. Type `sign` to approve them. The Mac uses `op run` with a short-lived SSH agent and the [trial key](#the-trial-key), never the release key. No private key file or signing token goes to Linux. Both updaters verify the signature before running the version check and changing the link.

### Approve a worker trial by phone

Use a launched Mac worker with a confirmed identity and a pinned `op` that supports [required Home Assistant approval](1password-access.md#tier-two). The operator must first [create the trial key](#the-trial-key) and confirm that the Business vault is in tier two.

From a trusted checkout containing the reviewed GitHub main commit, set `REVISION` to its full 40-character lowercase hash and `HOST` to the paired SSH alias. Check the commit before running the command. The builds run as your user **before** the phone question.

```sh
bash .github/scripts/release.sh --try "$REVISION" "$HOST"
```

The worker checks GitHub main before building and again before asking for approval. It prints both SHA-256 hashes. Check the full commit in the phone question and both targets and hashes in the command. Approve only that trial. The Mac checks the hashes again and loads the key into a temporary SSH agent for 30 seconds. Denial, a missing answer or an unreachable phone service stops signing. There is no desktop fallback for this command. A bot without a launched worker cannot use this route.

### The trial key

Trials and releases have different keys. `ikarus update --signed` checks a release only with [`release.pub`](../crates/slop-setup/src/update/release.pub) and a trial only with [`trial.pub`](../crates/slop-setup/src/update/trial.pub). Neither key can sign for the other purpose. While `trial.pub` is empty, every trial is refused and releases work as usual.

The owner creates the trial key once, in their own terminal on the Mac. The private key stays in 1Password.

1. Open a new Terminal window outside Orca, in a checkout of this repository. Clear settings that can print a secret or select another account. Never read the `private key` field and never add `--reveal` or `--format json` to a command that creates or gets an item.

   ```sh
   unset OP_SERVICE_ACCOUNT_TOKEN OP_CONNECT_HOST OP_CONNECT_TOKEN OP_ACCOUNT OP_FORMAT OP_DEBUG
   op --version
   op item list --vault Business --include-archive | grep -F slop-
   ```

   Expect version 2.30.3 or later and no `slop-trial-signing`. If it exists from your own interrupted run, go on with step 3. Otherwise stop. With several accounts, set `OP_ACCOUNT` to the one that holds the Business vault.
2. Create the key. The default type is Ed25519. Expect `created`.

   ```sh
   op item create --category ssh --title slop-trial-signing --vault Business > /dev/null && echo created
   ```

3. Save the public half. Expect one line that starts with `ssh-ed25519` and a fingerprint that ends with `(ED25519)`.

   ```sh
   op read "op://Business/slop-trial-signing/public key" | awk '{print $1, $2}' > crates/slop-setup/src/update/trial.pub
   cat crates/slop-setup/src/update/trial.pub
   ssh-keygen -lf crates/slop-setup/src/update/trial.pub
   ```

   To undo steps 2 and 3, run `git restore crates/slop-setup/src/update/trial.pub` and delete the new item in the 1Password app.

4. Check that the release key is safe in its own vault. Both lines must show the same fingerprint. If not, stop.

   ```sh
   ssh-keygen -lf crates/slop-setup/src/update/release.pub
   op read "op://slop-signing/slop-release-signing/public key" | ssh-keygen -lf -
   ```

5. Remove every copy of the release key from `Business` before any trial, because the trial route could read it and sign a release. An archived copy counts too, because its ID still opens it.

   ```sh
   op item list --vault Business --include-archive | grep -F slop-
   ```

   Go on when it lists `slop-trial-signing` and no `slop-release-signing`. Otherwise delete each `slop-release-signing` in the 1Password app, also from the Archive, and run the command again. A deleted item stays in Recently Deleted for 30 days, where you can restore it or choose **Destroy permanently**.

   A copy that was there may have been read before. Decide now, before step 6, if the release key needs a replacement.
6. Merge `trial.pub` in a normal pull request. Install that commit on both hosts as an [attested `main` build](#trust-choices) or a release, and compare `readlink ~/.local/share/slop/current` with its digest. A trial cannot be this first install, because the installed version makes the check. A host on 1.0.0 first [installs the 1.1.0 release file by hand](#install-or-update-from-a-release), because its own updater cannot read signed files and takes `main` builds only on Linux.
7. Run one trial through a [worker](#approve-a-worker-trial-by-phone). The phone question must name `slop-trial-signing`. `this build has no key for trials`, or `signature refused` on a version from before the split, means that step 6 is missing on that host.

The installed version decides what a host accepts.

| Installed version | Release | New trial | Trial from before the split |
|---|---|---|---|
| 1.1.0, before the split | Accepted | Refused | Accepted |
| After the split, with the trial key | Accepted | Accepted | Refused |

`slop update --rollback` works in both directions, because it checks the saved digest and no signature. After a rollback to a version from before the split, the first row applies again.

An installed trial becomes the updater of that host and brings its own keys. The separate key protects releases and every host that has not run a hostile trial. Install only trials of code you trust.

### Check or undo the install

Each host keeps the immediately preceding binary. Check `readlink ~/.local/share/slop/current` against the reported digest on each host. If interrupted, inspect both links first. Run `slop update --rollback` once on each host that switched. A second rollback selects the other binary again. The two hosts switch separately.

Update and rollback refresh the release digest and delivered skill links of existing installed bot folders whose roster matches their install records, running the newly selected binary to sync skills while leaving notes, memory, own skills and unreviewed roster edits untouched. If a bot's skills cannot be refreshed (for example because its folder is unsafe), the update still completes and refreshes the other bots. It names each affected folder with the reason and prints a repair command that works from any folder. Bot commands through the installed links pick up the change on the next call. The roster and permissions stay unchanged. If a profile refresh fails, the new binary is already selected. Inspect `slop install --diff` and follow [home installation](home-install.md) before using the affected bots. A roster edit requires a separate profile refresh.

New workers use the selected binary. Running workers keep their pins. After installation or rollback, run `slop worker status --json` on each host. For each worker that needs the change, save its next step in the workspace notes and [restart from those notes](launcher-recovery.md#switch-the-worker-build) with `--redispatch --upgrade`. Check that its `release` matches the selected digest before resuming work. Leave other workers running.

### Trust choices

- For an attested `main` build, set `update.revision` to the exact `main` commit SHA and `update.run` to its Actions run ID in `config.toml` in your [settings folder](home-install.md#the-settings-folder), omit `update.pr`, and run `slop update --to "$sha256"`. Candidates stay downloadable for 7 days. For an attested PR merge, add `update.pr` and follow the [CI drill](testing-rust.md#hotfix-drill-before-switching-workstations) on either platform.
- For a signed binary, keep `FILE.sig` beside `FILE` and run `slop update --signed FILE --revision COMMIT`. Supply the full lowercase commit SHA. Add `--trial` only for a local trial. OpenSSH verifies the bytes with the embedded [release key](../crates/slop-setup/src/update/release.pub) or [trial key](#the-trial-key) in namespace `slop-<trial or release>-<target>-<commit>`. Check the chosen revision yourself. A valid older signature still works. Linux trials use the native GNU target and releases use musl.
- For unsigned development in a trusted checkout, use `slop update --local . --allow-unsigned` outside worker terminals. Approve the desktop dialog on macOS or Linux with Zenity. Cancel to leave the binary unchanged. This runs local build scripts. A failed verification never falls back to this route.

### Timing the loop

On 20 December the [previous PR run](https://github.com/Ellebam/ikarus/actions/runs/50638312431) took 569 seconds from queue to the end of its Linux install check. A separate Mac build took 30 seconds from a clean target, or 4 seconds for a warm unsigned edit and switch.

In an isolated two-host drill with a disposable signing key, the Mac built in 25 seconds. Both binaries were on the Mac at 28 seconds, signed at 29, installed on Linux at 35 and on both at 39. Both rollbacks finished at 42 seconds. This excludes review, desktop approval and the later live starts. A second drill using the dedicated SSH route during the workspace tests took 76 seconds to install and another 4 to restore. The two comparisons with CI are about 14.6× and 7.5×. Neither measures an identical start and finish on the old and new paths. The drill kept verification and avoided reusing build output across PRs. Time the attended command through both digest checks for a full result.

## Install or update from a release

From version 2.0.0 on, the [one-line installer](../README.md#install) needs no checkout, compiler or administrator rights. You trust the script you download from GitHub. It carries the public release key and the exact tag and commit. It checks the SHA-256 checksum and SSH signature of the archive for your computer and that commit before unpacking the program. A saved script always installs its own version. Download the latest script again to update.

Each `.tar.gz` contains `ikarus`, `LICENSE` and `README.md`. The installer links both `~/.local/bin/ikarus` and `~/.local/bin/slop` to the active release. On later runs it uses the signed update below, so you can still roll back.

### Install a single file by hand

Each release from 1.1.0 on has ready files for Apple silicon Macs and x86-64 Linux. You need `git`, `curl` and `ssh-keygen` (package `openssh-client`, on Fedora `openssh-clients`), but no compiler. Download the file for your system and check its signature. The last line must start with `Good "slop-release-`. If it says `A check failed`, first look above it for `command not found` and install that program. Otherwise stop there. The commands below then install nothing. The signature proves that the release key signed the file. [What the signature proves](#what-the-signature-proves) explains this and shows a second check for files that GitHub built.

```sh
version=1.2.0
case $(uname -sm) in
    'Darwin arm64') file=ikarus-aarch64-apple-darwin ;;
    'Linux x86_64') file=ikarus-x86_64-unknown-linux-musl ;;
    *) file= && echo 'There is no ready file for this system. Stop here.' ;;
esac
# Only the files of 1.1.0 have the first name of the program.
[ "$version" != 1.1.0 ] || file=slop-${file#ikarus-}
repo=Ellebam/ikarus
from=https://github.com/$repo/releases/download/v$version
dir=$(mktemp -d) && cd "$dir" &&
    curl -fL --fail-early --remote-name-all "$from/$file" "$from/$file.sig" \
        "https://raw.githubusercontent.com/$repo/main/crates/slop-setup/src/update/release.pub" &&
    commit=$(git ls-remote "https://github.com/$repo.git" "refs/tags/v$version" "refs/tags/v$version^{}" | tail -1 | cut -f1) &&
    printf 'slop %s\n' "$(cat release.pub)" > signers &&
    ssh-keygen -Y verify -f signers -I slop -n "slop-release-${file#*-}-$commit" -s "$file.sig" < "$file" ||
    { echo 'A check failed. Stop here.'; file=; false; }
```

**Update.** Use this if `~/.local/share/slop/current` and `~/.local/bin/slop` exist. Continue in the same terminal. The new file installs itself beside your current version and keeps that version for the way back. This also works from 1.0.0, whose own `slop update` cannot read signed files.

```sh
chmod 755 "$file" &&
    "./$file" update --signed "$file" --revision "$commit" &&
    slop --version
```

After you update, `ikarus` runs the same program with the same rules. `slop` keeps working. Any other program at `~/.local/bin/ikarus` stays untouched, so only `slop` starts this program. When an older installed version runs `slop update --signed` or `slop update --to` itself, run `slop install .local/bin/ikarus` afterwards.

**First install.** Continue in the same terminal. To install your own build instead, for example on ARM Linux, run `cargo build --locked --release -p slop` in your clone, then `file=$PWD/target/release/slop` and only the commands below. If it stops before the end, run the same commands again. If you copied an older `slop` to `~/.local/bin` yourself, first run `mv -n ~/.local/bin/slop ~/.local/bin/slop.old`.

```sh
digest=$({ sha256sum "$file" 2>/dev/null || shasum -a 256 "$file"; } | cut -d' ' -f1)
[ -n "$digest" ] && (umask 077; mkdir -p ~/.local/bin ~/.local/share/slop/releases/"$digest") &&
    install -m 755 "$file" ~/.local/share/slop/releases/"$digest"/slop &&
    { [ "$(readlink ~/.local/share/slop/current)" = "releases/$digest" ] ||
        ln -sn "releases/$digest" ~/.local/share/slop/current; } &&
    { [ "$(readlink ~/.local/bin/slop)" = ../share/slop/current/slop ] ||
        ln -s ../share/slop/current/slop ~/.local/bin/slop; } &&
    { [ -e ~/.local/bin/ikarus ] || ln -s ../share/slop/current/slop ~/.local/bin/ikarus; } &&
    ~/.local/bin/slop --version
```

These commands keep another program at `~/.local/bin/ikarus` without a message. Run `readlink ~/.local/bin/ikarus` to check. If it does not print `../share/slop/current/slop`, use `slop`, or move that program away and run `~/.local/bin/slop install .local/bin/ikarus`.

Put `~/.local/bin` first on `PATH`. This does it for this terminal and for each new Bash terminal. With Zsh, use `~/.zshrc`.

```sh
export PATH="$HOME/.local/bin:$PATH"
grep -qs 'HOME/.local/bin:' ~/.bashrc || echo 'export PATH="$HOME/.local/bin:$PATH"' >> ~/.bashrc
```

For a first look, go back to your clone now and continue with `ikarus render` in [Try it](../README.md#try-it). Your agent offers the home files later.

**Home files.** Do this after an update, or after a first install without an agent. Start in the folder of the new version, because elsewhere the preview can miss files. The last command only shows the changes. Then run `./slop install` with the files you want. [Home install](home-install.md) explains the choices. A clone that is newer than your program can show other changes there, so compare from this folder.

```sh
cd ~/.local/share/slop/current
./slop install --diff
```

**Go back.** Run `slop update --rollback`. It selects the version you had before. Running it again returns to the new one. If you return to a version that does not recognize `ikarus`, going back removes the `~/.local/bin/ikarus` link because the older rules only cover `slop`. Back on the new version, `slop install` restores the link. Right after a first install there is no earlier version. To return to a program you moved to `slop.old`, run this instead.

```sh
mv ~/.local/bin/slop.old ~/.local/bin/slop &&
    rm ~/.local/share/slop/current
```

## Upgrading to 1.2.0

In version 1.2.0, agents need fewer approvals to start work, workers can move to another managing bot, and you can resume interrupted commands.

### New for you

- The program is now called Ikarus and its command is `ikarus`. Your scripts that call `slop` keep working.
- Agents ask about a plan only when you have a real choice to make, and they can install and test deploy their own task without asking. Production, releases, secrets, and deleting the work of others still require your order.
- Another bot can take over a running worker, even when the first bot's computer is gone.
- When a worker stops, Ikarus tells it about unread mail and notes that are too long.
- `ikarus ci watch` wakes a bot for GitHub updates even without the Orca GitHub app.
- On Linux, full test runs wait in a queue so they do not slow each other down, and wait time does not count against their time limit.
- Change reviews first test the running program. Each pull request gets at most two plan checks, two change reviews, and two final reviews, and you can allow one more. Security reviews have no limit.
- You now have 30 minutes instead of 10 to approve a secret request on your phone.
- In the Star Map, the live picture of your agents, you can swipe between questions and screenshots, follow one agent, and replay its last 30 seconds.
- The Star Map now shows three rings. Your own things (you, the Vault, and your computers) are in the middle, then come the planets, and outside are services such as Claude and GitHub. It can also show the load of each computer, the jobs of your own CI runner, and events from GitHub after you [set them up](https://github.com/Ellebam/ikarus/blob/v1.2.0/docs/ikarus-live-data.md#settings-of-the-collector). Anything without fresh data says unknown.
- TestFlight feedback now includes its screenshots, build, and tester.
- The weekly recap can now test one fix a week for a problem that came back. It runs a small made-up task 8 times with the old instruction text and 8 times with the new one. If the new text is clearly better, you get one question on your decision board. Ikarus changes the file only after your yes from a confirmed phone or computer, and it checks the result again a week later. The [guide](https://github.com/Ellebam/ikarus/blob/v1.2.0/docs/weekly-sessions.md#one-tested-improvement-a-week) shows how it decides.
- OpenCode workers stay experimental. One small task with a real model provider worked. In a real Orca tab with a stand-in provider, a worker opened with its rules and could not push where shipping is not allowed. On a busy computer the start text can stay unsent in the input field. Then press Enter in the tab once and run the launch again with `--confirm`.

### New names

| New name | Old name |
| --- | --- |
| Ikarus | Slopmeister |
| Planet, the settings of one project | Plot |
| Autopilot, the permission that lets a bot decide routine questions for you, `[autopilot]` in `plot.toml` | Hypergrowth, `[hypergrowth]` |
| Star Map, the live page of your agents, which still shows Ikarus as its title | Ikarus |

Nine skills (instructions your agent loads by name) have new names.

| New skill name | Old skill name |
| --- | --- |
| `flight-plan` | `sow` |
| `launch-agent` | `plot-session` |
| `dock` | `harvest` |
| `probe` | `ripe` |
| `starlog` | `glean` |
| `recalibrate` | `groom` |
| `filter` | `rinse` |
| `offload` | `prune` |
| `hologram` | `bloom` |

Old skill names and `[hypergrowth]` keep working. Use only one name in each place. Ikarus refuses a `plot.toml` with both tables. It also refuses two private folders for one skill, such as `skills/dock/` and `skills/harvest/`. Update all computers before you use the new names in `plot.toml` or the bot list (`bots.toml`). Version 1.1.0 refuses them there.

Guides call the settings folder `~/.config/ikarus`. Your existing `~/.config/slop` keeps working. Use only one of the two. As soon as `~/.config/ikarus` exists, Ikarus ignores `~/.config/slop`. Version 1.1.0 reads only `~/.config/slop`. Leave `~/.config/slopmeister` as it is.

### Fixed

- If a launch, upgrade, or removal stops partway through, run the same command again. Ikarus continues, starts over, or tells you which command you need.
- A lost reply no longer hides whether a message arrived.
- The final test run now compares against the server branches from your last `git fetch` instead of old local branches.
- Ikarus no longer reports a running CI retry as failed.
- Stopping a review also ends its reviewer and removes that reviewer's copy of your code.
- Review findings stay readable, and Ikarus hides only the private part.
- The agent browser no longer saves a second copy of each download on disk when no other session uses the same browser profile. A browser that an earlier version started still saves second copies until its last session closes, so close every open browser session once after the update with `ikarus browser close <state>`, where `<state>` is the state path of the session. Closing deletes the downloads and screenshots of that session, so copy the files you still need first. Run the command in the folder that the file `owner.json` inside `<state>` names as `worktree`. The easiest way is to ask the agent that opened the browser to run the command there. That agent got `<state>` from `ikarus browser start`.
- Workspace removal now stops when it finds edits hidden from Git or an unfinished merge or rebase.
- Starting an `agy` worker no longer fails while `agy` checks for its own update.
- After you switch your Claude account, your bot restarts stopped agents from their notes. Without a bot, run `ikarus account status` and restart each agent that shows `needs-redispatch` with `--redispatch --upgrade`.
- You can now change the push branch of a repository that you added to a session.
- `ikarus doctor` now shows how to install each missing tool, and setup on a new Linux computer needs less guessing.
- Large Grove pages now open on slow connections, and the Star Map no longer marks all agents on a computer as out of date when one reading fails.

### What you must do

1. Updating now deletes old versions that no workspace uses. If any of your scripts calls an old version, copy that version to another folder before you update.
2. If you approve secret requests through Home Assistant, update your service before you update Ikarus. Your service must keep a question open for the time in `seconds` and take it back when `withdraw` is `true`, as the [access guide](https://github.com/Ellebam/ikarus/blob/v1.2.0/docs/1password-access.md#home-assistant-route) describes. Without this change, a question still ends after 10 minutes while the command waits for up to 30. Give your own scripts that call `op tier-two` more than 30 minutes.
3. If you use the Star Map with more than one machine, complete this step first on the machine that serves it. Update Orca on each computer because the Star Map and the mail between agents use newer Orca commands. Then [download and check the file](https://github.com/Ellebam/ikarus/blob/v1.2.0/docs/releases.md#install-or-update-from-a-release) and update as the guide shows.
4. Run `cd ~/.local/share/slop/current` and then `ikarus install --diff`. Review the changes and [install](https://github.com/Ellebam/ikarus/blob/v1.2.0/docs/home-install.md) the ones you want. `agy` workers do not start without the new entry in `~/.gemini/config/hooks.json`. Ikarus refuses that file as a single choice. Only `ikarus install` without file names adds the entry. That command skips all changes that `ikarus install --diff` marks with `review` or `preserve`, because you edited those files. To apply the `review` changes, run `ikarus install` with `--adopt` and the value that `ikarus install --diff` shows. If you want to approve every plan, say so in your project rules.
5. Start fresh sessions because running workers keep their old version until you [restart them](https://github.com/Ellebam/ikarus/blob/v1.2.0/docs/launcher-recovery.md#switch-the-worker-build). Use each session name only once on a computer, even across projects. Ikarus refuses a second session with the same name while the first workspace exists. A session that 1.1.0 started keeps its old rules and skill names, even after you restart it with `--redispatch --upgrade`. After that restart, run `ikarus launch <repo> <plot> <name> --reload` to load the new ones, for a session without a repository `ikarus launch <plot> <name> --directory --reload`, and tell the session to [read its rules again](https://github.com/Ellebam/ikarus/blob/v1.2.0/docs/launcher-recovery.md#reload-rules).
6. If you installed the weekly jobs without setting them up, they now fail. Create `weekly-paused` and `glean-paused` in `~/.config/slopmeister/` to switch them off.
7. If you choose your Claude account with `CLAUDE_CONFIG_DIR`, check which account is active in Orca because that account now comes first.
8. If your own scripts read results from Ikarus, check these changes. `ikarus ci rerun` exits with 3 while the run continues. `ikarus review run` can exit with 0 and `"started": false`. `ikarus meter census` exits with 1 when it cannot read a log. `asc-read` puts linked records under `related` and accepts a `--limit` of at most 50. `ikarus launch` with `--issue` or `--note` refuses piped text, so add `< /dev/null` in scripts. `ikarus node gc` exits with an error when it cannot tell which versions are in use.
9. If you start workers with OpenCode, name the model with `--model <provider/model>` or set it in your worker settings. Update OpenCode when Ikarus says that it does not know `--standalone`. Update Ikarus on every computer before you start OpenCode workers there with `--host`. If 1.1.0 started an OpenCode session without a model, restart it with `--redispatch --upgrade --repin --tool opencode --model <provider/model>`.
10. If you use the weekly recap, it now also runs these tests with your Claude Code login. One test stops at about 1,500,000 tokens or 20 minutes. To switch the tests off, put `{"enabled": false}` into a file named `improve.json` in the settings folder that you use now, `~/.config/slop` or `~/.config/ikarus`. Do not create `~/.config/ikarus` only for this file, because Ikarus would then ignore `~/.config/slop`.

To go back to 1.1.0, first finish any workers that you started or restarted with 1.2.0 because 1.1.0 may not restart them. Change any [new names](https://github.com/Ellebam/ikarus/blob/v1.2.0/docs/releases.md#new-names) in `plot.toml` or the bot list, and any renamed settings folder, back to the old names. Run `ikarus update --rollback`. Then remove the entry `slopmeister-turn-end` from `~/.gemini/config/hooks.json` and the table `[orders]` from `~/.config/slop/spine.toml` if you have them. Rolling back does not restore your rules and settings in the home folder, so do step 4 again with `slop` instead of `ikarus`, the only command that 1.1.0 knows, and install the old ones you want.

### Where these files come from

GitHub built and tested the Mac file and the Linux file from the source of Ikarus 1.2.0. After that, the owner approved the signature on GitHub, and a separate job on GitHub signed both files with the release key. You can check three things after you download a file.

- Check the signature with the [guide](https://github.com/Ellebam/ikarus/blob/v1.2.0/docs/releases.md#install-or-update-from-a-release). This proves that the release key signed this exact file for this exact commit.
- Check where the build ran with `gh attestation verify FILE --repo Ellebam/ikarus`. You need the GitHub CLI and a GitHub login in it. Replace `FILE` with the file you downloaded. This shows that a workflow of this repository on GitHub made this file.
- Check the SHA-256 by comparing the file with `checksums` on the [release page](https://github.com/Ellebam/ikarus/releases/tag/v1.2.0). This finds a damaged download, but it does not prove who made the file.

### Known problems

GitHub lists some of these issues as closed, but these limits still remain in this version.

- `ikarus update --signed` with `--trial` refuses signed test builds because this version has no key for them yet ([#249](https://github.com/Ellebam/ikarus/issues/249)).
- Ikarus can still report a healthy worker as stuck when its command only waits for more than 20 minutes ([#324](https://github.com/Ellebam/ikarus/issues/324)).
- If your project has its own `AGENTS.md` or `CLAUDE.md` and `main` changes that file, a running workspace cannot take in the new `main`. Start a new workspace instead ([#289](https://github.com/Ellebam/ikarus/issues/289)).
- If the gate setup command leaves a process running, that process can still change files after the gate checks them ([#367](https://github.com/Ellebam/ikarus/issues/367)).
- The Star Map includes the fixes for slow pages and wrong counts, but nobody has tried its page on a real phone yet ([#340](https://github.com/Ellebam/ikarus/issues/340)). The old collector `host/ikarus/collect.mjs` shows no agent as working, so use `ikarus collect` instead.
- `ikarus spine-timing --since` can leave out a task that started before the time you give, so ask for an earlier time. It ends with `Session history incomplete` when it cannot read a session file ([#373](https://github.com/Ellebam/ikarus/issues/373)).

## Upgrading to 1.1.0

You can now install Slopmeister from ready, signed files on macOS and Linux, without building it first.

### New for you

- **Signed files.** `slop update --signed` checks who made a file before it switches to it.
- **Know your build.** `slop --version` also shows the commit it was built from.
- **Change a worker's tool or model.** `slop launch --redispatch --repin` keeps its branch and notes.
- **More for Antigravity.** `agy` workers can use the service actions of their plot.
- **Newer Claude model.** Claude workers and reviews use Opus 5.6 by default. Sessions that already run keep their model.
- **Freer bots.** A bot keeps its 1Password access when you change its tool or model in Orca.
- **Reviews advise, tests decide.** Failed tests and open security problems stop a delivery. A review opinion does not.

### Fixed

- In a very large repository with its full history, the final test run and the review start without copying that history. Before, they could stop there.
- A launch in a repository with very many files no longer stops with only `cannot run command`.
- A launch that fails at its last step keeps your workspace and files.
- A refused launch on another machine tells you the reason.
- A stray file such as `.DS_Store` no longer blocks your slots, and a busy port no longer stops the search for a free slot.
- A failed test run names the failed tasks and keeps their output, unless it is larger than 1 MiB.
- Long sessions with very large entries can be restarted again.
- A worker that waits for you is reported as stuck less often.
- `slop deliver --push-only` works in a fork that fetches from one address and pushes to another.
- On Linux, an `agy` settings file that only your own group can write no longer stops `agy`. When a review refuses that file, it names the path, the mode and the command that repairs it.
- A worker in a prepared slot restarts also after you change the setup command.
- The gate works in a workspace with a slot when the repository ignores `.slot.env`.
- The agent browser starts on Linux machines without a screen.

### What you must do

1. Coming from 1.0.0, run the new file once by hand. Its own `slop update` cannot read signed files. [Download and check the file](https://github.com/Ellebam/slop-meister/blob/v1.1.0/docs/releases.md#install-or-update-from-a-release) first, then continue in the same terminal.

   ```sh
   chmod 755 "$file" &&
       "./$file" update --signed "$file" --revision "$commit"
   ```

   To go back to the version you had before, run `slop update --rollback`. If `~/.local/share/slop/current` does not exist on your machine, use the first install from the guide instead.
2. Run `cd ~/.local/share/slop/current` and then `./slop install --diff`. Review the changes and [install](https://github.com/Ellebam/slop-meister/blob/v1.1.0/docs/home-install.md) the ones you want.
3. Decide if agents may run commands without asking you. Workers do this by default since 1.0.0. Now proof sessions, dispatchers and reviews do it too. If you want risky commands checked first, put `permissions.mode = "ask-first"` at the top of `~/.config/slop/config.toml`. An automatic reviewer then decides, and some commands wait for you. `agy` workers then refuse to start.
4. Start fresh sessions. Running workers keep their old version until you [restart them](https://github.com/Ellebam/slop-meister/blob/v1.1.0/docs/launcher-recovery.md#switch-the-worker-build).
5. If you build from source, add `--allow-unsigned` to `slop update --local` and confirm the window that opens.

### Known problems

- Test builds and releases are signed with the same key. Slopmeister tells them apart only by a label in the signature. A separate key for test builds is planned ([#249](https://github.com/Ellebam/slop-meister/issues/249)).
- Ikarus Live can be slow or freeze on a phone ([#251](https://github.com/Ellebam/slop-meister/issues/251)) and can show wrong agent counts ([#215](https://github.com/Ellebam/slop-meister/issues/215)).
- A busy worker can still be reported as stuck, for example during a long test, a review or a wait for a build ([#324](https://github.com/Ellebam/slop-meister/issues/324)).
- The final test run compares with your local `main`. Update that branch first, or the run can take far too long ([#351](https://github.com/Ellebam/slop-meister/issues/351)).
- The setup command of the gate can change files after they were checked. This happens only if it does so on purpose or leaves a process running ([#367](https://github.com/Ellebam/slop-meister/issues/367)).
- A review can hide a whole finding when part of it looks private ([#350](https://github.com/Ellebam/slop-meister/issues/350)).
- In a repository with its own `AGENTS.md` or `CLAUDE.md`, a new workspace counts as changed, which can block an update from `main` ([#289](https://github.com/Ellebam/slop-meister/issues/289)).
- Do not delete old versions by hand. A worker that still uses one can then be neither restarted nor removed ([#327](https://github.com/Ellebam/slop-meister/issues/327)).
- You cannot change the push branch of a companion repository that is already in a session, although the guide says so. The command refuses and changes nothing. Set the branch when you add the repository ([#372](https://github.com/Ellebam/slop-meister/issues/372)).
- `slop spine-timing` can leave out finished sessions and does not say so ([#373](https://github.com/Ellebam/slop-meister/issues/373)).
- Starting an `agy` worker can report `multiple client processes` although the session runs. This happens on macOS and Linux while `agy` checks for its own updates. Do not start a second worker. Look at the open session and run the command with `--confirm` that Slopmeister prints ([#405](https://github.com/Ellebam/slop-meister/issues/405)).

## Upgrading to 1.0.0

Slopmeister is now one program, `slop`, and no longer needs Python.

### New for you

- **One program.** `slop` replaces `bin/slopmeister` and `task tools`.
- **A look before an install.** `slop install --diff` shows what will change in your home folder. `slop install --rollback` takes a change back.
- **Bots during setup.** Say "onboard me" and your agent asks which bots you want and sets them up.
- **Bots can look things up.** With your permission, bots in Claude, Codex, `agy` and OpenCode can use [1Password](https://github.com/Ellebam/slop-meister/blob/v1.0.0/docs/1password-access.md) with hidden output and read from [Jira and Confluence](https://github.com/Ellebam/slop-meister/blob/v1.0.0/docs/service-actions.md). Both start switched off.
- **Shorter rules.** Agents read less text before they start.
- **Faster end of a task.** The last review runs at the same time as the automatic checks.

### Fixed

- On newer macOS versions, starting an agent no longer stops because a check program had already ended.

### What you must do

This version has no ready files. If you can, install the [newest release](https://github.com/Ellebam/slop-meister/releases/latest) instead. For exactly this version, do this.

1. Check out `v1.0.0` and run `cargo build --locked --release -p slop`. `target/release/slop --version` must print `slop 1.0.0`.
2. If `~/.local/share/slop/current` or `~/.local/bin/slop` already exists, stop and look at that installation first. Otherwise copy the program to `~/.local/share/slop/releases/<digest>/slop` with mode `0755`. `<digest>` is its SHA-256 in lowercase.
3. In `~/.local/share/slop`, link `current` to `releases/<digest>`. Link `~/.local/bin/slop` to `../share/slop/current/slop` and put `~/.local/bin` first on `PATH`.
4. Run `slop render` and `slop install --diff` in the checkout. [Install](https://github.com/Ellebam/slop-meister/blob/v1.0.0/docs/home-install.md) what you want, then run `slop doctor`. `slop install clean` shows old files that are no longer needed.
5. Decide if agents may run commands without asking you. In this version workers do this by default, although its guides still say that they ask first. If you want risky commands checked first, put `permissions.mode = "ask-first"` at the top of `~/.config/slop/config.toml`. An automatic reviewer then decides, and some commands wait for you. `agy` workers then refuse to start.
6. Start fresh sessions. Running ones keep their old version.
7. If you run the decision board, Grove or Ikarus, save your data and settings first. Then follow the [host guide](https://github.com/Ellebam/slop-meister/blob/v1.0.0/host/README.md) and test each service before you use it again.

### Known problems

- `slop update` of this version cannot read the signed files of later releases. The [notes of 1.1.0](https://github.com/Ellebam/slop-meister/releases/tag/v1.1.0) show the one step by hand.

## Upgrading to 0.17.0

This release focuses on macOS setup and upgrade fixes across home install, doctor checks, Codex plugin hooks, bot names and worker launches.

Named install groups replace the long entry list in [home install](https://github.com/Ellebam/slop-meister/blob/v0.17.0/docs/home-install.md). Run `task home:install -- core policy bots` for the common setup, and add `services` or `orca` when you use them. Repeat installs skip unchanged files without creating new backups, custom bots without job files stay untouched, and macOS `launchd` reloads wait for the old service to exit before calling `bootstrap`. Run `claude` once during fresh setup to finish its first-time prompts.

`bin/slopmeister workstation doctor` reads its tool list from `src/workstation-tools.toml`, separates optional tools from required ones, and reports dedicated `session-permissions` and `context-meter` rows. When a Codex plugin that you approved before changes, Slopmeister now approves its changed and new hooks again during `task home:install`, at Codex launches and in `host-meter`. Harmful code in an update to such a plugin would run without your review. Plugins you never approved and hooks you turned off stay untouched. See [Codex plugin hook warnings](https://github.com/Ellebam/slop-meister/blob/v0.17.0/docs/codex-plugin-hooks.md) for how to stop this for a plugin.

Bot helpers support display names with spaces and custom IDs. Slow worker starts accept `SLOPMEISTER_LAUNCH_WAIT_SECONDS` to raise the startup wait and `plot-session --confirm` to record a worker that finished starting after the launcher returned, see [launcher recovery](https://github.com/Ellebam/slop-meister/blob/v0.17.0/docs/launcher-recovery.md). Worker restarts clear stale terminals and recover missing listeners cleanly. `browser-login` keeps its own tab and handles JavaScript dialogs. Type checks now cover both Linux and macOS targets.

To update, pull `v0.17.0`, run `task tools`, review `task home:diff`, reinstall your chosen groups, run `bin/slopmeister workstation doctor` and start fresh sessions. Full permission stays off by default.

## Upgrading to 0.16.0

You can keep your Slopmeister clone in any folder. To update installed commands, open your main checkout and repeat the [home install](https://github.com/Ellebam/slop-meister/blob/v0.16.0/docs/home-install.md) for the entries you use. If you move the checkout later, run `task home:install -- .slopmeister/checkout` from the new folder.

If a slot release stops after removing `.slot.env` but leaves `.git`, rerun the logged `slot:down` command with the slot number and without `--force`. It checks that the saved slot belongs to the same workspace. Edited or staged files and active workers still stop removal.

In Ikarus Decisions, you can see your answer above the phone keyboard and tap a screenshot to enlarge it. Screenshots appear before the question details. When Ikarus reconnects after an update, it waits for a pause in typing and for pending answers to settle before it reloads. Your draft returns in the same tab.

Agent cards show token totals by tool when counts are available. Progress bars use checklists and timing from earlier sessions. The live view also shows activity from child sessions and reviewers.

If you run Ikarus, [update the viewer and collectors](https://github.com/Ellebam/slop-meister/blob/v0.16.0/host/README.md#ikarus) together. [Mac sender instructions](https://github.com/Ellebam/slop-meister/blob/v0.16.0/docs/agent-hosts.md#ikarus-on-one-machine-or-two) cover the separate Mac install. Full permission stays off by default.

## Upgrading to 0.15.0

This release fixes the restricted Claude review limitation in 0.14.0. The reviewer now gets the deny rules and classifier guidance from the checkout that runs the review. It keeps Claude’s built-in rules and skips home hooks. Full permission remains off by default.

Workers report browser startup errors, check for listeners that exited and keep track of work across compactions. [Automatic worker recovery](https://github.com/Ellebam/slop-meister/blob/v0.15.0/docs/host-meter.md) is optional. Only a named install enables or updates it. A full install leaves it off or on as you set it.

Review results keep file locations. Board questions can carry up to four screenshots for compatible clients. Use `groom` for a whole-vault audit. Jira and Confluence permission checks now use the read entries. Writes still require approval.

Pull the release, run `task tools`, inspect `task home:diff` and [reinstall your chosen entries](https://github.com/Ellebam/slop-meister/blob/v0.15.0/docs/home-install.md). Start fresh sessions.

## Upgrading to 0.14.0

Onboarding sets up plots before bots, handles either order and flags missing jobs (#17). Installs preserve added bot instructions and custom Orca themes.

One optional answer gives Claude chats, bots and selected worker plots full permission (#18). It removes Claude’s built-in soft refusals. [Permissions and undo](https://github.com/Ellebam/slop-meister/blob/v0.14.0/docs/permissions.md) explain what still refuses.

The doctor reports linked data folders and profile repairs (#16). Browser starts keep separate tabs. Bots launch workers and watch saved rosters without shell expansion. Launches correct incompatible models. Workers can release claims and remove their inbox. Tests isolate accounts and handle slow starts. See [Codex hook warnings](https://github.com/Ellebam/slop-meister/blob/v0.14.0/docs/codex-plugin-hooks.md).

**Known limits.** Restricted Claude review keeps built-ins but ignores home denies. The marked `op` wrapper still refused value reads in tests. Theme tests used a simulated Mac.

To update, pull, run `task tools`, review `task home:diff`, [reinstall](https://github.com/Ellebam/slop-meister/blob/v0.14.0/docs/home-install.md) and start fresh sessions. Full permission defaults to off.

## Upgrading to 0.13.0

Onboarding now opens the first agent browser, so agents can use a browser before a task needs one. The [workstation skill](https://github.com/Ellebam/slop-meister/blob/v0.13.0/src/skills/workstation/SKILL.md#first-agent-browser) links the [browser step](https://github.com/Ellebam/slop-meister/blob/v0.13.0/docs/agent-hosts.md#open-the-first-agent-browser). It opens and closes one page in a separate Chrome profile and signs in to nothing.

The doctor's result `page-tool` is now `agent-browser`. It covers Google Chrome, the page tool and an agent profile. It stays `ok` while nobody set up the page tool or a profile. Once one of them exists, each missing part is a `problem` with its fix.

Run `task home:diff`, then the common install command of the [home install guide](https://github.com/Ellebam/slop-meister/blob/v0.13.0/docs/home-install.md), and run `bin/slopmeister workstation doctor`. Follow the browser step unless `agent-browser` says that a profile is ready.

## Upgrading to 0.12.0

This release adds Ikarus, a live page of your agent sessions, and moves the answering of remote board questions into it. It also adds a local decision board that needs no other machine.

[Ikarus](https://github.com/Ellebam/slop-meister/blob/v0.12.0/host/ikarus/README.md) shows each agent as a light in a small space scene. Its Decisions view lists the remote board's open questions, and you answer them there on your computer or phone. Ikarus runs on Linux. A second machine can send its sessions to it only when that machine is a Mac, see [agent hosts](https://github.com/Ellebam/slop-meister/blob/v0.12.0/docs/agent-hosts.md#ikarus-on-one-machine-or-two).

The local board runs on `127.0.0.1` with its own page. Start it with `task board:start`. Sessions use it when `~/.config/slopmeister/board.json` sets `"mode": "local"`, or when the hosts file names no `board` machine, see [decision board](https://github.com/Ellebam/slop-meister/blob/v0.12.0/docs/board.md#modes).

The remote board no longer serves an answer page. Its address shows only a pointer to Ikarus, and the form routes `/answer/<number>` and `/remove/<number>` are gone. Ikarus uses the [board data routes](https://github.com/Ellebam/slop-meister/blob/v0.12.0/docs/board-data.md), which accept only the Ikarus addresses the board's settings list. [Board answers](https://github.com/Ellebam/slop-meister/blob/v0.12.0/docs/board-answers.md) explains what a verified answer orders.

If you run a remote board from 0.11.0, upgrade in this order.

1. Add the group `ikarus` to the hosts file, add port 8444 to your tailnet policy as `host/tailnet-policy.example.json` shows, and deploy Ikarus as the [host guide](https://github.com/Ellebam/slop-meister/blob/v0.12.0/host/README.md#ikarus) describes.
2. Set `decision_board_ikarus_origin` to the HTTPS address of Ikarus and run `task host:board:deploy` again. Open questions and stored answers stay.
3. Run `task home:diff`, then the common install command of the [home install guide](https://github.com/Ellebam/slop-meister/blob/v0.12.0/docs/home-install.md), and start fresh workers.

Tests cover the local and remote board, the data routes, the Ikarus deploy refusals and the Ikarus page in Chromium, where one test answers a question against the real board.

A question was answered in Ikarus against a local board on one Linux machine, also while a Mac sent its sessions to that Ikarus over SSH. The Ikarus deploy to a real host and the Mac start at login were not checked. In `task test:live`, the smoke with two real sessions, the Claude session passed. The Codex session failed some runs on 0.11.0 and on this release alike, each time on a different part of the opening message format.

## Older releases

Find 0.11.0 and earlier in [the previous release notes](https://github.com/Ellebam/slop-meister/blob/v0.17.0/docs/releases.md#upgrading-to-0110).

## Publishing

Write the notes of a version in this file under `## Upgrading to X.Y.Z`. The release command publishes that section and stops before any install if it is missing or empty. Use full links to the tag, because relative links do not work on the release page. Keep one short form in this order.

1. The highlight in one sentence.
2. **New for you.** What a user can do now, not how it is built.
3. **Fixed.** Only what a user noticed, taken from the merged pull requests.
4. **What you must do.** Numbered steps. Install commands stay [above](#install-or-update-from-a-release).
5. **Known problems.** Open issues a user can meet, each with its link.

The version comes from the workspace in [Cargo.toml](../Cargo.toml). The workflow, the bug form and an install test repeat it. `git grep -nF` with the old version finds every place, and the Linux build of the tag stops when the workflow still names the old one. Check the lockfile, release notes and the output of `cargo run --locked -p slop -- --version` together. The [candidate workflow](../.github/workflows/slop.yml) checks dependencies, builds the static Linux and macOS binaries, attests pushes to `main` and eligible pull requests, and on Linux verifies installation and digest, revision and ref refusals.

Batch fixes that passed on both hosts. An authorized `vX.Y.Z` tag on main history starts the same workflow. Its jobs `dependencies` and `build` need no Mac. They check the tag on Linux and leave the tested Linux file for seven days.

### Build, sign and publish

GitHub is the normal way. A tag like v1.2.0 starts a GitHub workflow for Ikarus. That workflow tests and builds the Linux file and the Mac file. It also attests where it built both. When all tests are green, the `sign` job waits for an approval in the `release-signing` environment. The owner, or an agent with the manager's release order, approves it on GitHub only for the ordered version and commit. The job then signs the binaries and their archives on a separate machine without running them. It keeps them as `signed-binaries` for seven days.

With the order for this version, a launched Mac worker or the owner publishes these files. This needs a clean checkout at the tag on the Mac, Rust and a signed-in GitHub CLI. `RUN_ID` is the number of the tag's workflow run, and the whole run must be green. `HOST` is the same SSH alias as for a trial.

```sh
bash .github/scripts/release.sh --publish "$TAG" "$HOST" "$RUN_ID"
```

The command first checks the tag, the run, the files and their signatures. If one of them is wrong, it stops with a reason and installs nothing. Then it installs the files on both hosts. Next, it requires a real first reply from Claude, Codex and agy on both hosts. A missing check or a failed reply stops publication. After that, it checks the tag and the files again and publishes the binaries, archives, signatures, installer, checksums and notes of this version. If it stops, inspect the installed version on both hosts and roll back if needed. Look at the release on GitHub before you run it again. If only the wording of a first reply was refused, roll back both hosts. The same order then covers at most two more tries with the same files. Any other fault needs a new order.

### The spare way over our own Mac

This is the spare way to release Ikarus. Use it only when GitHub has no Mac for the tag. Our own Mac then tests, builds and signs the release. We have never tried signing and publishing this way with a real release. The Mac test failed in our only trial. The fix ran on Linux only. It has not run on a Mac yet.

The command has three parts. Each part needs a clean checkout at the tag on the Mac and a signed-in GitHub CLI. The build also needs Rust, Node.js and the network. Each part stops when the tag points to a different commit on GitHub or is not on `main`. It also stops when the tag has a `mac` job that ran and failed on GitHub.

1. **Build.** A launched Mac worker or the owner starts this when the jobs `dependencies` and `build` of the tag are green. `RUN_ID` is the number of that workflow run.

   ```sh
   bash .github/scripts/release.sh --build "$TAG" "$RUN_ID"
   ```

   It clones the tag, runs the commands of the `mac` job in [mac-job.sh](../.github/scripts/mac-job.sh) and takes the Linux file of the run. A red test, a missing file, a file of another commit or a file that contains the home path or the name of the user or computer stops it. A user name passes only inside a public address that the tag already contains, such as the one of this repository. It ends with a short record of the version, the commit, the passed test and both SHA-256 hashes, and with the command for the owner.

2. **Sign.** Only the owner does this, in a new Terminal window outside Orca. It takes about a minute and starts no test and no build.

   ```sh
   bash .github/scripts/release.sh --sign "$TAG"
   ```

   Compare the version, the commit and both hashes with the ones the worker reported. Type `sign`, then approve the release key in 1Password with Touch ID. Refuse any other request for this key. Close the window afterwards, because 1Password can keep it unlocked for some minutes. A file that changed since the build or a wrong key leaves no signature for this release.

3. **Publish.** After the owner's yes for this version, a launched Mac worker or the owner runs this. `HOST` is the same SSH alias as for a trial. Without `RUN_ID` the command takes the files of our own Mac.

   ```sh
   bash .github/scripts/release.sh --publish "$TAG" "$HOST"
   ```

   It checks the record and all four signatures again and installs the files on both hosts. Then it requires a real first reply from Claude, Codex and agy on both. A missing check or failed reply stops publication. Inspect both links and roll back switched hosts if needed. After six replies it checks the tag and files again and publishes the binaries, archives, signatures, installer, checksums and notes of this version. If it stops, you can run it again without a new signature. Check GitHub before retrying an interrupted publication.

The parts share the folder `~/.local/state/ikarus/release/<tag>`. Delete it to build again, or after the release.

### What the signature proves

Every release file has a signature from the release key for its exact target and commit. [Install or update](#install-or-update-from-a-release) shows how to check the signature, and `ikarus update --signed` checks it too.

For a release that GitHub built, such as 1.1.0 and 1.2.0, you can also check where the build ran. `gh attestation verify FILE --repo Ellebam/ikarus` shows that a workflow of this repository on GitHub made the file. The proof keeps the name that the project had when the file was built, so use `--repo Ellebam/slop-meister` for 1.1.0. From 1.2.0 on, the notes of a version say where its files come from. A release that our own Mac built is weaker in three ways.

- **No proof of origin from GitHub.** `gh attestation verify` finds nothing for the Mac file. It works for the Linux file only when GitHub had a Mac for that tag. Nobody outside can check that the Mac file comes from the source of the tag. You trust the owner of the key for that.
- **One Mac for test and signature.** GitHub signs on a separate machine. Here tests, build and signature run as the same user on one Mac. Harmful code in the tag or in a dependency could change the files and the record before the owner signs, or use the key while it is unlocked. Reading each change is the only protection from it.
- **The checks of the command prevent mistakes, not an attack.** Any program of the same user can imitate a terminal. The real lock on the key is the approval in 1Password.

A merge does not create a tag or release. Follow the [candidate verification procedure](testing-rust.md#rust-candidate) and obtain explicit release authorization before publishing. The upgrade instructions above describe their named versions only.
