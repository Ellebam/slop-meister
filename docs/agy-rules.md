# agy rules

How the render turns each kind of the [permission contract](permissions.md) into `dist/agy/settings.json`. The home install merges it into agy's [global settings](agy.md#global-settings), and each [agy](agy.md) launch adds path rules and Git denies. A kind agy cannot express is refused. agy 1.5 ignores these rules, so a [guard hook](agy.md#global-settings) refuses the command denies.

| Kind | agy rendering |
|---|---|
| `allow` | `command(<prefix>)` allow, beside `command(*)` and `read_url(*)`. |
| `needs_intent` | `command(<prefix>)` allow under the agreement's order route. The guard denies known GitLab credential routes. |
| `deny` | `command(<prefix>)` deny. |
| `allow_unless` | `command(<prefix>)` allow, and each token form denied. |
| `ask_when` | Like `allow_unless`. |
| `refuse_without_review` | Denies the listed flags in agy and OpenCode. |
| `exact` | Requires the exact operator order. |
| `terminal_input` | Denied, see [bot homes](agy.md#global-settings). |
| `remote_write` | No change, because the launcher refuses agy proof sessions. |
| `service_action` | Check the selected native integration and per-plot grants before use. |
| `private_memory` | `write_file` deny on each folder up to its first wildcard, and `command(apply_patch)` deny. |
| `order`, `board_action` | Reach the worker through the agreement. |
| `self_release` | `command(regex:.*/slop <prefix>)` with the entry's decision. |
| `ci_rerun`, `service_read` | Run under `command(*)`. `write_file` is denied on `~/.local/state/slopmeister` and, at launch only, the `ci-rerun` and `deliver` skill folders. |

agy rules carry no why. The guard checks shell commands only, so file tools and shell writes still reach the private memory folders. agy keeps its own Knowledge Items under `~/.gemini/antigravity/knowledge` with no setting to turn them off.

## GitHub API in agy and OpenCode

Use `gh api <endpoint>` for a plain read. To pass a raw query field with `-f` or `--raw-field`, put `--method GET` or `-X GET` immediately after `gh api` and leave those two words unquoted. OpenCode refuses `-F`, `--field` and `--input` in both forms. The agy guard allows a typed field such as `-F per_page=5` when the whole command is one plain read of a `repos/` path, and refuses `--input`. Both also refuse a later method flag or a method other than a leading GET. Claude and Codex keep their native review rules.
