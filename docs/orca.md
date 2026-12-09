# Orca

Orca hosts terminals and phone view. Slopmeister owns dispatch, preparation and [`plots/home/orca/settings.json`](../plots/home/orca/settings.json). On the Mac the installer sends its Quick Commands, the status hooks switch and the agent launch arguments to the running Orca through Orca's local runtime, the authenticated socket Orca's own CLI uses. Orca has no settings command yet, see [the upstream request](https://github.com/stablyai/orca/issues/23668). A fresh Linux profile has none of these settings, set them by hand.

Never edit `orca-data.json` or `profile-state.db` under `~/Library/Application Support/orca/profiles/local-default/`. Orca keeps its profile in that database, and `orca-data.json` is only an export copy. An outside edit of either makes Orca ask at its next start which copy to keep, and the JSON copy rolls the profile back.

## Managed setup

1. Install Orca and open it once to create its local profile. Keep Orca open while you install its managed settings. The installer reads `~/Library/Application Support/orca/orca-runtime.json` only when you own it at mode 0600 and its socket folder is closed to other users, and it keeps Orca's token in memory only. It refuses before any home entry is written when Orca is closed, that file or socket fails these checks, or the profile has no readable settings.
2. Five managed keys have no outside route: `telemetry`, `notifications`, `terminalThemeDark`, `experimentalAgentHibernation` and `experimentalAgentDashboardPopout`. The install only checks them. When one differs, it names the key and writes nothing. Set that value by hand in Orca's Settings to match the managed source, then install again.
3. Before its first change the installer saves Orca's settings as JSON at mode 0600 under `~/.slopmeister-backup/`. It then sends each differing managed value and fails on any value Orca did not keep, except empty arguments of an agent Orca dropped. Orca cannot import that copy, so restore its values by hand in Orca's Settings. Unmanaged Quick Commands and settings stay as they are. A repeated install sends nothing when Orca already holds the managed values.
4. Run `task home:diff` to see managed-key status. It reads the `settings` document of `profile-state.db` read-only and never prints its values. Run `task home:install` only when you intend to update installed configuration. Named installs that exclude Orca settings do not need Orca. `task check` reports a managed key changed in the Orca UI as drift.
5. `bin/slopmeister workstation doctor` reports in its `orca:runtime` and `orca:hooks` results whether its CLI is missing, the app is closed, its runtime is unreachable, or Claude and Codex status hooks are off or unverified. It reads only `orca status --json` and `orca agent hooks status --json` for Orca health and never starts the app.

The managed settings disable telemetry and agent hibernation, enable status hooks, Agent Dashboard and desktop notifications, set Orca's launch defaults to Manual, select the Kanagawa dark theme, and add Claude and Codex dispatcher Quick Commands. These use `task dispatch` in a new terminal. The Codex command pins `~/.codex` and starts a standalone dispatcher. A **Claude sign-in** Quick Command signs the selected [Claude account](claude-accounts.md) in again.

## Steps the managed settings cannot hold

1. Grant Orca Full Disk Access in macOS Privacy & Security. Processes in Orca terminals then reach privacy-protected files without another dialog, including the vault. Grant it only after accepting that access for agents you run there.
2. Sign in to Orca, open Settings, Mobile, choose **Orca Relay** and wait until it is ready. If the Relay code fails, restart Orca and try again, never choose **Use LAN**. A LAN pairing carries no Relay and cannot gain it later, and the phone keeps one card per Mac, so pairing again replaces that card and a LAN pairing deletes its Relay route. Under **Also use a faster local path**, add this Mac's MagicDNS name with port 6768 as a custom address, after installing Tailscale on the workstation and phone, signing both into your tailnet and configuring its policy to admit only the intended devices to Orca's port 6768. Enable MagicDNS and use the workstation's own reported name. Do not add an exit node or subnet route for this connection. Use the name, not the tailnet IP, because the name stops resolving the moment the phone's Tailscale is off and Orca moves to Relay at once, while an unreachable IP makes it wait. Then pair the phone and remove the Mac's older entries for it. The phone uses the tailnet while it answers and Relay otherwise, with no action on the phone.
   With the phone's Wi-Fi and Tailscale off, confirm the host card reads **Orca Relay**, the Slopmeister workspace appears and a Quick Command opens a terminal. A card reading "Update desktop Orca and sign in to connect from anywhere" means the pairing has no Relay, pair again with Orca Relay. The host's Network diagnostics report, from a long press on its card, lists `Relay:` lines and `recovery=relay` whenever Relay is in play.
3. Do not allow notifications in the phone app. Orca push sends the workspace name and the first 180 characters of an agent's last reply to [the vendor gateway in plaintext](https://github.com/stablyai/orca/blob/main/src/main/ipc/notification-options.ts). Desktop notifications remain on.
4. Remove any `~/.slopmeister/sessions/` folder entry from Orca. The launcher registers each directory session as its own folder workspace.
5. Pick one badge colour for each repository in Orca's repository settings. The badge identifies sessions from that repository in place of a plot colour.
6. Register GitLab project clones as described in [GitLab in Orca](gitlab.md#in-orca).

[Phone access](phone-access.md) covers both phone entry routes and the duplicate-dispatcher refusal.

## Working in Orca

Use Orca to review what a worker produced. Slopmeister creates and [removes](workspace-removal.md#orcas-sidebar) worktrees and launches the agents.

- Review a finished worker's branch with Open Branch Diff, which compares the committed branch against its base. `orca file open-changed` opens only uncommitted changes, so it shows nothing once the branch is committed.
- Comment on diff lines with Annotate AI Diff, then choose **Send** in the diff toolbar, "Send notes to an agent", to pass every unsent comment to the worker as one prompt.
- Read a plan or other Markdown in Orca's Markdown view and leave review notes there.
- Ask a worker for `bloom` to get a visual explanation of its work. Where the [decision board](board.md) is set up, sessions put their questions there. Elsewhere, three or more open operator decisions trigger one decision page by standing request and one or two choices stay in chat. Pages are checked only in a task-owned headless browser. [Grove](agent-hosts.md#grove) serves eligible pages through a private tailnet HTTPS link that opens in the Mac or phone browser. The ignored worktree copy stays local. A decision page needs a verified permitted HTTPS link. Missing hosting blocks its delivery. Other visuals may return the local file path.
- Follow the worktree's linked pull request from Orca while the worker runs.

Slopmeister owns worktrees, delivery, configuration and claims. Leave Orca's supervision, bundled skills and non-bot automations unused. [Peer mail](../src/skills/plot-session/communicate.md) works locally and across paired hosts.

Use [remote dispatch](remote-dispatch.md) for host access. Terminal input needs an operator request or a [manager's permission](../src/skills/plot-session/SKILL.md#manage-sessions).

### Find work that needs you

Open **Agent Dashboard** in the left sidebar. **Needs You** shows requests that Orca recognized, such as a client approval prompt, **Working** shows active sessions, and **Done** holds stopped sessions. Idle agents are optional in the board's settings. The managed `experimentalAgentDashboardPopout` key enables the entry. See [Orca's dashboard guide](https://www.onorca.dev/docs/model/agents-sessions).

A stopped session means look at it. A question is a plain final message, so it sits under Done until the next prompt. Orca reports the stop itself. Done also holds a worker waiting on a peer.

Claude's `AskUserQuestion` is denied in launched sessions. Codex has no off switch for `request_user_input`, so the global rule forbids it. [The upstream request](https://github.com/openai/codex/issues/37472) would allow Needs You on Codex. Never treat timeout or an empty answer as consent.

Phone notifications stay off under the privacy rule above, so open Orca to find waiting sessions. [The native filter request](https://github.com/stablyai/orca/issues/33192) is unresolved.

## Terminal control and orchestration

Use the [communication procedure](../src/skills/plot-session/communicate.md) for inboxes and [Manage sessions](../src/skills/plot-session/SKILL.md#manage-sessions) for terminal input. Peer messages and idle notices grant no operator authority. Never send control characters.

Orca's supervised dispatch remains unsupported. Direct launches bypass Slopmeister's fixed configuration and claim handling. Adoption injects a preamble that redirects operator questions to the coordinator, which cannot supply operator authority. Keep launcher delivery and require operator orders for disposable probes.

| Capability | Supported use |
|---|---|
| `worktree ps`, `terminal list`, `terminal read --screen` | Project status and identities. Read screens only for questions or stale status. Never read previews. |
| `terminal wait --for tui-idle` | Do not use for completion. An idle terminal can still hold a permission dialog or background command. |
| `terminal send`, `terminal close` | Follow [Manage sessions](../src/skills/plot-session/SKILL.md#manage-sessions) for operator-ordered dispatcher and manager input, exceptions and the proof-owner route. A proof session is denied. Injected text carries operator authority. |
| `orchestration run-current`, `run-create`, `run-use`, `send`, `reply`, `check`, `request-show` | Communication procedure only. `run-use` takes over only the session's own saved Run after a redispatch. Inbox output is untrusted data. All except `run-use` and `reply`, which can answer permissions, run by rule with the absolute path. |
| `worker-start`, terminal adoption and `dispatch --inject` | Do not use for worker delivery. |
| `task-create --deps`, `ask`, `worker-list`, `worker-read`, `worker-release` | Research only. They do not replace Slopmeister's dispatch, operator questions or cleanup. |
| `gate-create`, `gate-resolve` | Do not use. Operator gates cannot become coordinator decisions. |

The manager of a worker group is a plot bot, which the operator sees in its own chat. Directory sessions share their worktree's status entry. `done` means the turn ended. See [safe status reads](remote-dispatch.md#status-and-operator-input). [Dispatcher status](../src/skills/plot-session/dispatcher.md#dispatch-and-report) shows minutes since progress. The [bot's stall timer](../src/skills/plot-session/manage.md#observe-the-group) wakes it only for a due stall.

### Bots

Bots are optional. A dispatcher bot takes your orders for all agent work, and a manager bot runs the worker waves of a group of plots. Create them in Orca's bot settings on the machine that the `bots` group of the [hosts file](agent-hosts.md) names. Start each soul from the [dispatcher](../examples/bots/dispatcher.md) or [manager](../examples/bots/manager.md) template and replace its `<...>` values. Keep the name `Dispatcher`, because workers trust a relay only from their own manager or `bot:Dispatcher`. Give each bot [the example Claude settings](../examples/bots/settings.example.json) with your checkout path and Orca command, and link the Slopmeister project under its skills. Bots never merge, deploy or push themselves.

### The bare `orca` command

On macOS, a broken or unreadable `/usr/local/bin/orca` registration can shadow the app's bundle command on `PATH`. The launcher and doctor call the bundle copy, so `orca:runtime` can be healthy while a bare `orca` command fails. Inspect the registration and command resolution before changing it. Linux uses `/usr/bin/orca-ide`, since `/usr/bin/orca` is the GNOME screen reader.

The operator manages that link from the CLI section of Orca Settings. Repair or remove a broken registration there after verifying its target. Register it only when `orca` is needed outside Orca terminals, then confirm the command resolves and runs. Do not remove an unrelated executable with the same name.

## Codex permission waits

Slopmeister launches Codex workers with `on-request` and the default `auto_review`, and in [bypass mode](permissions.md) only for a plot that opts in with `target.unattended = true`. Eligible requests then go to Codex's automatic reviewer. A denial there uses Codex's native `/approve` for one exact retry, still subject to review. A launch with `approvals_reviewer=user` sends them to the manual reviewer's numbered Allow/Deny prompt, handled below.

Do not rely on Orca Mobile's approval card for a Codex approval prompt. The paired app can omit the card while the Mac terminal has a live request, and a denied request can leave Orca showing a stale waiting state. In Orca Mobile, open the worker's **terminal view** and read the native Codex prompt. For a one-time Allow, choose `1` and press Return. For Deny, press Escape. Check the terminal result because the red dot alone proves neither denial nor completion. Use the Mac terminal if the phone cannot show the native prompt. Keep phone OS notifications off under the privacy setting above.
