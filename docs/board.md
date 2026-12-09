# Decision board

The decision board is one private page where the operator sees open agent questions and answers each once, also from the phone. It is an optional part of a setup, and an Ikarus app for answering questions comes in a later release. Where it is set up, it is the first route for every question a session owes the operator, in every plot. Chat stays the route for a decision the board cannot grant and when a board command fails. Where no board is set up, the global question rule applies. The [board skill](../src/skills/board/SKILL.md) owns what a session does with the board and its commands. The [host guide](../host/README.md#decision-board) owns the deployment commands. This page owns the contract between them.

## How a question travels

1. A Claude Code, Codex, or `agy` session posts one question with the same command. A question has a title, context, a recommendation and up to six options. The delivered command supplies its session plot. It gets a number and belongs to the asking Orca Run, the task's mailbox. A number is never issued twice.
2. The operator opens the board address. The page lists open questions, newest first, with the name of each plot and one of 24 colours derived from that name. A post from a checkout without a session plot has a neutral card. The first submit stores the answer and returns to the board at `/?saved=<number>`, which shows "Answer to 7 saved" above the next open question. A later submit changes nothing and gets an "already answered" page.
3. The notifier mails the question number through Orca. On the board's machine it addresses the asking Run directly. For a question from another machine it looks up the Run's current coordinator in that machine's paired Orca environment before sending. The mail never carries the answer. If the mail fails, the board tries again after five minutes, and the answer stays available meanwhile.
4. The asking session picks up the answer by its number. Ordinary pickup prints the answer first and removes the question and the answer afterwards, so a lost reply can be repeated. The board keeps no history.
5. A session withdraws a question the operator answered in chat or that no longer applies. The board refuses to withdraw a question that already has an answer, so an answer given while the session decides is never lost. The session picks that question up instead. No command edits a question, so a question cannot change while the operator reads it. To change one, the session withdraws it and posts a new one.

## Question and answer formats

Omit `input` for a single choice or a written answer. Pickup returns `{"choice":2,"option":"Tuesday","note":""}`. A written answer alone gives null for both choice fields. The question file cannot set the plot. Other inputs, `multiple`, `rank`, `number` and `range`, return `type`, `value` and `note` with the original question. A question may add a `table`. The [board skill's formats](../src/skills/board/SKILL.md#formats) give each field, its limits and the decision it fits.

## What an answer means

For a question about an exact action, show the action, its target, what it loses or replaces, and the complete outgoing text in the context. For a proposed merge, include the repository, pull request, head commit and base commit. If either commit changes, the question describes an older merge.

An answer is verified when it comes from a device the settings name. The setting `operator_device_id` names the operator's computer, and pickup then includes `source: "mac"`, whatever system that computer runs. The setting `operator_phone_device_id` names the phone, and pickup includes `source: "phone"` when both the operator login and that device match. Each value is the device's stable Tailscale node ID, and the two must differ. With equal values no answer is verified. Other answers omit the field.

When losing a reply is preferable to delivering it twice, `pickup --once` removes the answered question in the same database transaction that reads it. Concurrent single-use pickups return the answer to at most one caller. An unanswered question stays open. A single-use pickup counts deliveries by that command. It cannot tell whether a reader acted on an answer.

In every plot, a verified answer that accepts the displayed delivery or orders its merge orders the merge of that pull request. The session checks the single-use pickup against its pending question and both commits against the live pull request. It honors a refusal, hold or condition in any answer. A manager can relay the verified order, its target and the verbatim answer to the owning worker. Answers without a verified source settle routine choices only.

A verified press of an [action button](#action-buttons) is the operator's exact-action consent for the one action it shows, once. An Approve all press is that consent for each action it shows, once each. So is a verified answer choosing the option that approves one other exact action shown with its target and text. The session that runs it posts and picks it up itself, and a relay is only a notice. A board answer never approves a production deploy, a secret change, an account security setting, a native approval or a Hypergrowth grant. Notice mail carries no order.

Root on the board's machine could forge a merge order, an exact-action answer or an action button press, and an agent process on the operator's computer could submit any of them through the web form. Set the board up only where the operator accepts both.

## Action buttons

[Board action buttons](board-actions.md) owns questions whose press approves one exact commit, push, merge, pull request update or pull request comment, or each shown action at once.

## Who can do what

The operator opens the same HTTPS address from the phone or the computer. Tailscale Serve sets the login of a signed-in device and the connecting peer address, and forwards the request over a root-only Unix socket. A device that the tailnet policy tags has no login. For such a request the board asks the local Tailscale daemon on every read and submit, and admits only the node that `operator_device_id` names. Every process on that computer has the same access. Other devices receive a refusal, and so does a request that arrived through Funnel. Without a matching device ID, the operator login still permits routine answers.

The service runs under its own locked account, which alone owns the SQLite store. It has no network. Sessions reach it through a second Unix socket that admits the agent account alone and offers post, read, take, withdraw, remove, list and the notifier's two calls. It has no call that stores an answer. A session can list its own Run's questions and their state, never an answer. The deployment refuses an agent account with the user ID of root or of the board's account, and a web socket outside `/run/decision-board` or named `agent.sock`.

The Run and the asking machine's alias name where a question and its notice go, so two bots of one name on two machines keep their questions apart. They are addressing, not a login. Every session on the machine runs under the same account, so any of them can name another Run and read, pick up or withdraw that Run's question. A secret per Run would give little protection because the same account could read it.

The page admits one fixed script and one fixed style by their content hashes, and sets no inline style. Both live in `slopmeister/session/board_style.py`. A browser without scripts still works through the redirect above. With the script, a submit goes out in place, so the reading position, focus and other drafts stay. A refused answer shows the real fault beside that card's button and keeps the draft. The script reads the page about every three minutes and shows new questions without moving the card being typed in. Agent text, including table cells, appears escaped. Contrast stays at WCAG AA in the light and the dark scheme, and touch targets are at least 44 px. `tests/native/board` proves this in headless Chrome. Each form carries a token of its own question, and the service accepts a submit only when the browser's `Origin` equals the board's HTTPS origin.

Keep secrets, credentials, customer data and mixed-work material off the board. Use the existing approved routes for that material.

## Limits

| What | Limit |
|---|---|
| Title | 200 characters, required |
| Context | 4000 characters |
| Recommendation | 1000 characters |
| Options | six, each 300 characters |
| Written answer | 4000 characters |
| Open questions | 50, then a post is refused until one is withdrawn or answered. An answered question waits for its Run's pickup and does not count |
| One request or form | 16 KiB |
| One connection | 10 seconds |

A dead session leaves its question on the board until someone withdraws it, or picks it up once answered, with that Run. An answered question that its Run never picks up stays stored. No question expires.

## Setup

The [hosts file](agent-hosts.md#the-hosts-file) names the one machine that runs the board in its group `board`. `task host:board:deploy` installs the board there, as the [host guide](../host/README.md#decision-board) describes. That machine needs Linux with systemd, Python 3.14, Tailscale with HTTPS certificates, and Orca for the account whose sessions ask.

The deploy installs the root-owned settings `/etc/slopmeister/decision-board.json`, the fixed entry `/usr/local/bin/decision-board` and a snapshot of exactly the files that `BOARD_ARCHIVE_PATHS` in `taskfiles/host.yml` names. A test compares that list with what the board imports, so a change that adds or removes an import also changes the list.

The board is served on port 8445 of the machine's own tailnet name, as Grove uses port 8443. A Tailscale Service would need a service definition, a tagged host and an approval in the admin console, so the board does not use one. The tailnet policy must admit the operator's devices to that port, as `host/tailnet-policy.example.json` shows.

A session on the board's machine uses the local socket. A session on another machine reads the board's alias from its own hosts file and runs the fixed entry there over the pinned SSH route in `~/.ssh/slopmeister-remote.conf`, with the request on stdin. [Remote dispatch](remote-dispatch.md) owns that route. The remote command runs in `zsh`, so the board's machine needs it for questions from other machines. Such a question names the asking machine's [alias](agent-hosts.md#the-hosts-file) as the Orca environment. Pair that machine in Orca on the board's machine under the same alias, so the notice reaches the asking Run. `--environment` overrides the name, so give it to every call for that question.

A machine without a hosts file, or whose hosts file names no board, has no board. `post` then fails with one line that says so, and the session follows the global question rule. A failed board command blocks the board only. The session reports it once and asks in chat.
