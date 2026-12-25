# Upgrading to 2.0.0

Draft. Version 2.0.0 is not published yet.

Ikarus runs many coding agents in parallel across your projects and computers, with bots that lead them and memory that grows with use. It works with Claude Code, Codex, agy and OpenCode. OpenCode is experimental and can build and run a bot.

- Each task gets its own agent, branch and Git worktree, so tasks run side by side in a project or across projects. An option sends a task to another of your computers over SSH.
- Each agent reads project notes from a Markdown folder on your computer and adds what it learned for the next agent. You set up this memory before use.
- You chat with a bot that starts agents, watches for stuck agents, checks finished work and reports to you.
- Agents work alone from plan to pull request and ask you when a real decision is open. You choose the tool and model for builder, checker and final reviewer roles. You can change them for the next task anytime.

## What changes

This part is for you if you come from 1.1.0. You can go straight to 2.0.0, because this guide leads you through the changes of 1.2.0 on the way.

Version 1.2.0 renamed the program, its command, nine skills and some settings. Guides also use a new name for your settings folder, and your folder keeps working as it is. The [list of new names](https://github.com/Ellebam/ikarus/blob/v1.2.0/docs/releases.md#new-names) shows each old and new name and how long the old one works. Read it before you use a new name in your settings. Version 2.0.0 uses the same names.

The project is now at <https://github.com/Ellebam/ikarus>. Links and Git addresses with the old project name lead there. The release files now start with `ikarus-`, such as `ikarus-aarch64-apple-darwin`. Version 1.1.0 can still check and install them.

An order that opens a hard limit starts with `override:` or, as before, with `plow:`.

## Update

From 1.1.0, use the release file as the steps below show. `ikarus update --to` works from 1.2.0 on. The same step in version 1.1.0 answers `attestation refused` to a new build, and 1.1.0 stays as it is.

1. If you come from 1.1.0, open [What you must do](https://github.com/Ellebam/ikarus/blob/v1.2.0/docs/releases.md#what-you-must-do) in the notes for 1.2.0. Do its steps 1 to 3 now. Where step 3 tells you to download and update, use the file for 2.0.0 as steps 2 and 3 here show. Stop in those notes after step 3 and go on here.

2. Download and check the file as [the guide](releases.md#install-or-update-from-a-release) shows. Go on only when the check prints a line that starts with `Good "slop-release-`. A file with one changed byte fails with `incorrect signature`.

3. Continue in the same terminal.

   ```sh
   chmod 755 "$file" &&
       "./$file" update --signed "$file" --revision "$commit" &&
       ikarus --version
   ```

   This command runs the new file. It installs itself beside your current version and keeps that version for the way back. If you come from 1.1.0, it also adds the command `ikarus`. If another program already sits at `~/.local/bin/ikarus`, the update leaves it untouched. Then only `slop` starts Ikarus, so check with `slop --version`.

4. If you ran `slop update --signed` with version 1.1.0 instead, the command `ikarus` is missing. Run `slop install .local/bin/ikarus`.

5. The update changes the program and refreshes the skill links and the version record in your bot folders. Your settings, rules, old chats, notes and own skills stay as they are. Apply the new rules and settings for your home folder in a separate step that you control.

   ```sh
   cd ~/.local/share/slop/current
   ikarus install --diff
   ikarus install
   ```

   The preview (`--diff`) changes no installed file. The plain install skips each file marked `review` or `preserve`, because it holds your own changes. It keeps your own entries in the files it updates. To take the `review` changes too, run the preview again and use the `--adopt` command with the value it prints. The program refuses a value from an earlier preview after files change. A `review replacement` overwrites your edited file with the new one, so copy your own lines first.

6. If you come from 1.1.0, go back to the notes for 1.2.0 and read steps 4 to 10. The commands of step 4 there are the ones you just ran in step 5 here.

## Sessions that run during the update

A running session keeps the version it started with. You do not have to stop it before the update.

To move a session to the new version, [switch the worker build](launcher-recovery.md#switch-the-worker-build) by repeating its launch command with `--redispatch --upgrade`. It still has the rules and skills it started with. If version 1.1.0 started it, use the old skill names there, such as `/harvest`.

To give it the new rules and skills too, [reload its rules](launcher-recovery.md#reload-rules) after that restart and tell the session to read them again. Use the second command for a session without a repository.

```sh
ikarus launch <repo> <plot> <name> --reload
ikarus launch <plot> <name> --directory --reload
```

If you changed who may accept finished work since the session started, the program refuses the reload and changes nothing.

A normal restart with `--redispatch` keeps the version of the session. An OpenCode session that 1.1.0 started is the exception. Its version is too old for the restart, so the program refuses it and tells you to add `--upgrade`. If you started that session without a model, use the command in step 9 of the notes for 1.2.0. Update Ikarus on every computer before you start OpenCode sessions there with `--host`.

## Go back

If you go back to 1.1.0, first read the end of [What you must do](https://github.com/Ellebam/ikarus/blob/v1.2.0/docs/releases.md#what-you-must-do) in the notes for 1.2.0. It says which names and entries to change back, and it applies to 2.0.0 too.

Switch back with this command.

```sh
slop update --rollback
```

It selects the version you had before. Run it a second time to return to 2.0.0. The rules and settings in your home folder go back in a separate step. Run the preview and install from step 5 again, in version 1.1.0 with `slop` instead of `ikarus`.

If you went back to 1.1.0, use `slop` again in your own scripts. Version 1.1.0 does not know the command `ikarus`, and going back removes it. After you return to 2.0.0, do step 4 to bring it back.

A session that you moved to 2.0.0 keeps 2.0.0 until you restart it with `--redispatch --upgrade`.
