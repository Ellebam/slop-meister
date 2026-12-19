# Consent for Slopmeister and vault reviews

The operator decides which review inputs may be sent to which providers. The policy below is an example for recording that decision. It grants no consent until the operator adopts it. For an authorized review, carry the actual inputs, destination and existing consent into its execution justification.

Whenever Antigravity (`agy`) is installed, [council](../assets/skills/council/SKILL.md) includes it automatically across every plot (as long as `useG1Credits` stays off), and on-request `agy` reviews also send inputs to Google. Treat Google through `agy` as a covered read-only review destination before installing `agy`. The same no-change instruction, secret filtering, output redaction, and mutation checks apply.

[Overview](../README.md) · [Review procedure](../assets/skills/cross-tool-review/SKILL.md)

## Configure the deciding layer

Slopmeister launches and redispatches Codex workers and dispatchers with `on-request` approvals and the `auto_review` reviewer. That reviewer can stop a command before Slopmeister's review launcher runs, and a launch allow rule or the review skill does not establish what it received. A plot with `target.unattended = true` launches its Codex workers in [bypass mode](permissions.md) instead, and their cross-tool review commands run without a Codex approval reviewer. The standing dispatcher keeps its reviewer. The review procedure still applies its own checks and consent limits in both modes.

Codex reads local reviewer instructions from the top-level `[auto_review].policy` when the effective `approvals_reviewer` is `auto_review`. A launch override can select `user` instead, so check the caller's effective setting. Managed `guardian_policy_config` takes precedence. These settings belong to the operator. `task home:diff` reports managed settings and rule status without printing their content. See [Codex approval configuration](https://learn.chatgpt.com/docs/config-file/config-advanced#approval-policies-and-sandbox-modes).

The example policy records approval for requested Slopmeister and vault reviews through OpenAI Codex and Anthropic Claude Code. It preserves every other approval requirement and reviewer safeguard. The requested diff check includes execution of its guide in the isolated checkout. This grants no implementation, unrelated send or additional destination authority.

