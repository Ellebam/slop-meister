# Antigravity CLI (agy)

The Antigravity CLI, `agy`, is an optional worker tool that runs Google's Gemini models. Claude Code and Codex remain the main tools. agy serves as an interactive worker started by the launcher. Workstation preflight does not require it, a machine without agy stays healthy.

## Setup

Slopmeister never installs agy and never reads its sign-in. Install it into `~/.local/bin` with Google's installer, then run `agy` once in a terminal and sign in with the operator's own Google account through agy's browser sign-in. The subscription and any payment stay with the operator. `agy models` then lists the models the account can use, for example `gemini-4-neon-high`. Update it with `agy update`.

agy keeps its sign-in in the system keyring. On Linux this needs `libsecret-tools` and a running gnome-keyring on the user bus. After a reboot the keyring stays locked until the operator logs in once at the desktop, so agy cannot read its sign-in until then. Log in at the desktop and agy works again without a new sign-in.

## Data sent to Google

The operator sends Google only the data agy needs to work. Each host needs these steps once.

1. On the first start, agy shows a color screen and a terms screen. Choose a color, accept the terms and leave the data collection box unchecked.
2. In agy, open `/config` and check that Enable Telemetry is off. This is an account setting.

The launcher sets the rest for every worker. `showFeedbackSurvey` is off. Remote control and remote agents stay off, the launcher never passes them.

agy never uses paid AI credits, because the home install and the launcher set `useG1Credits`, the Use AI Credits setting, to off. The launcher refuses to start while agy's own `~/.gemini/antigravity-cli/settings.json` sets it to anything else, because agy would inherit that value. The quota is the plan's 5-hour and weekly limits per model group. `/usage` in an agy session shows it.

These stay on. Model requests carry the prompts and the files the worker reads, because agy cannot work without them. agy checks for updates at startup, and `agy update` needs that check. agy contains a crash reporter with no switch. It has no built-in report address and sent nothing in our checks on 2026-12-02. agy keeps its conversations, logs and one empty crash file per run on the local disk.

## What a session receives

agy reads the Codex delivery every launched workspace already has, `AGENTS.md` and `.agents/skills`, and the global rules from `~/.gemini/AGENTS.md`, which the home install writes. The skills are the Codex rendering, so a procedure that names a tool speaks of Codex.

