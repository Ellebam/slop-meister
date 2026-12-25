# Decision board

The board collects open questions from all your agents on one page. Each question shows a number, a recommendation and options. You answer when it suits you, and the agent continues with your answer. You can run the board on your computer alone, or host it on a Linux computer so you can answer from your phone.

See [board access](board-access.md) and [image limits](../assets/skills/board/formats.md#images). Remove sensitive data before posting. Open [Decisions in the Star Map](../host/ikarus/README.md#decisions) to view screenshots. The local board’s own answer page cannot display them.

Sessions ask on the board first. Use chat when the board is unavailable or cannot grant a decision. The [board skill](../assets/skills/board/SKILL.md) owns session commands and the [host guide](../host/README.md#decision-board) owns remote deployment.

## Modes

The board runs in one of two modes, with the same code and the same SQLite store layout.

- `local` is a board on this machine for its one user, with no Tailscale and no sudo, on macOS and Linux. It listens on `127.0.0.1` only and serves its own answer page at `http://127.0.0.1:8447/` by default. It has no notifier, so a session picks up an answer by its number on its own. This is the default on a machine without a remote board.
- `remote` is the board on one Linux machine of your [hosts file](agent-hosts.md#the-hosts-file). The operator answers in Decisions in the Star Map on the phone or the computer over Tailscale. The [Star Map](../host/ikarus/README.md) is the optional live page of your agent sessions, and Decisions is its panel for the open board questions. The board's own address answers with one line that points to Decisions in the Star Map.

`ikarus board` reads `board.json`, `host` and `hosts.json` from the [settings folder](home-install.md#the-settings-folder) `~/.config/ikarus/`. The file `board.json` picks the mode. It must be a regular file of the user that no other account can write. Every key is optional.

```json
{"mode": "local", "port": 8447, "actions": false, "ikarus_origins": "http://127.0.0.1:8790"}
```

Without the file or its `mode`, the mode is `remote` when the hosts file names a machine in its group `board`, and `local` otherwise. `port` moves the local board. `actions` turns on [action buttons](board-actions.md) for the local board, and it stays off by default. The local board's Host and Origin checks stop other web pages, not local programs. Any process of this user, an agent session included, can send a forged Origin and press its own button, and pickup then reports that press as `local`. Turn `actions` on only where no agent session runs as this user. `ikarus_origins` lists more addresses that may answer, see [board data routes](board-data.md).

The local board's own answer page shows the planet of each question. Set the `IKARUS_PLANETS` environment variable on the board process to give planets display names there. It uses the same form as in [Star Map settings](../host/ikarus/README.md#settings). It is not a key in `board.json`.

`task board:start`, `task board:status` and `task board:stop` start, show and stop the local board. It keeps its store and its agent socket in `${XDG_STATE_HOME:-~/.local/state}/slopmeister/board/`, which only the user can open. Every local account can reach `127.0.0.1`, so use local mode on a machine with one user.

## Fallback order

`ikarus board` stops on remote failure. For legacy remote settings, run `ikarus onboard --adopt-existing`. Switching to local requires `--board local`.

Use the same board for posting and pickup. Never send a second question after an uncertain result.

After a lost reply, `ikarus board post` lists the same Run on the same board. Only one matching question without attached images permits one identical post to recover the URL. The number must match. On `uncertain_mutation`, check that board before acting. Never switch boards.

`post` prints `"board": "remote"` or `"board": "local"` with the number. Record that board next to each question number in the task notes. Each board issues its own numbers, so `pickup` and `withdraw` need `--board remote` or `--board local`, the board that issued the number. `list` takes the same flag and reads the configured mode without it. The two boards are never synced. After each failure to reach a board, [the board skill](../assets/skills/board/SKILL.md#when-no-board-takes-the-question) owns the next step and decides whether that rerun is still allowed.

## How a question travels

1. A session posts one question with the same command. A question has a title, context, a recommendation and up to six options. The delivered command supplies its session planet. It gets a number and belongs to the asking Orca Run, the task's mailbox, on the asking machine. A number is never issued twice.
2. The operator opens Decisions in the Star Map, or the local board's page in local mode. It shows the open questions with each planet, through the [board data routes](board-data.md). The first answer is stored. A later answer changes nothing and gets the outcome `taken`.
3. In remote mode, the notifier mails the question number through Orca. On the board's machine it addresses the asking Run directly. For a question from another machine it looks up the Run's current coordinator in that machine's paired Orca environment before sending. The mail never carries the answer. If the mail fails, the board tries again after five minutes, and the answer stays available meanwhile.
4. The asking session picks up the answer by its number. Ordinary pickup prints the answer first and removes the question and the answer afterwards, so a lost reply can be repeated. The board keeps no history.
5. Withdraw a question if the operator answered in chat or it no longer applies. If the board already has an answer, withdrawal fails. Pick up that answer. To change an open question, withdraw it and post another.
6. The operator can remove a question in Decisions or on the local page. The board frees its place and mails its number as for an answer. The Run sees `removed` in `list`. Its next `pickup` reports removal, exits 1 and deletes the question. Post again only if needed. A removal after an answer leaves it intact. An answer after removal returns `removed`.

## Question and answer formats

Omit `input` for a single choice or a written answer. Pickup returns `{"choice":2,"option":"Tuesday","note":""}`. A written answer alone gives null for both choice fields. The question file cannot set the planet. Other inputs, `multiple`, `rank`, `number` and `range`, return `type`, `value` and `note` with the original question. A question may add a `table`. The [board skill's formats](../assets/skills/board/SKILL.md#formats) give each field, its limits and the decision it fits.

On a Rust board, put `#!opendil/v1` on the first line of `context`. Keep a readable title and use the normal answer fields. This question returns the selected integer in `value`.

```json
{
  "title": "How many seats?",
  "context": "#!opendil/v1\nChoose a group size.\n\n<slider name=\"answer\" aria-label=\"Seats\" min={1} max={10} value={3}/>",
  "input": {"type": "number", "min": 1, "max": 10}
}
```

See [OpenDIL documents](board-data.md#opendil-documents) for images, other controls and holograms.

## Action buttons

[Board action buttons](board-actions.md) owns questions whose press approves one exact commit, push, merge, pull request update, pull request comment or one more review, or each shown action at once.

## What an answer means

[What a board answer means](board-answers.md) owns what a verified answer orders, its recorded source and single-use pickup.

## Who can do what

In remote mode, Decisions in the Star Map reaches the board's HTTPS address from the operator's phone or computer. Tailscale Serve, the part of Tailscale that puts a local service on a private HTTPS address, sets the login of a signed-in device and the connecting peer address, and forwards the request over a root-only Unix socket. A device that the tailnet policy tags has no login. For such a request the board asks the local Tailscale daemon on every read and submit, and admits only the node that `operator_device_id` names. Every process on that computer has the same access. Other devices receive a refusal, and so does a request that arrived through Funnel, Tailscale's public route. Without a matching device ID, the operator login still permits routine answers.

The service runs under its own locked account, which alone owns the SQLite store. It has no network. Sessions reach it through a second Unix socket that admits the agent account alone and offers post, read, take, withdraw, remove, list and the notifier's two calls. It has no call that stores an answer or removes a question for the operator.

A question belongs to its Run and its asking machine's alias together. A session reads, picks up, lists or withdraws only the questions of its own Run on its own machine, so two bots of one name on two machines keep their questions apart. This is addressing, not a login. Every session on one machine runs under the same account, so any of them can name another Run and reach that Run's question. A secret per Run would give little protection because the same account could read it.

Decisions in the Star Map sends each answer or removal with that question's token, and the board accepts it only from the operator and an allowed origin, see [board data routes](board-data.md). A login removes from the pinned phone when `operator_phone_device_id` is set, and from any device without that pin. The pinned computer removes without a login.

In local mode, the board answers only a request with exactly one `Host` header equal to its own `127.0.0.1:<port>`, and records every answer with the source `local`. It never asks Tailscale. Its agent socket admits the user alone, and only that socket accepts the `stop` call.

Keep secrets and credentials off the board, screenshots included, and use their existing approved routes. Client text is allowed.

## Limits

| What | Limit |
|---|---|
| Title | 200 characters, required |
| Context | 4000 characters |
| Recommendation | 1000 characters |
| Options | six, each 300 characters |
| Written answer | 4000 characters |
| Open questions | 50, then a post is refused until one is withdrawn, answered or removed. An answered or removed question waits for its Run's pickup and does not count |
| One request | 16 KiB |
| One connection | 10 seconds |

Questions never expire. After a session stops, the operator can still remove its question. Its Run and machine can withdraw an open question or pick up an answer or removal. Both stay stored until pickup. The Star Map hides removals.

## Setup

Start the local board with `task board:start`.

For Rust compatibility checks, run `cargo test --locked -p slop --test serve`. The test kit starts `ikarus serve board --config FILE` with a synthetic database and separate agent and web sockets. It also checks `--local` on a test port. The notifier runs as the agent and sends only the question number and status.

For a remote board, the [hosts file](agent-hosts.md#the-hosts-file) names the one machine. Follow [host setup](../host/README.md) for private service configuration and access. Keep the agent socket separate from the human route.
