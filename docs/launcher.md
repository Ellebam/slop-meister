# The launcher

The launcher starts each task in its own Git worktree, so many agents work side by side on one or many projects. `task plot-session` prepares the worktree, or a plain directory, with fixed rules, skills and permissions. It opens the worker in Orca with its task and confirms from the session records that the task arrived. The worker runs on Claude Code, Codex, `agy` or OpenCode. Bots use this command for their workers, and you can run it yourself. The [launcher procedure](../assets/skills/launch-agent/SKILL.md) owns launch and recovery commands.

For fresh workers, follow [Choose the worker command](../assets/skills/launch-agent/dispatcher.md#choose-the-worker-command). An unslotted repository spine launch with declared resources refuses before creating a worktree, worker or claim. It may create an issue lock. Run its quoted slot retry with the same repository, name, options and kickoff source. Re-pipe stdin and append original native arguments after `--` when instructed. Their values are not printed. No cleanup or new name is needed. Freeform, directory and redispatch routes remain available.

[Overview](../README.md) · [All documentation](README.md) · [Planet composition](plot-shape.md)

## Contents

- [Choose the tool and model for each role](#choose-the-tool-and-model-for-each-role)
- [Standing order for a model](#standing-order-for-a-model)
- [Transfer a worker](#transfer-a-worker)
- [Take over a worker](#take-over-a-worker)
- [Rust test candidate](#rust-test-candidate)
- [Fixed delivery](#fixed-delivery)
- [How each tool starts](#how-each-tool-starts)
- [File access and trust](#file-access-and-trust)
- [Git in a prepared worktree](#git-in-a-prepared-worktree)
- [Directory sessions](#directory-sessions)
- [Weekly update sessions](#weekly-update-sessions)
- [Recovery](#recovery)
- [Environment controls](#environment-controls)
- [The permission contract](#the-permission-contract)
- [Declared shipping](#declared-shipping)

Use `--host <alias>` for a remote launch. The [remote-dispatch process](remote-dispatch.md) owns SSH setup, remote path semantics, preflight and recovery. The executing host supplies the fixed configuration and keeps delivery evidence.

Fresh launches and slot starts default to Claude Code. Use `--tool` to select another client. Recovery keeps the saved tool unless an operator-ordered `--redispatch --repin` changes it. If the workspace predates that record, specify the tool explicitly.

Launcher options precede the native `--` tail. `--model <name>` selects the model. Without `--model` or a native effort option, a worker starts with the default model and effort of its tool in `assets/spine.toml`. An ordinary redispatch keeps the worker's saved pin while the tool can use it, and an operator-ordered `--redispatch --repin` re-resolves the tool, model, effort, reviewers and gate from current settings. `--kind <kind>` and `--tier default|light <reason>` pick the model tier instead. [Swarm mode](../assets/skills/launch-agent/swarm-mode.md) owns the tiers, the model check and short-term overrides. Delivery reports requested and observed names with evidence. A mismatch succeeds for operator judgment. No observation within 60 seconds exits nonzero with the worker running, so inspect it before recovery.

`--issue <n>` fetches a GitHub issue body. `--issue-id <n>` associates a stdin kickoff with its GitHub issue. `--note <path>` fetches a vault-relative Markdown kickoff. The declaration permits only its task source, and issue association requires a GitHub repository. Use one source with its required mode line. `--issue` and `--note` refuse text on stdin before any write, also with `--preflight`, because that text would be lost. To start with your own text, put it in a file and use `--issue-id <n> < kickoff.md`. The launcher never waits for input here, so an open pipe that has sent nothing by the end of the checks counts as empty. With `--host` that point comes before the request goes to the other host, so its own checks give a slow producer no extra time.

`--managed-by bot:<name>` must name the calling Orca bot. Run it from that bot's workspace and active chat. With `--host`, the sender verifies the bot and the worker host saves the route back to the sender. A redispatch keeps the saved manager, unless that manager [moves the worker to another bot](#transfer-a-worker). The launch result is the manager's readiness notice. See [worker readiness](slots.md#worker-readiness).

`--proof-for <owner>` launches a disposable proof session for a live session on first dispatch, when the operator ordered proof sessions in that owner's conversation. Without an order an owner may launch one, only for the free test and only when support cannot reach the product. The launcher reads the owner's terminal from its launch record, requires it live, and saves it as `proof_owner`. The owner may then drive the session as [Proof sessions](../assets/skills/launch-agent/SKILL.md#proof-sessions) describes. A fresh launch refuses a name whose launch record still points at a live Orca terminal, so a duplicate never replaces an owner's record. A proof session claims no issue and manages no group. Its remote writes are denied, and its deliver helper refuses every push.

## Choose the tool and model for each role

You choose the tool and the model for each role, and you can change them at any time. Three roles work on a task.

| Role | Job |
|---|---|
| `worker` | Plans, builds, and tests the change. |
| `support` | Checks the plan and tests the finished change on its own. |
| `end_reviewer` | Reads the final change again before it ships. You can turn it off. |

Without your setting, `ikarus` uses the built-in choice from [`assets/spine.toml`](../assets/spine.toml).

### Change a role for all new sessions

Edit `~/.config/ikarus/spine.toml`. Create it if missing and run `chmod 600` on it, because the program refuses a file other accounts can write. This example runs `support` on `agy`.

```toml
[profile.default.support]
tool = "agy"
```

Check the result.

```console
$ ikarus spine resolve --plot example-app | jq -c .roles.support
{"effort":"high","model":"gemini-4-neon-high","tier":"default","tool":"agy"}
```

Before this change, that command showed `claude-opus-5-6`. Write `end_reviewer` in place of `support` for the end review. Set `tool`, `model` and `effort` together to name a model yourself. Set `enabled = false` to turn off the end reviewer.

You choose the worker's tool with `--tool` at the start. To change the default model of a tool, for the worker and every other role on it, name the tool.

```toml
[tier.default.claude]
model = "claude-sonnet-5-6"
```

For one project only, give the setting its own name and point the project to it.

```toml
[profile.careful.support]
tool = "codex"

[plot.example-app]
profile = "careful"
```

### Change a role for one session

Add choices before `--` in the start command. Use `--tool` and `--model` for the worker. Use `--set support.tool=codex` for support and `--set end_reviewer.enabled=false` to skip the end review. Add `--preflight` first to see all `roles` without starting anything. `ikarus spine resolve` takes `--tool`, `--kind` and `--set` too, and works outside a worktree.

When a bot starts your workers, tell it which role to change. For a change with an end date, use [short-term overrides](../assets/skills/launch-agent/swarm-mode.md#short-term-overrides).

### When a change counts

A change counts from the next new session. A running session keeps the roles it started with, even when it restarts. Run `ikarus spine explain` inside the session to see them. To give a running worker the new roles, restart it in a new conversation with [`--redispatch --repin`](launcher-recovery.md#re-pin-the-worker-profile).

### What the program refuses

| Setting | Answer | Why |
|---|---|---|
| Light model or effort below high for support or end reviewer | `review requires a strong model for this tool and high effort or above` | A check needs a model that finds the faults of a strong worker. |
| `opencode` as support or end reviewer | `support tool opencode unavailable` or `end_reviewer tool opencode unavailable` | OpenCode can be a worker. The program has no review command for it yet. |
| `model` without `tool` and `effort` | `explicit model needs tool and effort` | The program must know which tool runs the model. |
| Support turned off | `cannot disable support` | Every change gets a second test. |
| Another worker tool in the file than at the start | `profile and client disagree` | Choose the worker's tool with `--tool`. |

## Standing order for a model

`[orders]` in `assets/spine.toml` holds one line per model, such as `claude-opus-5-6 = "Use ultracode."`. The shipped line is empty and adds no order. Each launch and restart puts a set line of the worker's model once into the kickoff, below the Goal block, else below the mode line. A line that the author already wrote moves there. Proof and weekly sessions get it too. Reviews, council runs and the release probe never do.

To switch a line on, change it, add a model (quote a name with a dot) or switch it off with `""`, set it in `~/.config/ikarus/spine.toml`. It counts from the next start on that host. Releases without this setting refuse a file with this table, so upgrade the host and its running workspaces first.

## Transfer a worker

Only the saved manager can move its worker to another registered bot, and only after the worker's turn has ended. If the computer of the saved manager is gone, a bot on the worker's host can [take the worker over](#take-over-a-worker) on the operator's order.

1. The old manager reads its inbox, settles its open board questions for the worker and writes the rest into a new kickoff. Mail already sent to it stays with it.
2. The old manager redispatches the worker from its Home Chat and names the new bot in `--managed-by`, with the same `--host` as before. A bot on another host is `<host>:bot:<name>`, as `orca bot list` shows it.
3. The launcher stops the worker, saves the new manager in the worker's workspace and its companions and starts the worker again. The worker stays on the old manager's stall watch.
4. The new manager runs the launch with `--managed-by bot:<name> --confirm` at once, with `--host` only when the worker runs on another host than the new manager. This puts the worker on its own stall watch.
5. The old manager drops the worker from its stall watch only after the new one has confirmed.

```
ikarus launch <repo> <plot> <name> --redispatch --managed-by bot:<new> < kickoff.md
ikarus launch <repo> <plot> <name> --confirm --managed-by bot:<new>
```

The launcher writes nothing when another bot runs the first command, the new bot is not registered, its host is not in the `bots` group of the `hosts.json` on the worker's host, the turn still runs or the [owner roster](host-meter.md#transfer-planet-ownership) gives the planet a fixed manager. `--preflight` makes the same checks.

When a transfer stops halfway, the old manager runs the first command again. If it is refused because the new manager is already saved, the new manager runs it. It names itself as in step 4, also when the error prints another retry command. The new manager must do this itself, because the host timer does not see a worker after a failed start. The old one watches until the new one confirms, also when the new session runs but was not confirmed.

A plain `--redispatch` never changes the manager and checks no caller, because the host timer uses it. From another host it is refused for a worker that was taken over. The check of the calling bot trusts the chat ID in its environment.

If a restart comes between steps 3 and 4, the old stall watch no longer knows the worker's session, so step 4 should follow at once.

## Take over a worker

When the operator asks for a take-over, a registered bot on the worker's host runs this command at once from its own chat. It does not ask in the chat too, so one press is all the operator does.

```
ikarus launch <repo> <plot> <name> --redispatch --take-over --managed-by bot:<new> < kickoff.md
```

1. The first run checks the worker and posts the question on the remote decision board. It changes nothing on the worker.
2. The operator presses "Take over" on the phone. The answer counts for three hours after the question, for this bot, this workspace and its last start. "Take over" on another device or with a note is a refusal, and the next run asks again. "Leave it" and a question that the operator removed stay a refusal for the three hours. When a check finds that the old manager answers, the launcher removes the question, and a later take-over needs a new press.
3. The bot runs the same command again. It does not pick the answer up, and `ikarus board pickup` refuses to do so while the answer counts.
4. The launcher saves the new manager and `taken` with `from`, `by` and `at` in the worker's `state.json`, puts the worker on the new bot's stall watch and starts it again. No `--confirm` is needed. The kickoff tells the worker not to act on unread mail of the old manager.

The old manager counts as gone only when Orca on its host does not answer a direct call and no connected computer lists that bot. The launcher checks this before the question and again after the answer. A manager that answers keeps its worker, also when its chat is stuck. An unclear error, a manager on the worker's own host, a running turn, a fixed planet manager and a board that cannot be reached are refusals. Each worker needs its own question.

The launcher cannot tell a computer that is off from one that sleeps or has lost its network. The operator judges that. A process of the same user can still edit `state.json` directly, so this protects against mistakes and not against a hostile program.

When the old computer is back, its commands for this worker are refused with the bot and the time of the take-over, also a restart without a manager name. `ikarus worker status --json` shows `taken`. The old manager reads it before it acts on old mail of that worker, because its mail, claims and terminal input are not blocked. The new manager gives the worker back with a [transfer](#transfer-a-worker), which removes `taken`.

## Rust test candidate

Use a disposable home for the [Rust launch and Git checks](launcher-native.md#rust-test-candidate).

Rust workers with shipping permission need a reviewed gate before launch. Run `ikarus doctor` on the executing host to see tool gaps. Use the same launch arguments with `--preflight` to check the selected depth, gate programs and [worker checklist](slots.md#worker-readiness). A confirmed Rust proof launch binds the independent Run to the live owner. Use the [receipt and delivery commands](testing-rust.md#prove-a-delivery) to submit observations and check all repositories.

## Fixed delivery

Startup prepares local inboxes and delivers the invoking checkout's configuration, fixed for the session's life unless the operator orders a [rule reload](launcher-recovery.md#reload-rules). A failed inbox setup adds a fixed notice to the end of the session's first prompt, and delivery confirmation accepts exactly that notice.

- `ikarus install` writes each tool's planet and permission paragraph as regular root `AGENTS.md` and `CLAUDE.md` files. Codex uses a 65,536-byte instruction limit.
- It copies the skills and native settings into `.claude`, `.codex` and `.agents`, replacing whatever agent configuration the repository carried there, including `.mcp.json` and tracked nested native namespaces.
- Taskfiles, Makefiles, scripts, ordinary documents and nested instruction files stay editable. Native launch controls keep nested instruction files from being loaded.
- Original configuration stays in Git history and the upstream checkout. Installation excludes the upstream checkout and vault.

New worktrees exclude root `*-NOTES.md` files. Ikarus's `.gitignore` covers clones. Planet ignore rules can override exclusion, and `git add -f` can stage notes.

The home layer installs Claude's skill hooks and status line from `assets/home/claude/`.

## How each tool starts

[Native worker startup](launcher-native.md) owns the client arguments, delivery evidence, protected selectors and write-tool preflight. Existing model, effort and disable-only options remain available. Every Claude start reads the [Claude account](claude-accounts.md) selected in Orca again.

Fresh workers, proof sessions, dispatchers and guided reviewers default to [full permission](permissions.md). To opt out for a planet, set `permissions.claude.slopmeister.mode = "ask-first"` in the host or overlay `config.toml`, replacing the tool and planet names as needed. Redispatch keeps its saved mode. A manager bot gets its helper rules from its rendered [bot settings](orca.md#bots). An optional standalone dispatcher keeps its full MCP surface, its delivered `autoMode.allow` for operator-requested launches and automatic context recovery, and its Claude launch and removal helper rules ([role rules](permissions.md)). Follow the delivered agreement for launch authority.

Workers receive [browser-login](browser-login.md) without a native browser flag.

## File access and trust

The primary task branch starts at the target checkout’s current HEAD. The operator or dispatcher must refresh that checkout before launch when the task requires a current upstream base. See [session repositories](launcher-recovery.md#repositories) for initial and later additions. Companions use the existing workspace access and planet rules.

Where a vault is set up, every launch grants file access to the vault selected by `SLOPMEISTER_VAULT`, defaulting to `~/.slopmeister/vault`. Without one, the launch grants no vault folder. A Ikarus worker also gets the Ikarus checkout it was launched for, and a standalone dispatcher gets the invoking checkout. Claude receives grants in `.claude/access-settings.json` (`permissions.additionalDirectories`), Codex receives `writable_roots` in `.codex/config.toml`, and `agy` receives `read_file`/`write_file` allow rules in its inline `--settings` (never `--add-dir`). A grant is file access, never permission to load vault configuration as instructions.

Each workspace gets `.slopmeister-tmp` with mode 700. Every tool uses it as `TMPDIR`. `CLAUDE_CODE_TMPDIR` names it too, because Claude Code on macOS ignores `TMPDIR` for its own scratch folder. Claude and Codex grant that path instead of shared temporary roots. Codex also excludes implicit temporary grants and allows writes to the [task's gate folder](testing-rust.md#prove-a-delivery) outside the worktree.

Use a private scratch root outside a Git checkout for directory sessions. See [test cleanup](testing.md#test-files-and-cleanup).

Before opening a terminal, the launcher trusts the root each tool uses:

| Session | Claude trusts | Codex trusts | `agy` trusts |
|---|---|---|---|
| Repository worktree | The main checkout, which covers its worktrees | The main checkout | Only the worktree, passed inline via `--settings` (`trustedWorkspaces`) |
| Directory session | `~/.slopmeister/sessions` | The session directory itself (Codex matches exact paths only) | Only the session directory, passed inline via `--settings` (`trustedWorkspaces`) |

Native stores use Claude's `hasTrustDialogAccepted` or Codex's `trust_level`. The launcher checks the identity file destination and the transcript directory before opening a worker terminal. Claude's `projects` directory may link to a directory you own that other users cannot write. Links inside the scan tree stop launch. Confirmation still requires matching native session evidence.

For Codex the launcher compares the workspace hook file with the two commands generated for its pinned binary. It adds trust for those exact guard and notice hashes at that path. On an explicit upgrade it updates only its own registrations that match an earlier pinned binary of this workspace. Modified files, disabled or conflicting registrations and unsafe trust store writes stop launch. Review conflicts in `/hooks` before retrying.

## Git in a prepared worktree

The delivered agreement governs Git authority. `commit = "allow"` grants standing permission to commit. Denied commit permission requires your exact order for any commit-producing command, including `commit`, `merge`, `rebase`, `cherry-pick`, `revert`, `am` and `pull`. Follow the agreement's shipping rules for a direct push, and use the [deliver skill](../assets/skills/deliver/SKILL.md) for delivery through its fixed helper. An ask-first session sends a direct push and a denied commit-producing command to the reviewer. A session with full permission applies those rules without a routine client prompt. If the client asks for approval, answer that request separately. One approval leaves saved permissions intact. Git itself runs with your account's rights. [OpenCode](opencode.md#worker) and [agy](agy.md#global-settings) refuse instead of asking.

Git selects the name, email, signing key and signing format for each checkout. An `includeIf "gitdir:..."` rule matches the Git directory. A companion worktree can sit inside the primary worktree and still use its own repository’s identity. Run [`ikarus doctor` in each worktree](launcher-native.md#rust-test-candidate) to check `git:identity` and `git:signing`.

Launch and delivery leave global Git configuration unchanged. The launcher sets no `GIT_AUTHOR_*` or `GIT_COMMITTER_*` overrides. Ikarus installs no Git hooks. Repository hooks run normally. A signature identifies the signing key. It grants no approval.

**Delivery hygiene.** Worktree-local `core.excludesFile` keeps the global ignore rules and hides delivered agreements, `.claude`, `.codex`, `.agents`, `.mcp.json`, root notes and slot allocation from `git status` and `git add -A`. `skip-worktree` hides replaced tracked files. None of this stops `git add -f`, so the deliver helper separately checks every commit since the launch that the remote default branch lacks. Under a delivered root it refuses launcher text, an old text from the file's history, a file the project does not track and a removed project file, and it names the commit. A line of the delivered copy with three or more words that the project's own file lacks counts as launcher text. Another change to the project's own tracked file passes, and so does newer tracked configuration from the default branch. A later merge, reset or checkout can write tracked configuration back under a delivered root. Redispatch and `ikarus workspace check` then delete each such file that the launch left out and that still equals HEAD and the index, in every member. An edited or staged file and a link that leaves the repository refuse with nothing deleted. A merge that replaces a delivered file also refuses, names the file and needs a new launch. With `--verify-only`, as the deliver helper runs it, the check deletes nothing and refuses. A delivered folder that Git removed with its last tracked file passes. `ikarus install drift` only reports such an entry as drift and writes nothing. A session keeps its delivered settings when a merge changes them in the checkout. Some changes of settings inside the session can still read the file again. The next workspace check refuses it. The only shared changes are `extensions.worktreeConfig` and one `/.worktrees/` line in the repository exclusion, and they may outlive the worktree. Preparation refuses incompatible shared Git settings before writing anything.

## Directory sessions

`--directory` starts a Git-free session in `~/.slopmeister/sessions/<name>` with the planet, its skills and an empty `<name>-NOTES.md`. Orca shows it as its own folder workspace named after the session, on the host where it runs, and redispatch reuses that workspace. Competing ancestor configuration refuses preparation. Empty regular native control directories are allowed. Files, nonempty directories and non-global symlinks refuse. Cleanup removes the session directory. A later launch removes its kickoff, command file and trust entry.

Remove retired worktrees and directory sessions through [workspace removal](workspace-removal.md). It checks ownership and handles locked service-action trees.

## Weekly update sessions

Recurring dependency updates and recaps run as ordinary launched sessions. Follow [weekly sessions](weekly-sessions.md) for the schedule and the report.

## Recovery

A normal delivery report requires a saved, confirmed launcher identity. `worker running, launcher identity unconfirmed` exits nonzero. Inspect the worker and its evidence before recovery.

Follow [launcher recovery](launcher-recovery.md) for abandonment, redispatch, rule reload and failed-launch safeguards.

## Environment controls

`PLOT_SESSION_NO_LAUNCH=1` and `DISPATCH_NO_LAUNCH=1` prepare without launching. Both default to unset.

`PLOT_SESSION_STATE_DIR` selects launcher evidence, defaulting to the main checkout's `tmp/plot-session`. `DISPATCH_STATE_DIR` selects dispatcher kickoffs, defaulting to the invoking checkout's `tmp/dispatch`.

`PLOT_SESSION_WORKTREE_FILE`, unset by default, selects an existing regular slot allocation file to copy. Redispatch refuses it.

`PLOT_SESSION_ORCA` selects Orca, defaulting to `/usr/bin/orca-ide` on Linux or `/Applications/Orca.app/Contents/Resources/bin/orca` on macOS.

## The permission contract

[Permission contract](permissions.md) owns central decisions, native translations, global restriction delivery and their limits.

## Declared shipping

At launch, `--push-branch <main-checkout> <branch>` sets a repository’s shipping destination. For a registered companion, `repository add --workspace <primary> --repo <main-checkout> --push-branch <branch>` changes it while the worker runs. Redispatch keeps the recorded branch. [Shipping from a saved repository](launcher-recovery.md#shipping-from-a-saved-repository) describes the permission and remote checks.
