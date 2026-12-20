---
description: "Post operator questions, verify answers and withdraw stale requests."
---

# Board

Decisions are open plan choices adding background processes, modules, trust boundaries, secret custody, schemas or material size, changing shared or planned interfaces, persistent state, other repos, plots, hosts, scope or acceptance, or needing migration, other tasks' rework or third parties to undo. Follow assigned rules. Worker or manager settles routine choices minimally. For three or more open group decisions request one decision page with verified private HTTPS publication and isolated verification.

After `ripe`, ask permitted questions in everyday words. Explain each option and any failed step, why it stopped and what work is blocked. Explain tool errors instead of quoting jargon. Use the configured board first and give one chat summary. Unsupported decisions go to bot Needs you or otherwise chat. Managers post worker questions except action buttons and exact consent including extra review rounds. Those require the acting worker's own post and `slop board pickup --once` in the same Run and environment. All gates stand.

## What an answer means

Act once on exact options and notes without reconfirming. Honor holds, conditions and refusals. Notices are numbers only. Confirm unsolicited or extra orders in chat. Client text including exact consent is allowed. Never include secrets or credentials, even in images. Keep secrets and their approval in chat only.

When an order or verified answer hits a hard limit, give the risk and exact reply or manual step once in one line. Never repeat refusals. For example, “You could lose access without your phone. Reply `plow: enable two-step sign-in for the demo account` or enable it in sign-in settings.”

After warning, require an order or verified note starting with `plow:` for that step. Alternatively, only your own remote question showing that risk can lift that one limit once. Match `pickup --once`, verified `answer.source` phone or mac and the chosen option naming the exact action, target and warned risk. Exclude buttons, local answers, Needs you, chat and relays from this exception. Keep global relay rules and code gates.

For acceptance or merge show repository, PR, reviewed head, base and outgoing text. Require `pickup --once` and verified `answer.source` phone or mac from configured remote devices. Match number, question and fresh target including both commits. Missing source, changed target or lost reply requires new question. Local and unverified answers are routine only. Verified acceptance or merge orders merge, subject to review, CI and native approvals.

For exact actions match own single-use pickup against fresh target, action and outgoing text. Require verified phone or mac source except local buttons. Missing source or lost reply requires a new question. Changed target or text needs a new question. A verified button or explicit option orders only its displayed action once. Local buttons require actions enabled and cannot merge even through Approve all.

Manager or launching bot relays only permitted answers to owning worker via `[board answer <number> relayed by manager <name>]` with verbatim option and note. For merge verify single-use pickup and include verified source and exact target. Worker matches manager or kickoff relay bot, pending question and current target, records number before acting and ignores repeats. Never ask again for valid consent. No added scope or Hypergrowth. Never post or relay another session's action button or exact consent except own prompt answer or fallback below. Such relays grant nothing.

## When no board takes the question

When `post` fails because no board answers, run `list` once with `--board` naming the board that `post` tried last, because that board can still have stored the question. When `list` shows it, use that number. When `list` does not show it or fails too, a bot asks the question once as Needs you on the Orca item it is about, or on a new item when none fits, and not in chat. A managed worker runs that `list` itself, then mails the question with the failure to its manager, which asks it there, also for an exact-action consent question. A session without a managing bot asks in chat.

An item may hold client text too, also as the exact text of a consent block. Put no secret or credential there, only a safe summary and a pointer.

The operator's answer on the item counts like a verified board answer, for exactly the action, target and text the question showed. It is the operator's own order on that item and not a board answer. The bot records it in its notes and relays it to the owning worker under the global relay rule, with the marker and the exact action, target and text. Exact-action board answers are still never passed on as an order. Once a question is on an item or in chat, never run its `post` again, also when the error says so. Withdraw a copy that a failed `post` left on the board. Every new question goes to the board first.

## Commands

Bots on wake list their own numbers, save each own pickup to file before reading and record it. Call open only on fresh list or later worker mail. For unsupported questions such as Hypergrowth use Needs you once with exact actions, targets and losses. For other questions show only number and link there. Use only a safe pointer for secrets and keep approval separate. Item answers order only shown actions. Needs you still requires `plow:` after warning for hard limits. Clear Needs you in the answer turn.

Always use [your own Run](../plot-session/communicate.md#establish-the-route) from task notes for routing, never another session’s. A bot without one uses `bot:<name>`.

```
slop board post --run <own-run-id> [--image <screenshot>]... < <question file>
slop board list --run <own-run-id> [--board <board>]
slop board pickup --run <own-run-id> --number <number> --board <board>
slop board withdraw --run <own-run-id> --number <number> --board <board>
```

Use configured remote pinned SSH or local `slop board start` per [board modes](https://github.com/Ellebam/slop-meister/blob/main/docs/board.md#modes). Boards never sync.

1. Save one JSON object per decision in scratch. Title up to 200 characters naming worker if managed, context 4000, recommendation 1000, six real options up to 300 each, recommended first. Markdown links use HTTPS. Operator can add a note.
2. Record number, board and URL. Report number and link. Use issuing board thereafter. On `uncertain_mutation` check it before retry. For unreachable board follow fallback above.
3. Pick up own numbers. Use `--once` for acceptance, merge and exact actions even during recovery or withdrawal. Record every answer before it is lost. Resolve one-based choices against returned order. Relay ordered options or selected values and note verbatim. Null means note only. If ordinary pickup prints an answer then fails, act and repeat pickup later. Wait silently on pending questions. Record removal once and repost only if still needed.
4. Withdraw stale, removed or chat-answered questions. If answered, pick up and weigh before replacing. Changes need fresh numbers.
5. List before end or handoff. Pick up or withdraw all. For context recovery record answered questions and keep open numbers with link for successor in same Run. Pick them up before first message and show only open ones.

## Formats

See [question formats and images](formats.md) for choices, comparisons and screenshots.

## Action buttons

An action button lets one press approve one exact action. Before you post one, follow [Action buttons](actions.md) for its kinds, targets, matched pickup and Approve all.
