# Plots and bots

Run commands in the public checkout. Keep private project names, job files and local changes out of public commits.

## Plots

1. Show the launchable rows of `task plot -- --list`. Skip templates. Ask which work areas and repositories the user wants. Keep existing plots unless asked to change them.
2. Follow **Onboard a project** in `docs/context-layer.md` for each missing area. Ask before declaring commit or shipping permission. Show the proposed declaration before writing it.
3. Register missing repositories in Orca. Check each new plot with `task plot -- <name>` and confirm the task source, checkout and permissions with the user.

## Bots

1. Offer the optional Dispatcher and leads for the selected plots. Ask which bots to set up and which plots each lead manages. Use the machine named in the hosts file's `bots` group. If the user declines bots, skip their setup.
2. Reuse bots with a `~/.orca/bots/<folder>/bot.json`. Have the user create missing bots in Orca. An earlier install may have left a folder without that file. Ask the user to move it aside before creation so Orca does not choose a suffixed name. Never create an Orca folder yourself.
3. Start with `plots/home/orca/bots/dispatcher.md` and `lead.md`. Keep the main bot's exact name `Dispatcher` and empty plots list because workers trust that relay name. For each lead adapt the job, address, name and plots to its real folder and assignments. Keep `bot.md` for shared rules. Avoid duplicate service actions in one bot.
4. Run `bin/slopmeister render` and `task home:diff`. If a job lacks live text, [save the change](#save-a-change-in-a-bot) first. Ask before replacing a user's instructions. Install only the chosen entries with `task home:install -- .orca/bots/<folder>/SOUL.md .orca/bots/<folder>/.claude/settings.json .orca/bots/<folder>/.claude/service-actions`. The last entry establishes folder trust so the bot's denies apply. Install backs up replaced files under `~/.slopmeister-backup/`.
5. Follow [Full permission](#full-permission) once for this group.
6. Link this checkout under each bot's Skills. Run `bin/slopmeister workstation doctor`. Resolve any `bots` problem. Ask each bot in a new chat for its job and plots and compare the reply with the job file.

## Full permission

Name the selected worker plots and show the current choice. This option starts off. Ask once:

> Give full permission to Claude bots and workers on these plots? **No** keeps your settings. **Yes** lets agents change files and run commands without asking, including after malicious input. Codex workers also lose their sandbox. This affects all plain Claude chats on this account. Claude loses its built-in soft refusals, even if you start it in auto mode outside our launcher. Our ask-first launches keep them. Denies, secret checks and service approvals still apply.

No or no answer means write nothing for this option. Never infer consent from existing settings. On an explicit yes:

1. Check the home install is current. Use only the user's own plots in this checkout. Reject links, unexpected file types or invalid input. Keep the checkout and backups private. Create an owner-only folder under `~/.slopmeister-backup/` for this choice. Save `~/.claude/settings.json` and each chosen `plots/<name>/plot.toml` there with their relative paths before editing. Record the checkout and changed keys. Reuse an active backup for the same checkout. Never replace an original on a repeated yes. If a backed-up value has since changed, stop and report it.
2. In that home file set `permissions.defaultMode` to `"bypassPermissions"` and `skipDangerousModePermissionPrompt` to `true`. Remove only the `"$defaults"` entry from `autoMode.soft_deny`. In each selected plot set `unattended = true` under `[target]`. Preserve other entries and comments. Never edit a settings template. Stop on concurrent changes. On a partial write undo only your changes and report what remains.
3. Render, check the selected plots and run the doctor. Reselect any linked account as in `docs/claude-accounts.md`. Start new chats and fresh workers. Check the mode in each, including an unselected ask-first plot. Report the backup location and any remaining prompts. Reinstall keeps this choice.

To reverse this choice, ask the workstation agent **Undo full permission**. Use only this checkout's active backup. For each changed scalar still equal to the value you set, restore its previous value or remove the key if previously absent. Leave later changes alone and name each skipped key. Restore a removed `"$defaults"` once in the current list, keeping all custom rules. Never restore whole files. Keep the backup, mark it complete after verification and repeat step 3. Report if any sessions still start in bypass mode.

## Save a change in a bot

An edit in Orca changes the installed `SOUL.md`. The installer keeps files with extra lines, installs other entries and reports which jobs need attention. It compares with the new render and previous committed renders in this checkout. Missing history can make an old line look new. A deletion alone does not count as an added line and can come back.

Review the local diff with the user. Put approved changes in the job file, leaving out secrets. Ask before discarding anything. Render again, review the diff and repeat the named install. Keep job changes and renders together in your own private history.
