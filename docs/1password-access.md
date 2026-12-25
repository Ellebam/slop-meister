# Secret requests in two tiers

An agent can use a password or key from 1Password without seeing its value. Tier one covers everyday secrets that an agent uses on its own. Tier two covers sensitive secrets, and you approve each request, normally on your phone.

The Rust candidate accepts `ikarus op` and the installed `op` alias. For workers and installed bots, enable `onepassword = true` under `[features]` in the private `~/.config/ikarus/config.toml`. Metadata and tier two also need `home_assistant = true`. The client reads these switches at run time and uses the existing private tier and approval files. A disabled feature returns 78 before contact.

The launcher puts a private `op` link to the workspace's pinned Rust release first on the client's `PATH`. It stays on that release across updates. The wrapper skips the installed helper at `~/.local/bin/op`, its aliases and other Ikarus releases when finding the 1Password CLI. OpenCode starts through the pinned binary directly.

Shell startup files can put another `op` first again. So the launcher points session `ZDOTDIR` and `BASH_ENV` to its own small files. They run your startup files first, including any from your own `ZDOTDIR` or `BASH_ENV`, then put the pinned `op` first again. Your files do not change. When a command itself puts another `op` first on `PATH`, that one stays first. A login Bash (`bash -l`) always returns to the pinned one instead. Interactive Bash (`bash -i`) and a login `sh` skip these files. If `.bashrc` or `.profile` puts another `op` first, that one wins. Before a worker starts and with `--preflight`, the launcher opens Zsh, Bash and your `SHELL` as the clients do. It names every shell still finding another `op`, with the path of that `op`. The worker still starts.

Marked sessions (`SLOPMEISTER_SECRET_BROKER=1`) select the tier for `op run`. An installed Orca bot in its registered home also uses this route for masked tier-one `op run`. The client checks the chat signal, registered ID and name, host, supported agent, release, roster hash and private install record. Switching tools or models in Orca and editing the job text leave these checks intact. A missing or changed record in a bot home stops the command before provider contact. Ordinary unmarked terminals elsewhere pass commands through.

The broker uses the macOS user temporary folder or Linux `XDG_RUNTIME_DIR`. Unset or empty roots refuse execution. Roots must be absolute directories outside the workspace, user-owned, mode 700 and not symlinks. Inherited and tiered env-file `TMPDIR` and `XDG_RUNTIME_DIR` literals are preserved. Desktop env-file overrides and runtime `op://` values are not. Existing daemons need operator cleanup.

Selected [service actions](service-actions.md) use service-account access, without desktop prompts. Reads run without approval, and each write waits for the operator's Home Assistant tap.

For HTTPS logins, [browser-login](browser-login.md) keeps credentials out of child environments and model output. The tier rules apply. Login authority does not authorize service changes.

## Tiers

| | Tier one | Tier two |
|---|---|---|
| Holds | Low-impact credentials | Production, customer and business credentials |
| Vaults | The vaults the tier-one account lists | The vaults the tier-two account lists beyond tier one |
| Needs | The operator's task | Home Assistant approval or the [app fallback](#tier-two) |
| Account rights | Read | Read and write |

`~/.config/slopmeister/op/tiers.json` holds setup's vault names per token outside this repository. Tier two also reads tier one, so mixed requests need one tier-two approval. Vaults in neither list are refused by name and need the desktop route. This includes Personal, which service accounts cannot read.

## Request

```bash
op run --env-file=secrets/example.env -- <the command>
```

`op run` captures env files once, including inherited `op://` references, for real `op` to resolve and mask. References use `op://vault/item/field`, with optional sections or queries such as `?ssh-format=openssh`. Padded references and non-printable paths are refused. Approval needs a printable working directory. Commands receive no token and retain their exit code. Without references, commands run directly.

Only `--env-file` flags are accepted. Masking and Connect overrides are dropped. Env files cannot set `OP_SERVICE_ACCOUNT_TOKEN`, `OP_SESSION`, `OP_SESSION_*`, `OP_BIOMETRIC_UNLOCK_ENABLED`, those overrides, route controls or session identity markers.

