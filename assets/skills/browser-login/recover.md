# Browser login recovery

The [skill](SKILL.md) owns the procedure. This file says what a failure means and what to do next.

## Failures

Linux starts headless when no display is set. If stderr says `retrying headless`, wait for the JSON result. Use the state from `BROWSER_READY` as usual. This counts as one start. Keep the two-start limit. Close only your own state. If cleanup failed, report it and keep any retained state path.

| Result | Meaning | Next |
|---|---|---|
| `BROWSER_PAGE_TOOL_FAILED` | For `start`, read the Playwright step and cause on stderr | If a Linux window timed out before the page opened, try `ikarus browser start --profile <name> --private-display <url>` once. If headless startup already failed, report it. Report a locked profile. Never delete locks or stop another session. For other launch failures, check Chrome and the pinned Playwright installation against `docs/browser-login.md`. For an unknown page action, never repeat a submission |
| `BROWSER_STATE_REFUSED` | The runtime, config or state did not pass a safety check | Report the file and reason that stderr names. Never change permissions or remove locks yourself |
| `BROWSER_PROFILE_REFUSED` | The profile name is not lowercase letters, digits and dashes, or its folder is not an owner-only folder of this user | Correct the name. Report a refused folder, and never change its permissions yourself |
| `BROWSER_TAB_LOST` | This session's own tab is gone, for example because the page closed itself | Close the state and report the result, the address and the time. The start limit applies |
| `BROWSER_PAGE_NOT_REACHED` | On stderr, `Open tab` means the browser connection or tab failed. `Page load` means navigation failed or the tab closed | For a socket or helper failure, check the pinned Playwright installation. For a network code, check the HTTPS address, port and network. Report certificate errors without bypassing them. Retry once only for a temporary fault |
| `BROWSER_OPERATION_FAILED: do not retry submission` | During `start`, the page helper gave no valid reply to `Page load`. The page state is unknown | Count this start toward the limit. Close only your own retained state and report the failure. Never repeat a submission |
| `BROWSER_STATE_OUTDATED: close the state and start again` | The state was started by an earlier release, so its page tool can reach other sessions' tabs | Close the state and start again |
| `BROWSER_CONNECTION_LOST` | The session ended. No credential field is involved | Close the state. The start limit applies. If `close` itself returns this, a browser of the profile still runs, so report it |
| `BROWSER_PAGE_REFUSED: the page does not answer` | The guard could not read the page, so it refused the page tool | Repeat once. If the page can have opened an alert by itself, run `dialog-dismiss` as that one repeat. Never repeat an answer that the result says the page already got. If it persists, close the state and report it |
| `BROWSER_PAGE_REFUSED: an alert is open` | The last command opened an alert or confirm box, so its output is withheld and the alert's text is never shown | Keep the state. Run `dialog-dismiss`, or `dialog-accept` only when you know what the control you used asks and the task covers it. Then read the page. When the result adds that the page already got your answer, this is a new alert |
| `BROWSER_CODE_WAITING: a fill is open` | A `fill` with a [mailed code](login.md#mailed-codes) is open | Hand it over or wait for the result. If you stopped that `fill`, close the state |
| `BROWSER_CODE_NOT_WAITING` | The code page is not reached yet, or the wait is over | Ask again while the `fill` runs, then read its result. Never enter the code another way |
| `BROWSER_CODE_TIMEOUT` | No fitting code came in ten minutes | Close the state and report it. A new attempt needs a new approval and code |
| `BROWSER_PAGE_REFUSED: a credential field holds a value` | A field really holds a value | Use `fill`, or close the state and report it |

## Lost tabs

Chrome detaches a tab when the page holds a frame from another extension. The real page stays open, but Chrome refuses to reconnect while that frame exists.

Every tab starts blank. Using `go-back` past the first page also returns `BROWSER_TAB_LOST`. In that case, `tabs_left` is a false alarm.

## Credential results

If the result says `phase: preflight`, its `step` is the page that did not match. With `step` 0 and `credential_input: false`, nothing was entered, so correct the selector and request a new attempt.

With a later step, inspect the current page before anything else. Correct the login file and request a new attempt only from an observed page, never by repeating a submitted step.

For any other failed or uncertain credential result, preserve its diagnostic and never resubmit. A narrow read may establish completion despite a lost reply. Otherwise close the state and report the unknown result or refusal. Never print raw replies or inspect filled controls.

## Other recovery

A signed-out service is no failure. Use [Log in](SKILL.md#log-in) with the required command order and Home Assistant approval. Do not ask for hand login merely because a session expired.

An interrupted task can leave its tab open and its session attached, which keeps the profile's Chrome running. Close its recorded state. Never close a state another session started.

## Keep the login file correct

Keep the service flow in the entry that the [login index](SKILL.md#bound-the-task) names. A new entry goes into `fields/<plot>/logins.md` of the planet that owns the account. Read only the index and the entries this task needs, in a client planet only its own login notes.

```markdown
## <Service>
Start: <address>
Creds: <op references, never values, and the source of the one-time code>
Flow: <each page's URL, selectors and control>
Proof: <what shows a real login, for this service>
Reach: agent | operator only | reference unknown
Notes: <what surprised the last session>
```

After a new login worked, write its entry in the format above and its row in the login index at once. A client planet writes only the entry. After a failed or changed login, correct the flow, proof and notes in the vault. A new host or credential reference needs the operator's word.
