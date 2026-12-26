# Computers, CI and GitHub in the Star Map

The Star Map is the live picture of your agents in Ikarus. This is the one description of its `platform` block. The server writes the block and the page draws it. [`fixtures/ikarus/platform.json`](../fixtures/ikarus/platform.json) is a complete example that the tests of both sides read. The Demo of the page sends invented data through the same shape.

The block is the field `platform` of the live state, beside `hosts` and `sessions`. It travels with `/api/state` and with every `state` message of `/api/events`. The state's own `sampledAt` is the clock of the server at the moment of sending, and every time below is an ISO time of the same clock.

```json
{
  "computers": [{"id": "pine", "label": "Pine", "state": "up", "sampledAt": "2026-01-05T11:59:50.000Z", "cpu": 41.5, "memory": 16}],
  "services": [{"id": "github", "state": "up", "sampledAt": "2026-01-05T11:59:40.000Z"}],
  "ci": {"computer": "willow", "state": "up", "sampledAt": "2026-01-05T11:59:40.000Z", "jobs": [{"id": "101", "state": "running"}]},
  "events": [{"id": "push:7001", "kind": "push", "at": "2026-01-05T11:59:40.000Z", "session": null}]
}
```

| Field | What it holds |
|---|---|
| `computers` | Every computer that should send metrics, also one that is silent, at most 32. The computer of `ci` comes last when it is neither here nor in `hosts`, with the state `unknown` and no numbers. Its `id` is a host name as in `hosts`, and `label` has up to 40 characters |
| `state` of a computer, a service and `ci` | `up` or `unknown`, as the server saw it when it sent the state |
| `computers[].sampledAt` | The time of the newest sample, or `null` when there is none |
| `computers[].cpu`, `computers[].memory` | The used share in percent, from 0 to 100, or `null` when the number is missing or broken or the state is `unknown` |
| `services` | The outside services that the server reads. Today only `github`, with the time of its last good answer or `null` |
| `ci` | The computer that runs our CI jobs, the time of the oldest read that the list depends on or `null`, and up to 50 jobs. With the state `unknown` the list is empty. One open run that the server cannot read makes the whole list `unknown`. Leave the field out without a runner |
| `ci.jobs[].state` | `queued`, `running`, `passed` or `failed`. The server drops skipped and cancelled jobs, and drops a finished job after ten minutes |
| `events` | Up to 200 GitHub events of the last three minutes. `at` is the time when the collector first saw the event |
| `events[].kind` | `run started`, `run passed`, `run failed`, `run cancelled`, `push`, `pull request` or `merge`. A run that was only skipped gives no event |
| `events[].session` | The `id` of the one session that the event belongs to, or `null` |

## Fresh or unknown

Something is up only when the server and the page both say so. The page also counts the age itself, so data that stops on the way ends as unknown.

- The age of a sample is the state's `sampledAt` minus the sample's `sampledAt`, plus the time since the page received that state. The clock of the browser does not matter.
- A computer is up with both numbers and an age of at most 60 seconds. A service or the CI list is up with an age of at most 120 seconds. Everything else is `unknown`, never down and never zero.
- A computer in both `hosts` and `computers` is one block and follows its metrics. A computer only in `hosts` sends no metrics and follows its agent feed.
- A service that is not in `services` is not measured, so the page says nothing about its health.
- When the snapshot of the collector gets old, the server keeps sending the last block, with the values that are too old taken out. No computer vanishes. A state without `platform` also changes nothing on the page. A computer leaves when a new block no longer lists it.
- The page draws an event once by its `id`, and not when it is older than 60 seconds.
- The page knows the five services `claude`, `gpt`, `gemini`, `github` and `web`. It ignores any other `id`.
- A sample from the future is broken, so it reads unknown. The page does not draw an event from the future.
- The page strips control characters from a `label` and cuts it to 40 characters. The computers stand on their ring in the order of the list, so the server keeps that order the same in every state.

A reader ignores a field or an event kind that it does not know. The block holds no address, repository name, job name or branch.

## Settings of the collector

The collector starts with `ikarus collect --continuous` and reads these settings from its environment. Without them it leaves out the `platform` block while everything else works the same. A wrong or half-filled group of settings stops the start.

| Setting | What it holds |
|---|---|
| `IKARUS_METRICS_URL` | Address of the metrics server, `http://127.0.0.1:PORT`. The collector accepts only this computer's own loopback address, because the password travels unencrypted. The server must answer the Prometheus query path `/api/v1/query` and understand the VictoriaMetrics functions `lag` and `label_set` |
| `IKARUS_METRICS_USER` | User name for the Basic login on the metrics server |
| `IKARUS_METRICS_COMPUTERS` | Computers to show, separated by commas, at most 32. Each name is the `host` label of the Telegraf metrics `system_uptime`, `cpu_usage_idle` and `mem_used_percent` |
| `IKARUS_GITHUB_REPOSITORIES` | Up to four repositories as `owner/name`, separated by commas. The collector asks GitHub through the GitHub CLI `gh` using the login it already has |
| `IKARUS_RUNNER_LABEL` and `IKARUS_RUNNER_COMPUTER` | Label that your own CI runner has at GitHub and the name of the computer it runs on. The page shows this computer with its jobs also when it sends no agents and no metrics. Both need `IKARUS_GITHUB_REPOSITORIES` |
| `IKARUS_PLATFORM_SECONDS` | Another pace from 1 to 300 seconds for both sources, for tests and trials. The hourly limit of GitHub calls stays |

The three `IKARUS_METRICS_` settings work only together. The two `IKARUS_RUNNER_` settings work only together.

The service gets the metrics password from the systemd credential `ikarus-metrics` with `LoadCredential=` instead of an environment setting. The collector reads it fresh before every query, so a new password takes effect after the service restarts and systemd loads it. Without this credential, every computer is `unknown`. The password and the GitHub login stay out of the snapshot and never reach the browser.

The collector reads metrics every 15 seconds and GitHub every 30 seconds, with the first GitHub read 30 seconds after the start. After two job lists in a row without an answer, the collector ends the round. A run that gives no answer waits behind the others for its next try. Each GitHub round uses at most 16 calls, up to 1,920 calls in any 60 minutes. GitHub counts calls for workflow runs and jobs apart from all other calls and reports how many are left on each of the two counters. When one counter has fewer than 250 calls left, the collector stops only the calls of that counter until its reset time. The other calls go on. What it cannot read in that time becomes `unknown`.

The collector sends the branches along in its snapshot. To match an event to its worker, the server compares the branch of the event with the branch of each worker. The event gets the `session` only when exactly one connected worker has that branch. On a computer with an older collector that sends no branch, the name of the worker's folder counts instead. Events from forks and events on `main` or `master` get none. The branch itself stays on the server.
