# Plots and bots

Run commands in the public checkout. Keep private project names, job files and local changes out of public commits.

## Phone access and dispatch

Choose either or both phone routes in `docs/phone-access.md`. The Claude app uses the phone-service entry in the home install, after interactive Remote Control consent. Orca Mobile uses the pairing steps in Orca setup, with Relay and the optional faster tailnet path. Verify the phone away from Wi-Fi and record what remains unproven. Desktop login is still needed for Orca on either system.

Open Orca and add your main checkout as a repository through its UI. Do not register `~/.slopmeister/sessions/` in Orca, because the launcher registers each directory session as its own folder, as the Orca guide says. Run [Check and repair](SKILL.md#check-and-repair) and resolve launcher requirements before starting a dispatcher. A pending optional device check is not a verified feature. From an Orca terminal in the checkout:

```bash
task dispatch -- claude slopmeister-dispatcher
```

Use `codex` instead of `claude` for a Codex dispatcher. From another terminal or the Claude phone session, use `task dispatch -- --open claude slopmeister-dispatcher`. Confirm the dispatcher starts in the intended Orca workspace and answers a read-only request. `docs/session-walkthrough.md` explains the subsequent worker, testing and harvest steps.

## Plots

1. Show the launchable rows of `task plot -- --list`. Skip templates. Ask which work areas and repositories the user wants. Keep existing plots unless asked to change them.
2. Follow **Onboard a project** in `docs/context-layer.md` for each missing area. Ask before declaring commit or shipping permission. Show the proposed declaration before writing it.
3. Register missing repositories in Orca. Check each new plot with `task plot -- <name>` and confirm the task source, checkout and permissions with the user.

## Bots

1. Ask which bots the user wants and which plots each manages. Skip declined bots. Keep the optional main name exactly `Dispatcher` because workers trust that name. Start from `dispatcher.md` and `lead.md` in `plots/home/orca/bots/`. Reuse existing choices. Never change project permissions as part of this step.
2. Follow `docs/orca.md` for the private manifest. With the Rust release installed, run `~/.local/bin/slop onboard --step bots` from the checkout. Supply new names, hosts, roles, plots, skills, tools, models and job text from the answers. Check `~/.local/bin/slop check` and `~/.local/bin/slop install --diff`. On each requested host compare `orca bot list --environment local --json` with the manifest and `bot.json`. Never make the folder yourself, rename a live bot or create a duplicate. Stop on incomplete or conflicting identity.
3. For each missing bot check `orca bot create --help`. Use direct creation if supported. Otherwise run the generated `orca bot create --offer` in the authorized bot chat, verifying the arguments against the request first. Use only supported options. Add model and effort when supported. For a paired host use `--on` with its exact alias and omit unsupported remote worktrees. Use the Mac desktop skill for the matching creation card and any missing Bot settings, including project links. Without a bot chat use the Mac creation form. On Linux route desktop work to the authorized paired Mac agent. If no route works, report the missing capability. Do not assign setup steps to the user.
4. Verify one new ID on the right host. Run `~/.local/bin/slop install` there after registration. Keep user text unless the user approves replacement after reviewing it. [Save edits](#save-a-change-in-a-bot) first. Use the selected reset with its verified backup only for approved text. Run `~/.local/bin/slop install --diff` and `~/.local/bin/slop doctor`. Resolve placeholder jobs, missing links and settings. Do not link a second copy of a skill.
5. For the Python installer only, use the same job templates with one job file per bot named for the folder. Run `bin/slopmeister render`, `task home:diff`, then the authorized `task home:install` for the selected bot entries including `.claude/service-actions`. Check with `bin/slopmeister workstation doctor`. Keep the [Full permission](#full-permission) choice separate for either installer.
6. In a fresh chat for each requested bot, ask “What is your job and which plots do you manage?” Compare the answer with the job and assigned plots. Report missing or mismatched replies as unfinished.

## Full permission

Name the selected worker plots and show the current choice. This option starts off. Ask once:

> Give full permission to Claude bots and workers on these plots? **No** keeps your settings. **Yes** lets agents change files and run commands without asking, including after malicious input. Codex workers also lose their sandbox. This affects all plain Claude chats on this account. Claude loses its built-in soft refusals, even if you start it in auto mode outside our launcher. Our ask-first launches keep them. Denies, secret checks and service approvals still apply.

No or no answer means write nothing for this option. Never infer consent from existing settings. On an explicit yes:

1. Check the home install is current. Use only the user's own plots in this checkout. Reject links, unexpected file types or invalid input. Keep the checkout and backups private. Create an owner-only folder under `~/.slopmeister-backup/` for this choice. Save `~/.claude/settings.json` and each chosen `plots/<name>/plot.toml` there with their relative paths before editing. Record the checkout and changed keys. Reuse an active backup for the same checkout. Never replace an original on a repeated yes. If a backed-up value has since changed, stop and report it.
2. In that home file set `permissions.defaultMode` to `"bypassPermissions"` and `skipDangerousModePermissionPrompt` to `true`. Remove only the `"$defaults"` entry from `autoMode.soft_deny`. In each selected plot set `unattended = true` under `[target]`. Preserve other entries and comments. Never edit a settings template. Stop on concurrent changes. On a partial write undo only your changes and report what remains.
3. Render, check the selected plots and run the doctor. Reselect any linked account as in `docs/claude-accounts.md`. Start new chats and fresh workers. Check the mode in each, including an unselected ask-first plot. Report the backup location and any remaining prompts. Reinstall keeps this choice.

To reverse this choice, ask the workstation agent **Undo full permission**. Use only this checkout's active backup. For each changed scalar still equal to the value you set, restore its previous value or remove the key if previously absent. Leave later changes alone and name each skipped key. Restore a removed `"$defaults"` once in the current list, keeping all custom rules. Never restore whole files. Keep the backup, mark it complete after verification and repeat step 3. Report if any sessions still start in bypass mode.

## Save a change in a bot

An edit in Orca changes the installed `SOUL.md`. Review the difference with the user. For Rust, save approved job text in the manifest's job file without shared rules or secrets. Check and install again. Restore the selected backup as described in `docs/orca.md` if needed.

For Python, move approved edits into the checkout job, render and review the diff before repeating the named install. Python checks added lines against committed renders. A deletion alone can come back. Keep private jobs and renders out of public commits.
