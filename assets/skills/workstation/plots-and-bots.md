# Planets and bots

Run commands in the public checkout. Keep private project names, job files and local changes out of public commits.

## Phone access and dispatch

Choose either or both phone routes in `docs/phone-access.md`. The Claude app uses the phone-service entry in the home install, after interactive Remote Control consent. Orca Mobile uses the pairing steps in Orca setup, with Relay and the optional faster tailnet path. Verify the phone away from Wi-Fi and record what remains unproven. Desktop login is still needed for Orca on either system.

Open Orca and add your main checkout as a repository through its UI. Do not register `~/.slopmeister/sessions/` in Orca, because the launcher registers each directory session as its own folder, as the Orca guide says. Run [Check and repair](SKILL.md#check-and-repair) and resolve launcher requirements before starting a dispatcher. A pending optional device check is not a verified feature. From an Orca terminal in the checkout:

```
ikarus dispatch claude slopmeister-dispatcher
```

Use `codex` instead of `claude` for a Codex dispatcher. From another terminal or the Claude phone session, use `ikarus dispatch --open claude slopmeister-dispatcher`. Confirm the dispatcher starts in the intended Orca workspace and answers a read-only request. `docs/session-walkthrough.md` explains the subsequent worker, testing and docking steps.

## Planets

1. Show the launchable rows of `ikarus plots list`. Skip templates. Ask which work areas and repositories the user wants. Keep existing planets unless asked to change them.
2. Follow **Onboard a project** in `docs/context-layer.md` for each missing area. Ask before declaring commit or shipping permission. Show the proposed declaration before writing it.
3. Register missing repositories in Orca. Check each new planet from the home folder with `ikarus plots show <name>` and confirm the task source, checkout and permissions with the user.

## Bots

1. Ask which bots the user wants and which planets each manages. Skip declined bots. Keep the optional main name exactly `Dispatcher` because workers trust that name. Start from `dispatcher.md` and `lead.md` in `assets/home/orca/bots/`. Reuse existing choices. Never change project permissions as part of this step.
2. Follow `docs/orca.md` for the private manifest. Run `~/.local/bin/ikarus onboard --step bots` in your clone after approval of the installation targets. On Linux `orca` is `orca-ide`. Supply new names, hosts, roles, planets, skills, tools, models and job text from the answers, without a terminal through `--headless --bot "<name>" <plots>` and `bots.toml`. Check `~/.local/bin/ikarus install --diff`. On each requested host compare `orca bot list --environment local --json` with the manifest and `bot.json`. Never make the folder yourself, rename a live bot or create a duplicate. Check the registered ID, name and host. Stop on incomplete or conflicting identity. Tool and model apply to creation and explicit reset, not to an install. For a settings-only switch use Orca Bot settings or `orca bot set` without a roster edit or spine plan review. For a requested reset use the matching command from onboarding. Verify the selection in a new chat.
3. For each missing bot check `orca bot create --help`. Use direct creation if supported. Otherwise run the generated `orca bot create --offer` in the authorized bot chat, verifying the arguments against the request first. Add model and effort when supported. For a paired host use `--on` with its exact alias and omit unsupported remote worktrees. Use the Mac desktop skill for the matching creation card and any missing Bot settings, including project links. Without a bot chat use the Mac creation form, from Linux through the authorized paired Mac agent. With only Linux the user creates the first bot in the Orca app, as `docs/orca.md` says.
4. Verify one new ID on the right host. Run `~/.local/bin/ikarus install` there after registration. Keep user text unless the user approves replacement after reviewing it. [Save edits](#save-a-change-in-a-bot) first. Use the selected reset with its verified backup only for approved text. Run `~/.local/bin/ikarus install --diff` and `~/.local/bin/ikarus doctor`. Resolve placeholder jobs, missing links and settings. Do not link a second copy of a skill.
5. Keep the [Full permission](#full-permission) choice separate from registration and installation.
6. In a fresh chat for each requested bot, ask “What is your job and which planets do you manage?” Compare the answer with the job and assigned planets. Report missing or mismatched replies as unfinished.

## Full permission

Launched sessions (workers, proof sessions, dispatchers and reviews) run commands without asking by default. Plain Claude chats and bots follow the user's own Claude settings. `agy` chats never ask. Show both current choices and ask once:

> How may agents work? **Check first** lets an automatic reviewer judge risky commands of launched sessions. Some of them wait for you, not all. `agy` workers then do not start. **Launched only** keeps the default. Agents change files and run commands without asking, including after malicious input, and Codex has no sandbox. **Everywhere** gives this also to all plain Claude chats and bots on this account. Claude loses its built-in soft refusals there. Denies, secret checks and service approvals still apply.

No answer means write nothing. Say what then stays set. Never infer consent from existing settings. An answer covers both files.

| Answer | `config.toml` in the settings folder | `~/.claude/settings.json` |
|---|---|---|
| Check first | `mode = "ask-first"` under `[permissions]` | Reverse an earlier **Everywhere** |
| Launched only | Remove that `mode` | Reverse an earlier **Everywhere** |
| Everywhere | Remove that `mode` | Set `permissions.defaultMode` to `"bypassPermissions"` and `skipDangerousModePermissionPrompt` to `true`. Remove only the `"$defaults"` entry from `autoMode.soft_deny` |

1. Check the home install is current. Reject links, unexpected file types or invalid input. Show every more exact `permissions.<tool>.mode` and `permissions.<tool>.<plot>.mode`, also in the overlay `config.toml`, because it wins over the general one. Ask before changing it.
2. Create an owner-only folder under `~/.slopmeister-backup/` for this choice and save each file there before you change it. Note a file that did not exist, the checkout and the changed keys. Reuse an active backup and never replace an original. Preserve other entries and comments. Never edit a settings template. Stop on concurrent changes. Undo only your changes after a partial write and report the rest.
3. Run the doctor. Reselect any linked account as in `docs/claude-accounts.md`. Start new chats and fresh workers, because running and redispatched ones keep their mode. Check the mode in each. Report the backup location and any remaining prompts. Reinstall keeps this choice.

**Undo full permission** reverses **Everywhere**. Restore each changed value that is still the one you set, or remove the key if it was absent. Leave later changes alone and name each skipped key. Restore a removed `"$defaults"` once in the current list and keep all custom rules. Never restore whole files. Mark the backup complete after verification and repeat step 3. Say that launched sessions still run without asking unless **Check first** is chosen.

## Save a change in a bot

An edit in Orca changes the installed `SOUL.md`. Review the difference with the user. Save approved job text in the manifest's job file without shared rules or secrets. Check and install again. Restore the selected backup as described in `docs/orca.md` if needed. Keep private jobs and renders out of public commits.
