# Board access

This page owns who can post, read, answer and remove questions on the [decision board](board.md), and how the board checks each request.

In remote mode, Ikarus Decisions reaches the same HTTPS address from the operator’s phone or authorized Mac. The phone uses its Tailscale login. The Mac uses its stable Tailscale node ID. Other tagged workstations receive a refusal. Serve sets the login and the connecting peer address and forwards the request over the root-only Unix socket. For a request without a login, the board checks the address with the local Tailscale daemon on every read and submit. The address must belong directly to the configured node. Without a matching device ID, the operator login still permits routine answers.

The service runs under its own locked account, which alone owns the SQLite store. It has no network. Sessions reach it through a second Unix socket that admits the agent account alone and offers post, read, take, withdraw, remove, list and the notifier's two calls. It has no call that stores an answer. A session can list its own Run's questions and their state, never an answer.

The Run and the asking machine's alias together name where a question and its notice go, so two bots of one name on two machines reach only their own questions. This is addressing, not a login. Every session on one machine runs under the same account, so any of them can name another Run and reach its question. A secret per Run would give little protection because the same account could read it.

Ikarus Decisions shows each question and sends each answer or removal with that question's token, and the board accepts it only from the operator and an allowed origin, see [Board data routes](board-data.md). A login removes from the pinned phone when `operator_phone_device_id` is set, and from any device without that pin. The pinned Mac removes without a login. Every process on that Mac shares its device identity, so an agent process on the Mac can also answer or remove a question through the web socket. The agent socket has no call that removes a question for the operator. The old form routes `/answer/<number>` and `/remove/<number>` are gone and store nothing.

In local mode, the board answers only a request with exactly one `Host` header equal to its own `127.0.0.1:<port>`, and records every answer with the source `local`. It never asks Tailscale. Its agent socket admits the user alone, and only it accepts the `stop` call.

Keep secrets, credentials, customer data and mixed-work material off the board, screenshots included. Use the existing approved routes for that material.
