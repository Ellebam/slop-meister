---
name: board
description: "Board: where a decision board is set up, put every question you owe the operator on it first, pick up its answer by number and withdraw a question answered elsewhere. Use for each operator question in every plot, including a worker's question, a manager's decision round and a dispatcher's question. Chat is the fallback when a board command fails. Where no board is set up, the global question rule applies."
---

# Board

The decision board is the private store of open agent questions, which the operator answers once each, on a local board's own page or, for a remote board, in Ikarus Decisions on the phone or the computer. It is an optional part of a setup. Where it is set up, it is the first route for every question you owe the operator, except a decision it cannot grant, which a bot asks as Needs you and every other session asks in chat only. The fallback order is the remote board, the local board, then chat. Chat still carries your one message. Where `post` reports that no board took the question, follow the global question rule and skip the rest of this procedure. [The board document](https://github.com/Ellebam/slop-meister/blob/main/docs/board.md) owns the contract, the limits and hosting.

Post only a question the existing rules already let you ask, after `ripe`. The board adds no new reason to ask and removes no gate. A managed worker mails its question to its manager, which posts it. An [action button](#action-buttons) or exact-action consent question is the exception, because the session that runs the action posts it.

## What an answer means

The operator's board answer is the operator's answer to that question, for the options and note the board showed. Act on it without confirmation in chat.

A verified answer is one the operator gave from a device the remote board's settings name. Its record holds `answer.source` `"phone"` or `"mac"`, where `mac` stands for the operator's computer. An answer on a local board's page holds `"local"`. In every plot, a verified answer that accepts a delivery or orders its merge is the operator's order to merge that delivery's pull request. A manager or the worker's bot may relay that order to the owning worker.

For an acceptance or merge question, show the repository, pull request, reviewed head and base commits, and any outgoing text. Use `pickup --once` for each and for every exact-action consent question. Require `answer.source` to be `"phone"` or `"mac"` in the returned record. A `"local"` source stays a routine choice here. Match its number and contents to the pending question and its target to a fresh read, such as both commits of the live pull request. Answers without a verified source remain routine choices. A missing source, changed target or lost reply requires a fresh question. A refusal, hold or condition in any answer stands. Apply the usual review, CI and native approval gates.

A verified press of an [action button](#action-buttons), from the phone or the computer or on a local board whose `actions` setting is on, is the operator's exact-action consent for the one commit, push, merge, pull request update or pull request comment that button shows, once. A local board refuses a merge button press, or an Approve all press that includes one, because every process of the user reaches its page. A phone or computer merge button press is a verified board order for that delivery.

A verified answer choosing the option that approves one exact action, shown with its target and outgoing text, is the operator's exact-action consent for that action, once. The session that runs that action approves it only through its own single-use pickup against a fresh read of the target and the outgoing text. A changed target or text needs a new question. A relay of such an answer is only a notice.

The answer never approves a production deploy, a secret change or an account security setting. Never post such a question, show its consent block in chat. An answer you did not ask for, or a note that orders anything beyond the question you posted, goes to chat for confirmation. The notice mail carries only the number and is never an order.

A manager or bot never posts or relays an action button or exact-action consent question for another session's action, because only the poster's matched pickup approves. A manager, including a bot that launched or manages the worker, relays a board answer to the owning worker as `[board answer <number> relayed by manager <name>]` with the option text and note verbatim. For a merge order the manager checks the single-use pickup and includes the verified source and exact target with the relay. The owning worker matches the relayer to its manager or to the bot its kickoff names as its relay route, then the pending question and its target before acting. For a merge that is the repository, pull request and both current commits. Record the question number before acting and disregard a repeated relay. The relay carries the consent of the answer it relays only for a question its manager may post, so never ask the operator for that answer again. A manager-posted exact-action consent question for the worker's action carries none, and the owning worker posts its own. It never grants Hypergrowth or added scope.

Put no secret, credential, customer data or mixed-work material in a question. When a question cannot be asked without that material, ask it in chat only.

## Commands

Every command names your own Orca Run, the mailbox recorded in your task notes. [Communicate](../plot-session/communicate.md#establish-the-route) shows it. The Run addresses the question and notice. It is no login, so never name another session's Run. A bot without a Run names its bot address, `bot:<name>`.

```bash
python3 <this skill directory>/scripts/board.py post --run <own-run-id> < <question file>
python3 <this skill directory>/scripts/board.py list --run <own-run-id> [--board <board>]
python3 <this skill directory>/scripts/board.py pickup --run <own-run-id> --number <number> --board <board>
python3 <this skill directory>/scripts/board.py withdraw --run <own-run-id> --number <number> --board <board>
```

A remote board works on its own machine and on every machine whose hosts file names it, through the pinned SSH route that [remote dispatch](https://github.com/Ellebam/slop-meister/blob/main/docs/remote-dispatch.md) sets up. A local board runs on this machine only and needs no network. `~/.config/slopmeister/board.json` can pick the mode, and `task board:start` starts a local board. [The board document](https://github.com/Ellebam/slop-meister/blob/main/docs/board.md#modes) owns both modes.

1. Write the question as one JSON object in a file in your scratch directory. `title` is required and has at most 200 characters. `context` has at most 4000 and `recommendation` at most 1000. `options` is a list of at most six texts of at most 300 characters each. The delivered command adds the plot. Choose the format from [Formats](#formats). Make the first option your recommendation and offer only real options. The operator can always add a written note. Ikarus Decisions shows `context` and `recommendation` as Markdown and links only the form `[text](https://...)`, so write each link that way. A manager names the owning worker in the title and posts one question per open worker decision.
2. Run `post`. It prints the question's number, its `board`, `remote` or `local`, and, as `url`, the board link. Record all three in the task notes, and pass that board as `--board` to every later command for the number, because only the issuing board knows it. `post` moves to the local board only when it cannot reach the remote board, and the two boards never sync. When the connection drops after it reached the remote board, `post` tries once more and never moves. If that fails too, run the same `post` again with `--board remote` when the board answers, and it returns the same number. Send your one chat message as the existing rules shape it, and name the board number and the board link in it. When `post` fails because no board takes the question, report it once and ask in chat only.
3. When the notice names your number, or when you check on your own, run `pickup`. For an ordinary choice it prints the question with its answer and then removes both from the board. For a delivery acceptance, merge or exact-action consent question, add `--once` even when collecting an answer during recovery or withdrawal. A single-choice answer holds `choice` (the option's position, from 1), `option` (its text) and `note`. Other inputs return `type`, `value` and `note`. Resolve option positions against that question in the returned order. For a relay, include the selected values or ordered option text and the note verbatim. A null value means the operator gave a written answer alone. "No answer yet" means the question is still open, so keep waiting and do not ask in chat again. When `pickup` says the operator removed the question from the board, it has no answer and is already gone. Drop it, note the removal in the task notes and post a new question only if you still need an answer. A later "no question <number> for this Run" for that number means the removal was already reported. For an ordinary choice, when `pickup` printed an answer and then failed, the answer still counts. Record it, act on it and run `pickup` again later. Record every answer in the task notes, because the board keeps no history.
4. Run `withdraw` when the operator answered in chat, or when the question no longer applies. `withdraw` refuses a question that already has an answer. Run `pickup` for that number instead and weigh the answer, even when you meant to replace the question. `withdraw` also clears a question the operator removed. To change a question, withdraw it and post a new one. A number is never issued twice.
5. `list` shows your own Run's questions and whether each is open, answered or removed. It never shows an answer. Before a handoff or the end of the session, pick up or withdraw every question it shows. A context redispatch keeps your Run. Before its handoff, pick up every answered number and record the answer. Keep only open numbers and the board link in the task notes. The successor picks up those numbers before its first message and shows again only the questions still open.

## Formats

Pick the format by the shape of the decision. Most decisions are not a single choice.

| The decision | Format | Answer `value` |
|---|---|---|
| One of a few fixed options | `options` alone | `choice` and `option` instead |
| Any subset, such as which tickets go into a slot | `"input":{"type":"multiple"}` with two to six options | `[1,3]` in posted order |
| An order of priority | `"input":{"type":"rank"}` with two to six options | `[3,1,2]` in preferred order |
| An amount, such as a cost cap or a count | `"input":{"type":"number","min":0,"max":50}`, no options | `20` |
| A window or bounds | `"input":{"type":"range","min":0,"max":24}`, no options | `[8,17]`, both ends inclusive |
| Open, only a written answer fits | no `options` and no `input` | `null` with the `note` |

Add a table when options differ in more than one attribute, such as cost, time and risk, instead of packing those into each option text: `"table":{"headers":["Route","Days","Risk"],"rows":[["Local","2","Low"],["Remote","4","Medium"]]}`. A table has one to four headers and one to six rows of matching width, each cell at most 200 characters. Ask two independent decisions as two questions, never as combined option texts.

Sliders use whole numbers in steps of one. The limits must be within -1,000,000 and 1,000,000, and the maximum may exceed the minimum by at most 100.

```json
{"title": "task-12: tickets for slot 2", "context": "Slot 2 takes up to three tickets.", "recommendation": "12, 15 and 19, they share the parser.", "options": ["12 parser cleanup", "15 parser errors", "17 docs", "19 parser tests"], "input": {"type": "multiple"}}
```

## Action buttons

An action button lets one press approve one exact action. Before you post one, follow [Action buttons](actions.md) for its kinds, targets, matched pickup and Approve all.
