# Computers, CI and GitHub in Ikarus

This is the one description of the `platform` block. The server writes it and the page draws it. [`fixtures/ikarus/platform.json`](../fixtures/ikarus/platform.json) is a complete example that the tests of both sides read. The Demo of the page sends invented data through the same shape.

The block is the field `platform` of the live state, beside `hosts` and `sessions`. It travels with `/api/state` and with every `state` message of `/api/events`. The state's own `sampledAt` is the clock of the server, and every time below is an ISO time of the same clock.

```json
{
  "computers": [{"id": "pine", "label": "Pine", "sampledAt": "2026-01-05T11:59:50.000Z", "cpu": 41.5, "memory": 16}],
  "services": [{"id": "github", "sampledAt": "2026-01-05T11:59:40.000Z"}],
  "ci": {"computer": "willow", "sampledAt": "2026-01-05T11:59:40.000Z", "jobs": [{"id": "101", "state": "running"}]},
  "events": [{"id": "push:7001", "kind": "push", "at": "2026-01-05T11:59:40.000Z", "session": null}]
}
```

| Field | What it holds |
|---|---|
| `computers` | Every computer that should send metrics, also one that is silent. At most 32. Its `id` is a host name as in `hosts`, and `label` has up to 40 characters |
| `computers[].sampledAt` | The time of the newest sample, or `null` when there is none |
| `computers[].cpu`, `computers[].memory` | The used share in percent, from 0 to 100, or `null` when the number is missing or broken |
| `services` | The outside services that the server reads. Today only `github`, with the time of its last good answer or `null` |
| `ci` | The computer that runs our CI jobs, the time of the last good read or `null`, and up to 50 jobs. Leave the field out without a runner |
| `ci.jobs[].state` | `queued`, `running`, `passed` or `failed`. The server drops skipped and cancelled jobs, and drops a finished job after ten minutes |
| `events` | Up to 200 GitHub events of the last three minutes. `at` is the time when the collector first saw the event |
| `events[].kind` | `run started`, `run passed`, `run failed`, `push`, `pull request` or `merge` |
| `events[].session` | The `id` of the one session that the event belongs to, or `null` |

## Fresh or unknown

The server sends times and never the word up. The page alone decides, so data that stops on the way also ends as unknown.

- The age of a sample is the state's `sampledAt` minus the sample's `sampledAt`, plus the time since the page received that state. The clock of the browser does not matter.
- A computer is up with both numbers and an age of at most 60 seconds. A service or the CI list is fresh with an age of at most 120 seconds. Everything else is `unknown`, never down and never zero.
- A computer in both `hosts` and `computers` is one block and follows its metrics. A computer only in `hosts` sends no metrics and follows its agent feed.
- A service that is not in `services` is not measured, so the page says nothing about its health.
- When the snapshot of the collector gets old, the server sends the last block unchanged, and it ages. A state without `platform` also changes nothing on the page. A computer leaves when a new block no longer lists it.
- The page draws an event once by its `id`, and not when it is older than 60 seconds.

A reader ignores a field or an event kind that it does not know. The block holds no address, repository name, job name or branch.
