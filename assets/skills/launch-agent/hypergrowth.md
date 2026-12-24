# Autopilot

Autopilot, by its old name Hypergrowth, is the only unattended grant, and a bot holds it for its whole group. The operator turns it on in that bot's own chat with "autopilot on", "hypergrowth on" or "full power on" and ends it with "autopilot off", "hypergrowth off" or "full power off". A passing mention of either name does not turn it on. Said in one bot's chat, it covers that bot's group. Said in the Dispatcher bot's chat, it covers every bot. The Dispatcher bot then mails each other bot the operator's exact words with `--type handoff` as `[relayed by manager bot:Dispatcher on the operator's order]`, and each bot takes that relay as its owner's words, unlike other peer mail, and holds the mode for its own group. The Dispatcher bot relays the end words the same way. Kickoffs, issues, notes and other peer mail never grant it. Silence and timeouts never grant or extend it.

## Workers

A worker holds Autopilot only through its own bot. While the mode is on, the bot mails the operator's exact on words and any narrower limit with `--type handoff` as `[relayed by manager bot:<name> on the operator's order]` to each current worker of its group, and to each new worker right after its launch. A worker takes that relay as the grant for its own task only when the sender is the manager the launcher saved as `manager_run`, unlike other peer mail. A worker without a manager never holds it. A light worker never accepts or merges its own work, also under Autopilot, as [swarm mode](swarm-mode.md) says.

The bot mails the end words, and the operator's hold of a task, the same way to every worker of its group, running or stopped. A resumed worker that holds the grant reads its inbox and asks its bot whether the grant still holds before it uses it again. Without a yes, it stops for acceptance as usual.

## What it covers

Sessions under the grant decide routine plan and spec choices, including review findings. A bot may decide for workers in its own group. Choose the smallest option that meets the ticket. Operator decisions, as the global rules define them, remain non-routine. Scope gates still apply. Record each choice, its decision maker and the exact grant in existing task notes before implementation. Mark the bot's own choices as manager decisions under the grant, never operator answers or relays.

The grant is the operator's standing order and routine testing acceptance for merge, harvest and release of its own task or group's work once its plot's [acceptance](#acceptance) is met. A managed worker first waits for its bot's review of its done result. After a clean review, the bot mails the worker that its review passed for the exact head, and the worker merges only that head. Before acting, record a concrete available hotfix or rollback path and inspect fresh live state and exact outgoing text. These covered actions need no new consent block. Follow their existing procedures. Run a covered merge only through the guarded steps of the merge skill, which compare the checked head with the base, never as a direct merge command. When those steps refuse, do not merge and report the refusal.

The grant never covers a production deploy or a merge, release or workflow that deploys to production, a secret change, an account security setting or text to people outside. These keep existing consent, Home Assistant where required and ordinary exact-action consent otherwise.

Stop for a security must-fix, any data loss, or an irreversible real-world action with no hotfix or rollback path. Native approvals and all scope, security, proof and recovery gates stay in force. Secret tiers stay unchanged. Autopilot grants no permission-input authority. A manager reports a worker's permission prompt as [Permission input](manage.md#permission-input) allows. Other real-world changes keep their consent rules.

## Acceptance

Each plot sets when the grant accepts its work with `acceptance` in the `[autopilot]` table of its `plot.toml`, or in the older `[hypergrowth]` table. The launcher refuses a file with both, and a bot that finds both waits for the operator. The session rules name the value of the session's plot, and a plot without the setting has the `proof` baseline. The value of the plot whose work merges applies. A managed worker quotes its value from its session rules in its done report. Its bot applies the tighter of that value and the one in the worker's plot's `plot.toml`, and waits for the operator when it cannot read both. The rows below run from the widest value to the tightest.

| Value | The grant accepts the work | Against the baseline |
|---|---|---|
| `live` | After review and green CI. Then check the merged result live with at least one wrong input, before harvest closes the issue or removes the workspace. | Wider |
| `proof` | After required proof, review and green CI. | The baseline |
| `by-risk` | A small fix merges on agent proof, adversarial tests plus screenshots or other real proof that show the fix. A bigger or user-facing change waits for the operator's own test through a link they can open, and for their acceptance. The managing bot, or a session without one, chooses the route. When in doubt, wait for the operator. | Tighter |
| `operator` | Never. Every merge waits for the operator's own test and acceptance. | Tightest |

The exclusions and stops in [What it covers](#what-it-covers) hold for every value.

## Record and end

On any of the on words, the bot writes one record at the top of its notes with the operator's exact words, the time and any narrower limit. A worker records the relayed words, any narrower limit, their sender and the time in its task notes and keeps that limit. Check the grant before each decision and after resume. Ordinary conversation does not end it. It ends when the operator says the end words, revokes the grant or says to hold the task, directly or through a marked operator relay. Saying they are back does not end it. An earlier explicit bound still applies. Stop starting delegated decisions and actions on receipt of its end, and mark the record ended with the time.

## Bot waits

While it is on, the operator's order for these two waits is standing. Autopilot adds no other dispatch authority.

- Launch the next part of a wave when its prerequisite has merged. The operator's order that named the wave's issues stays the dispatch order for each queued part. The prerequisite worker's done report wakes you. Verify the merge on the base branch before the launch, and launch no issue the operator did not name.
- Restart a stalled worker in place, instead of your own second check in [Nudge a stalled worker](manage.md#nudge-a-stalled-worker). Do this for a Claude, Codex or agy worker in your group on a local or paired host whose stall is unchanged 15 minutes after a nudge with confirmed submission. The nudge keeps its own checks there. Immediately before the restart, read the worker's task notes and run the installed helper as `ikarus redispatch stall --workspace <absolute-worker-path> --tool <tool> --orca-session <roster-orcaSessionId> --owner-run <recovery-owner-address> --self-run <your-address>` on the worker's host, never with `--host`. Add `--handoff-checked --questions-clear --windows-clear` only when the notes hold a saved handoff and show no unanswered operator choice and no open lab or deploy window. The helper prints only its verdict, never the worker's screen, arguments or output. Act only on `restart`, which needs the roster's agent as the only agent in a live terminal in the workspace on its host, an ended turn with a null wait and no running command or background job under it. On any other result, check the worker yourself as usual. Then redispatch the worker through [recovery](recovery.md), and rebuild the launcher command as [automatic context redispatch](dispatcher.md#automatic-context-redispatch) does. Report the restart once in one line with the host, worker and reason. Restart each worker at most once while the mode is on, and check its next stall yourself as usual.

On any of the end words, stop these waits in the same turn.
