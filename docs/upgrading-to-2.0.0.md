# Upgrading to 2.0.0

Draft. Version 2.0.0 is not published yet.

Ikarus runs many coding agents in parallel across your projects and computers, with bots that lead them and memory that grows with use. It works with Claude Code, Codex, agy and OpenCode. OpenCode is experimental and can build and run a bot.

- Each task gets its own agent, branch and Git worktree, so tasks run side by side in a project or across projects. An option sends a task to another of your computers over SSH.
- Each agent reads project notes from a Markdown folder on your computer and adds what it learned for the next agent. You set up this memory before use.
- You chat with a bot that starts agents, watches for stuck agents, checks finished work and reports to you.
- Agents work alone from plan to pull request and ask you when a real decision is open. You choose the tool and model for builder, checker and final reviewer roles. You can change them for the next task anytime.

## What changes

This part is for you if you come from 1.1.0. Version 1.2.0 already has these names.

The command is now `ikarus`. The project is now at <https://github.com/Ellebam/ikarus>, and links and Git addresses with the old project name lead there.

Nine skills have new names. A skill is an instruction that your agent loads by name.

| New name | Old name |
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

Five more names changed.

| New name | Old name | What it is |
| --- | --- | --- |
| Ikarus | Slopmeister | The program |
| `ikarus` | `slop` | The command |
| Planet | Plot | The settings of one project |
| Autopilot, `[autopilot]` in `plot.toml` | Hypergrowth, `[hypergrowth]` | The permission that lets a bot decide routine questions for you |
| Star Map | Ikarus | The live page of your agents. The page still shows Ikarus |

An order that opens a hard limit starts with `override:` or, as before, with `plow:`.

## What still works

The old command and `[hypergrowth]` still work. The old skill names stay valid for good. `slop` and `ikarus` start the same program with the same rules, in scripts too. In a session that you start with the new version, `/dock` and `/harvest` open the same skill in Claude Code. In Codex, `$dock` and `$harvest` do.

Use one name in each place. The program refuses a `plot.toml` with both `[autopilot]` and `[hypergrowth]`. It also refuses private versions of one skill in two folders, such as `skills/dock/` and `skills/harvest/`. One private folder under either name still replaces the shared skill.

Variables, the signature label and most folders keep their old names, and so do commands with the word plot. The release files now start with `ikarus-`, such as `ikarus-aarch64-apple-darwin`. Version 1.1.0 can still check and install them.

A bot list takes both names of a skill. Version 1.1.0 refuses the new words in a bot list and in `plot.toml`. Update every computer first, then use the new words there.

## Your settings folder

Guides now name `~/.config/ikarus` as the folder for your own settings. Your computer has `~/.config/slop`, and Ikarus keeps using it. Read `~/.config/slop` wherever a guide says `~/.config/ikarus`.

Use one of the two folders. As soon as `~/.config/ikarus` exists, Ikarus reads only that one, and `ikarus doctor` reports that both exist. You can rename `~/.config/slop` to `~/.config/ikarus` when every session on this computer runs version 1.2.0 or later. Version 1.1.0 reads only `~/.config/slop`.

## Update

From 1.1.0, use the release file as the steps below show. `slop update --to` works from 1.2.0 on. Version 1.1.0 answers `attestation refused` to a new build and stays as it is.

1. If you come from 1.1.0, first read "What you must do" under "Upgrading to 1.2.0" in [the notes for 1.2.0](releases.md). Those points apply to you too.

2. Download and check the file as [the guide](releases.md#install-or-update-from-a-release) shows. Go on only when the check prints a line that starts with `Good "slop-release-`. A file with one changed byte fails with `incorrect signature`.

3. Continue in the same terminal.

   ```sh
   chmod 755 "$file" &&
       "./$file" update --signed "$file" --revision "$commit" &&
       ikarus --version
   ```

   This runs the new file. It installs itself beside your current version and keeps that version for the way back. Coming from 1.1.0, it also adds the command `ikarus`. If another program already sits at `~/.local/bin/ikarus`, it stays untouched. Then only `slop` starts this program, so check with `slop --version`.

4. If you ran `slop update --signed` with version 1.1.0 instead, the command `ikarus` is missing. Run `slop install .local/bin/ikarus`.

5. The update changes the program and refreshes the skill links and the version record in your bot folders. Your own settings, rules, old chats, notes and own skills stay as they are. You apply the new rules and settings for your home folder in a separate step that you control.

   ```sh
   cd ~/.local/share/slop/current
   ./slop install --diff
   ./slop install
   ```

   The preview (`--diff`) changes no installed file. The plain install skips each file marked `review` or `preserve`, because it holds your own changes. Your own entries stay in the files it changes. To take the `review` changes too, run the preview again and use the `--adopt` command with the value it prints. The program refuses a value from an earlier preview after files change. Taking a `review replacement` replaces your edited file with the new one, so copy your own lines first.

## Sessions that run during the update

A running session keeps the version it started with, also after a normal restart. You do not have to stop it before the update.

To move a session to the new version, [switch the worker build](launcher-recovery.md#switch-the-worker-build) by repeating its launch command with `--redispatch --upgrade`. It still has the rules and skills it started with. If version 1.1.0 started it, use the old skill names there, such as `/harvest`.

To give it the new rules and skills too, [reload its rules](launcher-recovery.md#reload-rules) and tell the session to read them again. Use the repository, plot and session name of its launch command.

```sh
ikarus launch <repo> <plot> <name> --reload
```

The program refuses the reload and changes nothing if you have changed who may accept finished work since the session started.

An OpenCode session needs a named model now. If you started one without a model, restart it with `--redispatch --upgrade --repin --tool opencode --model <provider/model>`.

## Go back

Before you go back to 1.1.0, change `[autopilot]` in `plot.toml` to `[hypergrowth]` and change the new skill names in a bot list to the old ones. Version 1.1.0 refuses the new words. If you renamed the settings folder, name it `~/.config/slop` again. Use `slop` again in your own scripts.

Switch back with this command.

```sh
slop update --rollback
```

It selects the version you had before. Running it a second time returns to 2.0.0. Version 1.1.0 does not know the command `ikarus`, so going back to it removes the command. After you return to 2.0.0, `slop install .local/bin/ikarus` brings it back.

The rules and settings in your home folder go back in a separate step. Run the preview and install of step 5 again.

If you go back to 1.1.0 and use agy, remove the entry `slopmeister-turn-end` from `~/.gemini/config/hooks.json`. Version 1.1.0 does not know this check, so agy would get the message "The turn end check did not run" at the end of a turn. The end of [the notes for 1.2.0](releases.md) names one more leftover.

A session that you moved to 2.0.0 keeps 2.0.0 until you restart it with `--redispatch --upgrade`.
