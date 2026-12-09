# Native worker startup

[Launcher contract](launcher.md) · [Native write actions](service-actions-native.md)

## How each tool starts

| Tool | Start | Delivery proof |
|---|---|---|
| Claude Code, the default | `--remote-control=<name>` so the phone can reach it, `-n <name>` for the prompt box and `/resume` picker, a pinned `--session-id`, `--strict-mcp-config` with the selected native writers, the plot through `--append-system-prompt-file`, `--setting-sources user,project` to skip local settings, and protected settings through `--settings`. | The kickoff as a user message in the transcript under the selected Claude store's `projects/`. The store is `~/.claude` unless `CLAUDE_CONFIG_DIR` is set or a Claude account is selected in [Orca](claude-accounts.md). Every start reads that selection again. |
| Codex, `--tool codex` | A standalone `--no-daemon` process with the launcher's pinned `CODEX_HOME`, at the prepared root with `project_root_markers=["AGENTS.md"]` and no fallback instruction files. Codex has no name flag, so the session name is the kickoff's first line. | The kickoff in the rollout under `$CODEX_HOME/sessions/`. The report prints a matching resume command. |
| OpenCode, `--tool opencode` | The kickoff as `--prompt`, Claude-compatibility files off, permission rules passed inline. No extra tool arguments, no trust store. `--redispatch` keeps the saved model. | `opencode export` of the one session carrying the kickoff. See [OpenCode](opencode.md). |
| agy, `--tool agy` | The kickoff as `-i`, permission rules and the workspace's trust passed inline through `--settings`, granted roots as file rules instead of added folders. No extra tool arguments. `--redispatch` keeps the saved model, `--abandon` stops the agy process. | agy's own store, the one conversation of the workspace carrying the kickoff. See [Antigravity CLI](agy.md). |

Claude also excludes memory discovery under the workspace and granted roots through `claudeMdExcludes`. Codex has no strict MCP switch, so turn off unused user-scope servers in `~/.codex/config.toml` with `enabled = false`, and on the Claude side remove them with `claude mcp remove <name> -s user`. The launcher refuses native tail arguments that would override these controls, the working directory, session identity, tool selection, hosting or configuration sources. Repository paths must name the actual root. A symlink to that root is accepted, but a nested directory is refused before allocation.

A Claude session runs in auto permission mode by default and never with the Bash sandbox. [Permissions](permissions.md) covers the unattended opt-in and the standing dispatcher. The dispatcher keeps its full MCP surface. Its delivered `autoMode.allow` permits an operator-requested launch and the narrowly bounded [automatic context recovery](launcher-recovery.md). A dispatcher Claude session also runs its launch and removal helpers by [role rule](permissions.md). A manager bot gets its helper rules from its rendered [bot settings](orca.md#bots). Other launch and native approval requirements remain.

## Native write startup

Immediately before opening the worker terminal, the launcher starts enabled required writers through the selected client's native protocol. This makes no model request and invokes no service action. Optional servers alone do not trigger it. Explicit disable-only settings remain effective, and OpenCode keeps its existing route.

Codex receives each complete delivered server definition after the accepted configuration tail, so the tail cannot widen it. An accepted disable follows the pins. The preflight uses the same definitions, approval settings and selected client home. Its ephemeral thread request supplies no trust-mutating cwd. Claude uses the delivered settings and strict server file. Preflight strips Orca identity variables so it cannot appear as the worker.

Protocol reads have a shared sixty-second deadline and bounded frames. Cleanup retains the unreaped process-group leader until its children are stopped. A failed startup opens no worker. If cleanup cannot be verified, the launcher retains the workspace and slot resources. Diagnose the named client/tool failure before retrying the saved session with `--redispatch`.

Launch, redispatch and the printed resume command pin the complete definition of each required server. Preflight runs before closing the predecessor. Resume commands keep the accepted configuration overrides and the session's routes.