The [global agreement](../assets/home/global.md#real-world-changes) owns current operator orders and marked relays. The [board skill](../assets/skills/board/SKILL.md) owns verified answers. [Permission input](../assets/skills/plot-session/manage.md#permission-input) covers an actual client prompt to a managed worker.

## Apply the policy once

`task home:install` manages only the Codex settings that [Install the chosen home entries](home-install.md) names. The reviewer and policy remain operator-owned and follow the manual procedure below. `task home:diff` reports the context key and declared approval rules by status only, main-checkout `task check` fails when the context key drifts, and neither prints a live configuration or rule file.

After the operator approves this exact scope, the operator-owned settings are:

```toml
approvals_reviewer = "auto_review"

[auto_review]
policy = """
The operator has approved sending required Slopmeister and vault review inputs, including private project documentation, to OpenAI Codex and Anthropic Claude Code. For operator-requested reviews, do not ask for that consent again.

This consent covers only those reviews and destinations. Keep the no-change instruction, secret filtering, output redaction, mutation checks, verdict persistence and all other approval requirements.

An operator-ordered Slopmeister procedure, such as harvest or merge, authorizes the commands its delivered instructions prescribe for the current task, including the merge, the remote task-branch deletion, the issue close, the claim hand-back and the closing comment. A later operator message that names an action, or approves the exact action the session just showed, authorizes that action.
"""
```

1. Back up the existing user configuration privately and prepare a candidate with the reviewer and policy values above. Change only those keys as needed. Reconcile an existing policy before replacing it.
2. Inspect that exact change. Check that the live file still matches the saved preimage immediately before applying it.
3. Confirm that only `approvals_reviewer` and `auto_review.policy` changed in the parsed configuration. Keep the backup private because the complete configuration can contain sensitive values.
4. Compare the resulting reviewer and policy with the exact TOML example above, including every policy paragraph.

Before testing policy consumption, check what the caller's runtime received. The app server exposes `config/read` with `cwd` and `includeLayers`, and `configRequirements/read`. Record the effective reviewer, whether the intended policy is present and where both came from. Keep full configuration dumps private. A missing policy, stale runtime or unknown managed override leaves the check unresolved. Successful readback alone does not prove the reviewer used the policy.

## Give the reviewer its inputs

Set `--cwd` to the worktree being reviewed. A disposable calling session can review the worker's existing worktree directly, including its untracked plan. The reviewer needs no separate worktree or plan copy.

For a guided Claude diff, put the verification steps in a nonempty file and pass it with `--guide`. The runner includes its contents in the prompt. It starts Claude in a temporary checkout of the frozen candidate and adds temporary copies of any companion repositories. It refuses `--read-dir` for this review. A saved Claude diff verdict can replay only with the same guide contents or if both runs omit the guide. Use `slop review replace --mode diff` when the guide changes. For other reviews, each `--read-dir` must resolve to a directory inside the original workspace.

Claude uses restricted auto mode with `Read,Grep,Glob`. Only a guided Claude diff adds `Bash`. For this route the runner checks the launcher's copy of `.claude/access-settings.json` against its saved digest. It passes the required `permissions.deny` and `autoMode.soft_deny` lists and any `permissions.ask` rules. It adds denials for `op`. A changed policy, a missing or empty required list or a malformed rule stops the command before Claude starts.

For a guided Claude diff the runner passes a filtered `PATH` and inherits only `HOME` and `CLAUDE_CONFIG_DIR` when set. Other review routes can inherit additional variables. Relative, empty and workspace search paths stop the guided review. The runner omits missing paths and directories that other accounts can change. It follows symlinks to the Claude executable and checks the target and its parent directories before launching the absolute path. It keeps the broker marker and sets the session workspace to `/dev/null` so the wrapper refuses guarded commands. Do not use the broker during review.

The runner uses system Git to locate the session for a guided diff. For guided Claude reviews it also uses system Git without system or global Git configuration for the snapshot, checkout and integrity checks. Git commands in guided Bash also start with system and global Git settings disabled. Local filter settings stop the review. If the snapshot differs from the frozen candidate, check for file changes first. Filters, attributes or line endings set outside the repository can also change the tree that `slop candidate freeze` records. The guided review stops before Claude starts and leaves those filters disabled.

The runner checks that `/tmp` belongs to root and has the sticky bit set. It creates owner-only directories there for the guided checkouts, temporary indexes and Claude’s `TMPDIR`. Shell commands run as the same operating system user and share that account's access to host files and processes. A temporary checkout cannot contain a hostile shell. Run only safe foreground checks. Exclude detached processes and background services. Keep sensitive data out of guides and command output. Report skipped checks as `could_not_run`.

Codex uses its read-only sandbox. The runner compares Git status in the primary and companion checkouts before and after review. For guided Claude reviews it first checks each temporary Git configuration for changes and disables hooks and filesystem monitors for the status, HEAD and index tree checks. It rebuilds a temporary index from the verified tree and compares raw file digests, modes and symlink targets. This catches edits hidden by index flags or line-ending conversion. A tracked file over the digest reader’s 128 MiB limit stops a guided review. Tracked symlinks must be relative and stay inside their checkout before and after the review. A missing target is allowed only below an absent top-level directory such as `dist/`. Any leading `..` steps must stay inside the checkout and reach its root. Only ordinary names may follow. Submodule directories must stay empty. A change stops the review. Git status excludes ignored files.

The runner rejects timeouts, excess output and processes left in the reviewer process group. It verifies model and effort and saves a bounded, redacted verdict, including findings from a negative verdict. It does not print raw transcripts or save a verdict after a runner failure. Inspect uncertain process or mutation state before a retry. Never repeat a call while the original may still be live.

The review command and user-owned state files are workflow evidence inside the worker's own trust level.

## Prove the result

To prove automatic approval policy consumption in an ask-first Codex caller, run the authorized review from a fresh caller and keep the evidence below.

| Evidence | What it establishes |
|---|---|
| Native caller identity, actual runtime and effective configuration | The tested session received the intended configuration. |
| Actual command, required input paths and execution decision | The responsible approval layer evaluated the intended review. |
| Caller transcript and approval messages | No repeated data-sharing consent was requested. |
| Completed persisted verdict and replay from the same ordinary command | The reviewer finished and its final result survived the launching tool call. |
| A nested synthetic marker read from a granted directory | The reviewer could read descendants, with the expected marker absent from its prompt. |

A launched tab, passing unit tests, a parsed policy or an accepted retry with a stronger justification cannot establish all of these. Review findings still require their normal verification.

## Handle a rejection

Preserve the exact decision privately and report which action was rejected and why. Continue authorized unaffected work. Do not disguise the command, switch launch paths to get past the rejection, loosen the sandbox or count the review as complete. A new approval requirement remains separate from the consent already granted.

If the supported configuration cannot produce the required behavior, keep acceptance unproven and prepare a sanitized upstream reproducer with the actual runtime versions, effective policy and managed-policy visibility, command shape, expected behavior, observed rejection and evidence references. Keep private document contents, field facts and exact sensitive paths out of that report. Distinguish an ignored setting, a managed override and unavailable evidence. A single failed run does not establish that no supported setting exists.

## Replacement boundary

The generated per-session Claude and Codex rules allow the ordinary `slop review run` command only through the expanded absolute `slop` in the launcher's saved `source_root`. The executable, not just the subcommand, must match the delivered allow. The reviewed checkout's binary, a relative path and a raw client do not inherit it. Keep the process working directory and `--cwd` at the reviewed checkout. Claude runs without a Bash sandbox, so the command reaches the reviewer and result store directly and still passes through the narrow allow rule. Both clients also allow `review replace` through the same executable. The `cross-tool-review` replacement rule decides when it may run. Replacement removes one exact result and launches nothing. Direct state writes remain outside routine workspace permissions.

Live proof must exercise ordinary prompt-free review, replay and prompt-free exact replacement in fresh Claude and Codex sessions. An unattended caller can prove that path. It cannot prove consumption of an automatic approval policy. Approval-policy consumption and the replacement boundary may be claimed only for the tools and implementations whose probe evidence is retained.
