---
name: desktop
description: Take a screenshot of a desktop app window on the Mac, then click and type in it, through Orca's built-in computer use, the `orca computer` command. Use only when a task needs GUI control of its own window that a command, a file, an API or browser-login cannot reach. Mac only.
---

# Desktop

Orca's computer use drives a local app window in the background through `orca computer`, with screenshots, the accessibility tree, clicks and typing. It ships with Orca, so every session on the Mac has it without setup. Use it only on the Mac. On any other host, run no `orca computer` command and report that desktop control is Mac only.

Prefer a command, a file, an API or the `browser-login` skill whenever one reaches the result.

## Limits

- Act only on the task's own window or app, one the task opened or the operator named. Never target Orca itself or a terminal window. Terminal input keeps its own route in the `plot-session` skill.
- Bind every command to the task's window. Take its window ID from `list-windows` and pass the same `--window-id` to every capture, click and typing command until the target window changes.
- Read the accessibility tree first, with `--no-screenshot`. Take a screenshot only when the tree does not show what you need. A screenshot you read also stays in your client's local session record, so never take one of a window that shows a secret.
- Keep screenshots in Orca's owner-only temporary folder, `$TMPDIR/orca-computer-use`. Read each one from `result.screenshot.path` and delete it right after reading. Never copy a screenshot into notes, evidence, mail, a pull request or Git.
- Give no input on another person's request, or on a client system, without the approvals that already apply to that action. Pushing, sending, buying, deleting and account or security settings keep their own rules.
- Type no secret. Sign-ins go through `browser-login` or the `op` route.
- A bot keeps its standing rules for screens, client data and secrets.

## Use

Read the command guide that matches the installed Orca once per session with `orca skills get orca-computer-use`. Use `orca`, or `/Applications/Orca.app/Contents/Resources/bin/orca` when the bare name fails.

Pass every `--json` result through `jq 'del(.result.screenshot.data)'`, so that a screenshot Orca could not save never reaches the session as inline data. Set `pipefail` first, so that a failed Orca command still fails after the filter. Add `--no-screenshot` to clicks and typing unless you need to see the result.

```sh
set -o pipefail
orca computer list-windows --app <app> --json | jq 'del(.result.screenshot.data)'
orca computer get-app-state --app <app> --window-id <id> --no-screenshot --json | jq 'del(.result.screenshot.data)'
orca computer get-app-state --app <app> --window-id <id> --json | jq 'del(.result.screenshot.data)'
orca computer click --app <app> --window-id <id> --element-index <n> --no-screenshot --json | jq 'del(.result.screenshot.data)'
orca computer type-text --app <app> --window-id <id> --element-index <n> --text '<text>' --no-screenshot --json | jq 'del(.result.screenshot.data)'
rm '<result.screenshot.path>'
```

## Errors

- `screen_locked` means the Mac's screen is locked or asleep and nothing else is missing. Report it once as an operator block, to your manager when you have one, otherwise through the board, and retry after the unlock.
- A screenshot or accessibility error that names a permission means macOS has not granted Screen Recording or Accessibility to `Orca Computer Use`, the helper inside Orca.app. Report that exact list the same way. Do not run `orca computer permissions`, because it opens System Settings over the operator's work.