Env-file literals and secret-reference names cannot set execution controls. These are `PATH`, `LD_*`, `DYLD_*`, `PYTHON*`, `BASH_ENV`, `ENV`, `SHELLOPTS`, `BASHOPTS`, `IFS`, `CDPATH`, `GLOBIGNORE`, `ZDOTDIR`, `IKARUS_BASH_ENV`, `IKARUS_ZDOTDIR`, `FPATH`, `NODE_OPTIONS`, `NODE_PATH`, `PERL5OPT`, `PERL5LIB`, `PERLLIB`, `NODE_EXTRA_CA_CERTS`, `NODE_TLS_REJECT_UNAUTHORIZED`, `GIT_SSL_NO_VERIFY`, `GIT_SSL_CAINFO`, `GIT_SSH_COMMAND`, `GIT_EXEC_PATH`, `GIT_CONFIG_COUNT`, `GIT_CONFIG_PARAMETERS`, `GIT_CONFIG_GLOBAL`, `GIT_CONFIG_SYSTEM`, `GIT_PROXY_COMMAND`, `GIT_ASKPASS`, `SSH_ASKPASS`, `GCONV_PATH`, `LUA_INIT`, `RUBYOPT`, `RUBYLIB`, `JAVA_TOOL_OPTIONS`, `JDK_JAVA_OPTIONS`, `_JAVA_OPTIONS`, `CLASSPATH`, `SSL_CERT_FILE`, `SSL_CERT_DIR`, `REQUESTS_CA_BUNDLE`, `CURL_CA_BUNDLE`, `OPENSSL_CONF`, `OPENSSL_MODULES` and the case-insensitive proxy names `HTTP_PROXY`, `HTTPS_PROXY`, `ALL_PROXY`, `NO_PROXY`, `FTP_PROXY`. Refusal happens before approval or execution, including tier-one and literal-only runs. Inherited literal settings remain an accepted limit.

`op read`, `op item get`, `op item share`, `op document get` and `op inject` are refused by this `op` whatever flags surround them, also in the plural spellings `items` and `documents`, and denied by the permission rules. Item sharing is refused because its link exposes a copy of the secret. Apart from the metadata route below, other subcommands such as `op --version` or `op whoami` pass to the real `op` next on `PATH`. `op run` behind a global flag is refused too, so put nothing before `run`.

## One-time codes

An authorized sign-in can use the existing item's generated one-time code through the same session `op run` route. In an owner-only reference file outside Git, use:

```dotenv
BROWSER_LOGIN_OTP="op://Example/Login/one-time password?attribute=otp"
```

