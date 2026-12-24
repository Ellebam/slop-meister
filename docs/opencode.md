# OpenCode

OpenCode is one of the supported agent tools and lets a worker or bot run on the model provider you set up in it. Support for OpenCode is experimental, and it takes the worker role. The setup check treats OpenCode as optional, so a computer without it stays healthy.

## Setup

Slopmeister never installs OpenCode, never owns its configuration and never reads a provider key. The provider configuration in `~/.config/opencode/opencode.json` (or `$OPENCODE_CONFIG`) stays the operator's. Slopmeister reads only the variable names that configuration references as `{env:NAME}`.

No startup file holds the key, because every Orca pane runs the startup files and passes their exports to every agent. Keep the key in 1Password and put its reference in `~/.config/slopmeister/opencode.env`, one `NAME=op://<vault>/<item>/<field>` line for each referenced variable. Use a tier-one vault, because the launch runs without the operator present. The keys are chosen each time the launch or resume command runs, from the configuration and the shell at that moment. When the variable is empty and the file names it, only that reference passes to OpenCode through `op run --`, so only OpenCode and the commands it runs receive the value, never another pane. Other `op://` references in that shell reach OpenCode unresolved, as they reach every other worker, and never appear in the command line of `op`. The launcher also clears the mark that `op run` leaves, so the worker can still ask for its own `op tier-two`. Every other line of the file is ignored, so it cannot replace a key that is already set or a variable the launcher sets. A variable set in that shell is used as it is. A `{env:NAME}` inside a comment of the OpenCode configuration names no key. A variable that is empty and not named in the file stops the launch or resume before OpenCode starts, with `provider variable <NAME> unset`.

## What a session receives

OpenCode reads the Codex delivery every launched workspace already has, `AGENTS.md` and `.agents/skills`. The worker command sets `OPENCODE_DISABLE_CLAUDE_CODE=1`, so the Claude copy and the operator's personal Claude skills stay out, and pass the Slopmeister permission rules through `OPENCODE_CONFIG_CONTENT`. It also passes the global rules that `task home:install` writes to `~/.codex/AGENTS.md` as the configuration's `instructions`. The rules are rendered from `assets/permissions.toml` into `dist/opencode/permission.json`, where a `needs_intent` decision becomes `ask` and a delivered service write becomes `deny`. With full permission, the default, no menu appears. The launch turns each `ask` into `allow`, so the agent judges the command, and GitLab credential routes into `deny`. The map also refuses GitHub API body options, see the [API read forms](agy-rules.md#github-api-in-agy-and-opencode). The permission map defaults to `"*": "allow"`. Explicit `deny` entries take precedence. The worker may use its granted directories, the vault and for Slopmeister its checkout, without asking. It never uses `--auto`. The worker keeps the operator's OpenCode plugins.

The skills use the Codex rendering. Use the pinned support tool for the plan check and independent proof. Only final review is optional.

## Worker

```text
task plot-session -- [<repo>] <plot> <name> [--directory] --tool opencode [--model <provider/model>] < kickoff.md
```

The tab runs `opencode <workspace> --prompt "$(cat <kickoff file>)"`. Without `--model` OpenCode uses its configured default. Extra tool arguments after `--` are refused, because `--auto`, `--session` or `--prompt` would replace Slopmeister-owned configuration.

In a repository plot whose commit or shipping permission is not `allow`, the launch denies each Git and deliver command that Claude and Codex must ask about there, the same list from `crates/slop-session/src/workspace/payload.rs`. Examples are `git push`, `git -C <any path> push` and the deliver helper under any path, and with commit denied also `git commit` and the other history commands. OpenCode has no approval menu, so these stay refused. The launch appends them to the `bash` rules after every allow, because OpenCode applies the last matching rule. OpenCode matches a command with its quotes, so each rule also has forms where `?` matches a quote around a word, and `git 'push'` or a quoted helper path stays refused. A word split by quotes or escapes, such as `git p'u'sh`, is not caught, like `sh -c 'git push'`. OpenCode adds a project's agent rules after the launch rules, so the launcher refuses a target that holds `opencode.json`, `opencode.jsonc` or `.opencode`, on disk, in `HEAD` or staged. A companion from `--repository` or `repository add` is refused when its fetched default branch holds one of these names in any letter case, and a redispatch refuses when the worktree or a companion gained one. Agent rules from any other configuration file also follow the top-level rules. The inline launch configuration merges last, so it repeats the denies for the `build`, `plan`, `general` and `explore` agents. A directory session gets no Git denies, as for Claude and Codex. An operator-ordered push or commit in such a plot runs in a Claude or Codex session, or by the worker's manager.

Delivery is proven from OpenCode's own store. The launcher finds the one session whose directory is exactly the workspace, created after the launch and whose first prompt is the kickoff with only the fixed inbox-failure notice permitted, through `opencode session list --format json` and `opencode export <id>`. It writes a reduced receipt, never the conversation, to `<state>/<name>.opencode.jsonl`, and the claim check reads that receipt. The report prints `resume: cd <workspace> && env <launch variables> opencode -s <id>`, with the launch's variables and key route, so a resumed worker keeps its provider key, permission rules, global rules and vault. Run that printed command.

The occupant census counts an `opencode` process whose working directory is inside the workspace. `opencode serve`, `web` and `acp` servers and OpenCode sessions in other directories are not occupants.

## Not supported yet

`--kind` and `--tier`, plot `service_actions` (tracked in issue `#286`, because OpenCode attaches to a shared background service unless launched standalone and takes inline MCP configuration only through environment variables), and OpenCode as the cross-tool reviewer and diff checker. A later checker adds one checker command beside Claude's and Codex's in the review runner. The launcher and review command refuse these with a message naming this document.

## Recovery and rollback

OpenCode has no hook for the end of a turn, so its worker runs `ikarus hook turn-end` by hand. That checks mail and notes. OpenCode records no compaction count, so the context part is left out.

A launch that stops after the tab opened leaves the worker running. Inspect it with `cd <workspace> && opencode session list` and close the tab yourself, never relaunch over it. To end a worker, `--abandon --tool opencode --handoff <file>` stops it and releases its issue claim. Recovery refuses another tool's workspace or process. `--redispatch --tool opencode` stops the one OpenCode process in the workspace and starts a new session with the new kickoff and the saved model, so the running turn is lost and the task notes carry the work. Retained evidence from the retired tester stays where it was saved and is not automatically deleted.

Rollback is removing `--tool opencode` from use, no Claude or Codex path depends on OpenCode. Worker sessions stay in OpenCode's store, delete one with `opencode session delete <id>`.
