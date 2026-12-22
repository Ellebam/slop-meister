# Plots and bots

Run commands in the public checkout. Keep private project names, job files and local changes out of public commits.

## Phone access and dispatch

Choose either or both phone routes in `docs/phone-access.md`. The Claude app uses the phone-service entry in the home install, after interactive Remote Control consent. Orca Mobile uses the pairing steps in Orca setup, with Relay and the optional faster tailnet path. Verify the phone away from Wi-Fi and record what remains unproven. Desktop login is still needed for Orca on either system.

Open Orca and add your main checkout as a repository through its UI. Do not register `~/.slopmeister/sessions/` in Orca, because the launcher registers each directory session as its own folder, as the Orca guide says. Run [Check and repair](SKILL.md#check-and-repair) and resolve launcher requirements before starting a dispatcher. A pending optional device check is not a verified feature. From an Orca terminal in the checkout:

```
slop dispatch claude slopmeister-dispatcher
```

Use `codex` instead of `claude` for a Codex dispatcher. From another terminal or the Claude phone session, use `slop dispatch --open claude slopmeister-dispatcher`. Confirm the dispatcher starts in the intended Orca workspace and answers a read-only request. `docs/session-walkthrough.md` explains the subsequent worker, testing and harvest steps.

## Plots

1. Show the launchable rows of `slop plots list`. Skip templates. Ask which work areas and repositories the user wants. Keep existing plots unless asked to change them.
2. Follow **Onboard a project** in `docs/context-layer.md` for each missing area. Ask before declaring commit or shipping permission. Show the proposed declaration before writing it.
3. Register missing repositories in Orca. Check each new plot with `slop plots show <name>` and confirm the task source, checkout and permissions with the user.

## Bots

1. Ask which bots the user wants and which plots each manages. Skip declined bots. Keep the optional main name exactly `Dispatcher` because workers trust that name. Start from `dispatcher.md` and `lead.md` in `assets/home/orca/bots/`. Reuse existing choices. Never change project permissions as part of this step.
2. Follow `docs/orca.md` for the private manifest. With the Rust release installed, run `~/.local/bin/slop onboard --step bots` from the release workspace after approval of the installation targets. Supply new names, hosts, roles, plots, skills, tools, models and job text from the answers. Check `~/.local/bin/slop check` and `~/.local/bin/slop install --diff`. On each requested host compare `orca bot list --environment local --json` with the manifest and `bot.json`. Never make the folder yourself, rename a live bot or create a duplicate. Check the registered ID, name and host. Stop on incomplete or conflicting identity. Tool and model are defaults for creation and explicit reset. Keep the current selection on install. For a settings-only switch use Orca Bot settings or `orca bot set` without a roster edit or spine plan review. For a requested reset use the matching command from onboarding. Verify the selection in a new chat.
3. For each missing bot check `orca bot create --help`. Use direct creation if supported. Otherwise run the generated `orca bot create --offer` in the authorized bot chat, verifying the arguments against the request first. Use only supported options. Add model and effort when supported. For a paired host use `--on` with its exact alias and omit unsupported remote worktrees. Use the Mac desktop skill for the matching creation card and any missing Bot settings, including project links. Without a bot chat use the Mac creation form. On Linux route desktop work to the authorized paired Mac agent. If no route works, report the missing capability. Do not assign setup steps to the user.
4. Verify one new ID on the right host. Run `~/.local/bin/slop install` there after registration. Keep user text unless the user approves replacement after reviewing it. [Save edits](#save-a-change-in-a-bot) first. Use the selected reset with its verified backup only for approved text. Run `~/.local/bin/slop install --diff` and `~/.local/bin/slop doctor`. Resolve placeholder jobs, missing links and settings. Do not link a second copy of a skill.
5. Keep the [Full permission](#full-permission) choice separate from registration and installation.
6. In a fresh chat for each requested bot, ask “What is your job and which plots do you manage?” Compare the answer with the job and assigned plots. Report missing or mismatched replies as unfinished.

## Full permission

Fresh workers on every plot run commands without asking by default. Plain Claude chats and bots follow the user's own Claude settings. Say so, show the current choice for both and ask once:

> How may agents work? **Ask first** makes new workers ask before commands that need your intent, and `agy` workers do not start. **Workers** keeps the default. They change files and run commands without asking, including after malicious input, and Codex workers have no sandbox. **Everywhere** gives this also to all plain Claude chats and bots on this account. Claude loses its built-in soft refusals there, even if you start it in auto mode outside our launcher. Denies, secret checks and service approvals still apply.

**Workers** or no answer means write nothing for this option. Without an answer, say that workers still run without asking. Never infer consent from existing settings. For the other two answers:

1. Check the home install is current. Reject links, unexpected file types or invalid input. Create an owner-only folder under `~/.slopmeister-backup/` for this choice. Save the file you change there with its relative path before editing. Record the checkout and changed keys. Reuse an active backup for the same checkout. Never replace an original on a repeated answer. If a backed-up value has since changed, stop and report it.
2. For **Ask first** set `permissions.mode = "ask-first"` in `~/.config/slop/config.toml`, or `permissions.<tool>.<plot>.mode` for one tool on one plot. For **Everywhere** set `permissions.defaultMode` to `"bypassPermissions"` and `skipDangerousModePermissionPrompt` to `true` in `~/.claude/settings.json`, and remove only the `"$defaults"` entry from `autoMode.soft_deny`. Preserve other entries and comments. Never edit a settings template. Stop on concurrent changes. On a partial write undo only your changes and report what remains.
3. Run the doctor. Reselect any linked account as in `docs/claude-accounts.md`. Start new chats and fresh workers, because running ones keep their mode. Check the mode in each. Report the backup location and any remaining prompts. Reinstall keeps this choice.

To reverse this choice, ask the workstation agent **Undo full permission**. Use only this checkout's active backup. For each changed scalar still equal to the value you set, restore its previous value or remove the key if previously absent. Leave later changes alone and name each skipped key. Restore a removed `"$defaults"` once in the current list, keeping all custom rules. Never restore whole files. Keep the backup, mark it complete after verification and repeat step 3. Report which sessions still start in bypass mode.

## Save a change in a bot

An edit in Orca changes the installed `SOUL.md`. Review the difference with the user. Save approved job text in the manifest's job file without shared rules or secrets. Check and install again. Restore the selected backup as described in `docs/orca.md` if needed. Keep private jobs and renders out of public commits.