The [1Password CLI reference syntax](https://www.1password.dev/cli/secret-reference-syntax#attribute-parameter) defines `attribute=otp` as a generated code. Use the item's actual field reference, never its seed. The [browser-login skill](../assets/skills/browser-login/SKILL.md#log-in) sends that variable directly to the inspected code field as a separate credential step. Codes and seeds must never reach chat, logs, evidence or Git. All tier-two, native approval and desktop-route limits still apply. Login authority grants no account-security change.

A factor created for a seeded test account on this task's own loopback-only server is fixture data. Mint and enter it in one local process without printing the code or seed. Keep enrollment within that task and account.

## Tier two

```bash
op tier-two --reason "<what the command does and why>" -- op run --env-file=secrets/ssh.env -- <the command>
```

Tier two asks Home Assistant first. Plain `op run` releases nothing. A session runs `op tier-two --reason "<one line>" -- <command>` by [rule](permissions.md) when its task needs it, including a [`browser-login`](browser-login.md) fill. Its process tree keeps that route, including nested Task targets.

The question shows the reason, session, host, exact command, references, env-file paths, literal names and directory. Literal values stay hidden. Empty input sections are omitted. Arguments with control characters use a lossless JSON list with visible escapes. The reason explains the command and purpose in at most 160 characters after whitespace normalization. Missing or longer reasons and oversized notifications are refused, never shortened. A typed command that sets `SECRET_ASK_REASON` instead reaches the reviewer.

Task sessions use the saved launcher identity through `SLOPMEISTER_SESSION_WORKSPACE`, independent of the command directory. Missing or invalid identity refuses the request. Wait for launcher confirmation or relaunch after installation. The phone service sets `SLOPMEISTER_PHONE_SESSION=1` and shows `Phone session` without requiring a task worker. A supplied worker identity takes precedence and cannot fall back to that label.

After Home Assistant accepts the question, the command prints `op: request <id> waits up to 30 minutes for Home Assistant approval`. Start it as a [background command](#wait-in-the-background), because a foreground call ends earlier. Only approval of this ID starts it. Denial and expiry exit 1 with `denied` or `timed out`. An interrupted wait takes its question back and asks again on the next run. A press without a waiting request releases nothing.

If a confirmed worker cannot connect before sending the question, the wrapper asks the 1Password app for access to the same tiered request. It drops service, Connect and session credentials and requests [desktop app integration](https://www.1password.dev/cli/app-integration-security). The app can reuse authorization in the same terminal, so a new prompt is not guaranteed. If the app refuses, stop.

Disabled features, unsafe settings, invalid identity, denied or expired requests, invalid replies and uncertain delivery never trigger fallback. Phone sessions and service actions cannot use this fallback.

For [worker trial signing](releases.md#approve-a-worker-trial-by-phone), use `op tier-two --reason "<purpose and full commit>" --require-home-assistant -- op run --env-file=<file> -- <command>`. This option requires a confirmed worker and a tier-two reference. If Home Assistant is unreachable, the command stops before contacting 1Password. Other tier-two requests keep the normal app fallback.

`op tier-two` and `op desktop` must be the outermost command. Below an `op run` or another route word they are refused, so the allowed `op run` prefix cannot carry them past the rule.

## Remote commands

For remote consumers, [send resolved values through SSH standard input](1password-remote.md). The same tier rules apply.

## Item metadata

In a launched session, use `op metadata --vault NAME [--search TEXT]` to find item titles without reading values. All metadata requests require operator intent and follow the [tier-two approval route](#tier-two).

```bash
op tier-two --reason "Find the existing service item by metadata only" -- \
  op metadata --vault ExampleVault --search service
```

`op metadata --vault NAME [--search TEXT]` requires one vault name or ID. Every search runs under `op tier-two`, including searches of tier-one vaults. Home Assistant approval selects the vault's service account with desktop integration disabled. Approval shows the exact command and `VAULT_METADATA=op://<vault>`, a vault scope, not an item reference. Denial or expiry starts nothing. Untiered vaults are refused, with no desktop fallback.

Only `op item list` runs. Output is JSON with matching items' ID, title, category and vault ID/name. Search matches case-insensitive title substrings. Omit it to list all metadata. An empty list without a skip warning means no matching title, not no password elsewhere. Item fields, notes, URLs and upstream diagnostics stay hidden. No `item get` or value read runs. Timeouts, failed requests, invalid JSON, non-list responses or responses above 8 MiB fail without raw output. The CLI timeout is 60 seconds after approval.

Missing, empty or non-string required fields skip an item. One stderr warning names the skipped count and missing fields, never values. It covers the whole listing, including search misses, and means results may be incomplete. Every present non-empty vault ID/name is checked before skipping. No match to the requested vault fails the command without items. No usable vault identity skips the row.

Use the metadata command for agent searches, but never for a login. Its reference comes from the [login index](../assets/skills/browser-login/SKILL.md#bound-the-task) in the notes. Plain `op item list` uses the ordinary CLI route without Home Assistant approval.

## Desktop route

```bash
op desktop -- <the command>
```

Only the operator orders this `needs_intent` route, in any session, for any vault or tier. Each nested `op run` uses the desktop app. It needs neither tokens nor Home Assistant. Agents never choose it. When `op run` reports an untiered vault or that Home Assistant did not take the question, stop and tell the operator.

## Home Assistant route

`~/.config/slopmeister/op/home-assistant.json` holds `ask_url`, `answer_url` and `token`. The [host guide](../host/README.md#home-assistant-approval-route) owns the Linux Home Assistant deployment, the route and its credential. Secret resolution runs locally on either supported workstation. The answer route refuses HTTP 404 immediately and reports a server error after three consecutive failed polls.

- The question is one `POST` to `ask_url` with the JSON fields `id`, `title`, `message` and `seconds`. The `id` is 32 random hex characters. `seconds` is 1800, the time in which a press counts. A redirect is refused. Success requires a JSON object with `accepted` set to the boolean `true`, not merely HTTP 200. The JSON has at most 3500 bytes, because Apple refuses a push above 4096. The command refuses a longer request before it asks, and the host refuses one while it reads.
- The answer is one `GET` to `answer_url` with the token as bearer credential. It returns JSON with a map `decisions` from request ID to `approved` or `denied`, at the top level or under `attributes` as a Home Assistant state carries it.
- Home Assistant records the first press of the operator's own user within `seconds` after it took the question, and nothing else writes a decision. Without the field a question lives 600 seconds. The command reads ten seconds longer, so Home Assistant always closes first. Time in which the computer sleeps counts too.
- A wait that ends without a decision sends one `POST` to `ask_url` with `id` and `withdraw` set to `true`. Home Assistant closes that question and removes its notification. The command ignores the reply. A stopped command can need up to seven seconds for this while Home Assistant does not answer. A process killed before that (`SIGKILL`) cannot send it, so that question stays until its time is over and a press releases nothing.
- The credential can send a question and read answers. Home Assistant must refuse it for every service that operates a device.

Install the updated Home Assistant route before updating requesters that require its receipt. An older route with an empty successful response is refused. A route that does not know `seconds` closes the question after ten minutes, and the command then waits for nothing until its own end. Invalid answer JSON or failed answer authentication also refuses before secret resolution. These instructions do not authorize deployment.

### Wait in the background

Start `op tier-two` with the background execution of your client, keep the name or number it gives, and go on with work that does not need the secret. Collect the result of that same process. Never start a second one for the same request, because each start asks again. If nothing else is left to do, record `Waiting on: Home Assistant approval, look again HH:MM UTC` in the task notes, so that the manager's watch does not report a stall. To give up, stop the process, which takes the question off the phone.

| Client | Start | While it waits |
| --- | --- | --- |
| Claude Code | `run_in_background` | A foreground call moves to the background after ten minutes at most. The end of the command wakes the session. |
| Codex | `exec_command` once | It returns a `session_id` after at most 30 seconds. Repeat `write_stdin` with that ID, empty `chars` and `yield_time_ms` 300000 until an exit code comes. For `Script running with cell ID`, call `wait` with that ID in the same way. Keep the turn open, because the end of the command does not wake the model. |
| agy | `run_command` | The call moves to the background after at most ten seconds, and no timeout can be set. End the turn or do other work. The end of the command wakes the session. |

A native write tool waits inside its own call. The launcher gives that call 36 minutes in all three clients. An upgrade with `--redispatch --upgrade` gives a worker from an earlier release the same limit.

## Set up a machine

Follow [machine setup and rotation](1password-setup.md). The operator supplies the reference files and completes desktop authentication on each machine.

## Limits

This is a guardrail for cooperative agents, not a security boundary.

- An agent runs as the operator's user. An agent that goes after a token file can read it, and then needs neither the operator's word nor an approval. The Home Assistant approval is a second factor only for a request that passes through this `op`.
- Tool rules match command text, so route words inside scripts, `sh -c` or Task targets are invisible. Agents can also set the route environment variable. Then only Home Assistant approval or desktop app authorization remains.
- The tier-two account can write to its vaults. Nothing here offers item writes, and the rules keep `op item create`, `edit` and `delete` behind the operator's word.
- Real `op` masks textual output, except transformed, encoded or split values. Commands can still write or send values, so the operator judges the command before approving.
- All installed standing bots, including a manifest Dispatcher, can use masked tier-one lookups and [installed reads](service-actions.md) in every supported tool. Leave code edits, writes, tier two, browser and Citrix logins to workers. Workers follow the [tier-two approval route](#tier-two). Masking protects output only. Choose a trusted child command. The chat signal and local files cannot isolate another process running as the same user.
- A standalone dispatcher outside installed bot homes has no secret mark or launcher identity. Its `op` uses the real desktop client. Route secret requests to the worker that owns the task.
- The question in Home Assistant shows what this program read. Root, Docker administration and a compromised Home Assistant administrator can forge an approval, which is the hosts' existing accepted risk.
