# Browser login recovery

The [skill](SKILL.md) owns the procedure. This file says what a failure means and what to do next.

## Failures

| Result | Meaning | Next |
|---|---|---|
| `BROWSER_NO_MONITOR` | The profile's Chrome is not running and the Linux desktop has no monitor, for example while no remote desktop client is connected. A Chrome started there opens no window, so `start` refused before it launched one | Run `start --profile <name> --private-display <url>`. It runs the profile's Chrome in a private display that accepts no network connection and has an owner-only auth file. Close the state as soon as the work is done. The last close of the profile stops that Chrome, and the display stops by itself after 30 minutes. Other sessions of the profile use the same display until then |
| `BROWSER_DISPLAY_FAILED` | The private display did not start. The result names the `systemd-run` or display error and says whether the state is closed | Close a retained state. The start limit applies |
| `BROWSER_PROFILE_REFUSED` | The profile name is not lowercase letters, digits and dashes, or its folder is not an owner-only folder of this user | Correct the name. Report a refused folder, and never change its permissions yourself |
| `BROWSER_TAB_LOST` | This session's own tab is gone, for example because the page closed itself | Close the state and report the result, the address and the time. The start limit applies |
| `BROWSER_PAGE_NOT_REACHED` | `start` opened a tab, but no page arrived at the end. The reason follows the result | Close the state. Start once more only if the reason names a passing fault such as a network error |
| `BROWSER_START_FAILED` | A start step failed. The result carries the page tool's error and says whether the state is closed. "Chrome did not open the profile" can mean another Chrome already holds the profile | Close a retained state. The start limit applies |
| `BROWSER_STATE_OUTDATED: close the state and start again` | The state was started by an earlier release, so its page tool can reach other sessions' tabs | Close the state and start again |
| `BROWSER_CONNECTION_LOST` | The session ended. No credential field is involved | Close the state. The start limit applies |
| `BROWSER_PAGE_REFUSED: the page does not answer` | The guard could not read the page, so it refused the page tool | Repeat once. If the page can have opened an alert by itself, run `dialog-dismiss` as that one repeat. Never repeat an answer that the result says the page already got. If it persists, close the state and report it |
| `BROWSER_PAGE_REFUSED: an alert is open` | The last command opened an alert or confirm box, so its output is withheld and the alert's text is never shown | Keep the state. Run `dialog-dismiss`, or `dialog-accept` only when you know what the control you used asks and the task covers it. Then read the page. When the result adds that the page already got your answer, this is a new alert |
| `BROWSER_PAGE_REFUSED: a credential field holds a value` | A field really holds a value | Use `fill`, or close the state and report it |

## Lost tabs

Chrome detaches a tab when the page holds a frame from another extension. The real page stays open, but Chrome refuses to reconnect while that frame exists. The route blocks 1Password's frames. A 1Password update or another extension is therefore a possible cause, not a proven diagnosis.

Every tab starts blank. Using `go-back` past the first page also returns `BROWSER_TAB_LOST`. In that case, `tabs_left` is a false alarm.

## Credential results

If the result says `phase: preflight`, its `step` is the page that did not match. With `step` 0 and `credential_input: false`, nothing was entered, so correct the selector and request a new attempt.

With a later step, inspect the current page before anything else. Correct the login file and request a new attempt only from an observed page, never by repeating a submitted step.

For any other failed or uncertain credential result, preserve its diagnostic and never resubmit. A narrow read may establish completion despite a lost reply. Otherwise close the state and report the unknown result or refusal. Never print raw replies or inspect filled controls.

## Other recovery

A signed-out service is no failure. Use [Log in](SKILL.md#log-in) with the required command order and Home Assistant approval. Do not ask for hand login merely because a session expired.

An interrupted task can leave its tab open and its session attached, which keeps the profile's Chrome running. Close its recorded state. Never close a state another session started.

## Keep the login file correct

Keep the service flow in its owning vault note. If the plot already uses `fields/<plot>/logins.md`, use that file. Read only the notes for this task.

```markdown
## <Service>
Start: <address>
Creds: <op references, never values>
Flow: <each page's URL, selectors and control>
Proof: <what shows a real login, for this service>
Reach: agent | operator only | item missing
Notes: <what surprised the last session>
```

After a first successful login that the operator ordered, update the service's existing note using the entry format above. After a failed or changed login, correct the flow, proof and notes in the vault. A new host or credential reference needs the operator's word.