The [permission contract](permissions.md) renders agy's rules into `dist/agy/settings.json`. Follow the [GitHub read forms](agy-rules.md#github-api-in-agy-and-opencode). Route a refused GitHub API command through Claude or Codex on the operator's order. agy 1.5 ignores its permission lists, so a [guard hook](#global-settings) enforces command denies. Workers use `toolPermission: always-proceed` and run outside agy's terminal sandbox, because the `op` wrapper needs access beyond it.

## Global settings

Orca's chat panel and an Orca bot on agy start `agy acp` with no arguments, so agy reads only its global settings, `~/.gemini/antigravity-cli/settings.json`. The home install writes the rendered rules there on every host, with the same route and backups as the global Claude and Codex rules, so all three tools follow one source. Install or repair only this file with `task home:install -- .gemini/antigravity-cli/settings.json`, and `task home:diff` shows whether it differs.

The install sets `toolPermission` and `showFeedbackSurvey` to the rendered values. It stores `enableTerminalSandbox` and `useG1Credits` as absent, which is agy's default, off, because agy removes both keys at every start while they are off. So an agy start leaves no drift, and a launch still passes both as off. It adds each rendered allow and deny rule that is missing, and `write_file` denies on the private memory folders and `~/.local/state/slopmeister`. Every other key and rule stays, such as `trustedWorkspaces` or an operator's own deny, which still wins over the rendered `command(*)` allow. A dropped rule stays until the operator removes it, except a deny the install retires.

agy 1.5 applies none of the permission lists in this file. So the home install also adds the named hook `slopmeister-guard` to agy's global hooks file, `~/.gemini/config/hooks.json`, and keeps every other named hook, such as Orca's `orca-status`. Install it alone with `task home:install -- .gemini/config/hooks.json`. Before each shell command, agy runs `~/.local/bin/slopmeister-prompt agy-guard`. The guard reads the `command(...)` denies of the global settings and of a launched worker's `SLOPMEISTER_AGY_DENY`, checks each command of a compound line and refuses a match with the matched rule as the reason. It allows every other command. agy has no role rules, so the render denies terminal input for every session. The guard lifts only the `terminal send` and `terminal close` denies under both absolute Orca paths, and only when the hook event's `cwd`, the agent's own folder, is an existing folder below `~/.orca/bots/`. A bot started in its Orca bot home can therefore type into and close its workers' terminals. A launched worker runs in its worktree and stays refused, and so does a session whose folder the guard cannot resolve. A guard that cannot read the event or the settings refuses, and so does a launcher that cannot start Python. agy lets a call through a hook that cannot run at all, so drift and the install also check that the launcher keeps its execute bit. Launched workers load the same global hooks.

A chat therefore runs commands and edits without an approval request, and every command deny stays refused, apart from that bot home exception. It runs `gh pr merge` on the operator's order, but not with `--admin`. The guard reads a line as the shell does and skips leading assignments, a bare `env` and keywords such as `then`. It refuses a denied command in a substitution or `sh -c` argument at any quoting depth. It does not see through `eval`, a variable, a script or `env` with options, like the prefix rules of Claude and Codex. It checks no file tool, so the `write_file` denies carry no proven refusal. An agy chat or bot gets no workspace grants and no per-workspace skill folder denies, those come only with a launch. An agy chat outside a bot home cannot type into another terminal, like a worker. A launched worker passes every managed global rule with `--settings`, so it runs as before.

agy's settings file has no key for rule text. So an Orca chat or bot gets the global rules from `~/.gemini/AGENTS.md`, also the rule to write a short progress line in its chat output before each tool group and keep a step list current for three or more steps.

Orca holds a person's message to a busy agy chat until the turn ends, so the message does not reach the agent after its current step. agy's `queuedMessages` setting cannot change this, because agy does not receive the message while it works, and the install leaves the setting out. `orca agent send --now` steers the running turn. In the test it cancelled the running step and delivered the message at once, and agy then chose to run that step again and continue.

The launcher adds two things for each launch. The workspace is the only trusted folder, set in `trustedWorkspaces`, so the worker opens without the folder trust question and no trust entry is saved. Granted directories, the vault and for Slopmeister its checkout, become `read_file` and `write_file` allow rules. The private memory folders of the other tools, the launcher state and the workspace's `ci-rerun` and `deliver` skill folders become `write_file` deny rules. They are never added with `--add-dir`, because agy loads rules and skills from every added folder.

In a repository plot whose commit or shipping is not `allow`, the launch denies the Git and deliver commands Claude and Codex ask about, such as `git push`, `git -C <any path> push`, the deliver helper and, with commit denied, `git commit` and the other history commands. It passes them in its settings and in `SLOPMEISTER_AGY_DENY`, which the guard inherits. An unreadable list refuses every command. A probe first refuses a stale hook with `run task home:install`. A directory session gets no Git denies. An ordered push or commit runs in Claude, Codex or by the manager.

## Worker

agy has no approval menu, so it starts only in a plot that sets `target.unattended = true` ([permissions](permissions.md)). In any other plot the launcher refuses and names the key.

```text
task plot-session -- [<repo>] <plot> <name> [--directory] --tool agy [--model <model> | [--kind <kind>] [--tier default <reason>]] < kickoff.md
```

The tab runs `agy --settings <rules> [--model <model>] -i "<kickoff>"` in the workspace. The rules pass on the command line and apply to that session only. Without `--model` the launcher passes the default agy model of `slopmeister/review/defaults.toml`. The model name carries the effort, for example `gemini-4-neon-high`. `--kind` and `--tier` work as for Claude and Codex. agy has no light model, so a light kind starts on the default model with a notice, and `--tier light` is refused.

The launcher refuses before it prepares anything in these cases.

- A plot whose agreement is longer than 24,000 bytes, because agy reads only that much of one rules file. In `agy --print`, a probe read the marker in `AGENTS.md` and missed the marker in `.agents/rules/slopmeister-agreement.md`.
- A plot with service actions, because the agreement size check omits the service action text.
- A target or companion holding `GEMINI.md`, `.agent`, `_agents` or `_agent`, which agy would load too, even on redispatch.
- Extra tool arguments after `--`, because `--settings`, `--add-dir` or `--conversation` would replace Slopmeister-owned configuration.

Delivery is proven from agy's own store under `~/.gemini/antigravity-cli`. The launcher reads only the conversations bound to the workspace and accepts the one created after the launch whose first prompt is exactly the kickoff. It writes a reduced receipt, never the conversation, to `<state>/<name>.agy.jsonl`, and the claim check reads that receipt. The report prints `resume: cd <workspace> && env <launch variables> agy --settings <rules> --conversation <id>`, so a resumed worker keeps its rules.

The occupant census counts an `agy` process whose working directory is inside the workspace. agy's `acp`, `remote-control` and `mic-serve` servers and its startup update check, which runs `agy --bg-updater` and `agy --version` in the worker's folder, are not occupants.

## Not supported yet

Proof sessions require native approval and role-specific denies. Weekly sessions require the scheduled Claude worker route. The launcher refuses both in agy. agy reviews read-only and runs no test guide, so it is never the step 6 diff checker. The [agy reviewer](../src/skills/cross-tool-review/agy.md) documents the review path.

## Recovery and rollback

A launch that stops after the tab opened leaves the worker running. Inspect it in its Orca terminal and close the tab yourself, never relaunch over it. To end a worker, `--abandon --tool agy --handoff <file>` stops it and releases its issue claim. Then remove its worktree and branch and start a new session name. Recovery refuses another tool's workspace or process. `--redispatch --tool agy` stops the one agy process in the workspace and starts a new conversation with the new kickoff and the saved model, so the running turn is lost and the task notes carry the work. Status and the context check count that conversation's compactions in agy's store, on the worker's host.

Rollback is removing `--tool agy` from use, no Claude or Codex path depends on agy. To restore the previous global settings, copy `.gemini/antigravity-cli/settings.json` back from the newest folder under `~/.slopmeister-backup` that holds it. When the install created the file, no backup holds it, so remove the file after checking that it has no later changes. The guard refuses every command without that file, so first remove the `slopmeister-guard` entry from `~/.gemini/config/hooks.json` and keep every other entry, or copy that file back from the same backup folder when no other hook changed since. The next `task home:install` writes the rendered rules again. Worker conversations stay in agy's store.
