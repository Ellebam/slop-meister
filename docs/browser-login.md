# Browser login

If Chrome fails to start, check the reported display or daemon error. The helper strips the tab listing and hides URL queries before it reports a launch failure.

Launched Claude Code, Codex, and `agy` workers use the [browser-login skill](../src/skills/browser-login/SKILL.md). This guide owns setup, architecture and implementation boundaries. The skill owns task scope, commands, credential steps, approvals, human handoffs, verification and cleanup instructions. The [secret-access contract](1password-access.md) owns the session's `op` routes.

[Launcher](launcher.md) · [Agent machines](agent-hosts.md) · [Testing](testing.md)

## Route and setup

The runtime drives a named, persistent Chrome profile for agents through a pinned Playwright command-line tool. It never touches the operator's Chrome. Credential input uses a separate consumer on the same connection. It does not pass through the page tool. There is no second browser route.

| Need | Provided by |
|---|---|
| Google Chrome | The operator, once per machine |
| `systemd-run` and `xvfb-run` for the private display on a Linux desktop with no monitor | The machine's packages |
| Node | The machine, see [Agent machines](agent-hosts.md#who-provides-what) |
| The pinned page tool | `task browser:install`, once per machine and after a version change |
| A client certificate, where a service requires one | The operator, `task browser:certificate -- <vault> <document item> <url pattern>` in their own terminal. On Linux it imports the certificate and writes Chrome's selection policy. On a Mac the certificate must be in the login keychain, and the task opens a configuration profile with the policy, which the operator installs in System Settings, General, Device Management. Chrome reads this policy on a Mac only from such a profile. The vault's login file names the arguments |

`task browser:install` copies `slopmeister/session/playwright/package.json` and its lockfile to `$XDG_DATA_HOME/slopmeister/playwright/` (default `~/.local/share/slopmeister/playwright/`) and runs `npm ci --ignore-scripts`. The lockfile pins package versions and integrity hashes. On a Mac it patches tabs to open and select in the background. Close every state before a reinstall. A version change needs a refreshed lockfile, that patch, no console log in task state and a live login, because the attach, socket, session lists and downloads are Playwright internals.

Configure [session op](1password-access.md#set-up-a-machine), then follow the skill in a fresh launched worker. The [launcher](launcher.md) owns delivery of fixed configuration. Missing machine prerequisites belong to [workstation setup](../src/skills/workstation/SKILL.md).

Chrome asks a person to choose a client certificate, and no agent can answer that prompt, so a service page hangs until someone does. The certificate task therefore also writes Chrome's `AutoSelectCertificateForUrls` policy for that URL pattern. The policy covers every profile on a Linux machine, and on a Mac every Chrome profile of the account that installs it, the operator's own included. The rule has no certificate filter and each run replaces it, so it suits one certificate and one service per machine. The task refuses to run in an agent session. On Linux it reads the private key through real `op` and keeps the file in a private temporary directory only until the import ends.

## Profiles

Each profile is a folder under `~/.local/state/slopmeister/browsers/<name>`. A name has lowercase letters, digits and dashes, at most 32 characters, so it cannot leave that folder. The parent folder and each profile are owner-only, and `start` refuses a profile that is a link, belongs to another user or is readable by others. On a Mac, `tmutil addexclusion` keeps the folder out of Time Machine. The folder is outside every repository and the vault.

The skill passes the plot's name, so each plot has its own sign-ins. A session can name another profile with `--profile`, and a second plot can use the same profile without any plot change. Sign-ins stay in the profile after its Chrome closes.

A new profile copies from the operator's `Default` Chrome profile the `Bookmarks` file, the `Extensions` folder and, of `Preferences` and `Secure Preferences`, only the settings keys for extensions, protection, the browser, the bookmark bar, the search provider, language and spelling. Account, sign-in, sync and Google keys stay behind, and so do cookies, passwords, history and extension storage. A copied password manager therefore starts signed out. A profile that exists is never copied again. With no operator profile, the new profile starts empty.

## One Chrome per profile

A failed start keeps its state when the new tab may still be open. A page has about 50 seconds to load. An alert can stall other sessions and delay failure for about two minutes. If a page opens a popup and closes during startup, the popup can stay open without an owner. Concurrent closes can still shift tab numbers.

The first `start` of a profile opens that profile's Chrome as a page tool session named `keep`, with `open --persistent --profile=<folder> --browser=chrome --headed`. The page tool starts Chrome with `--remote-debugging-pipe`, so Chrome opens no network port. Each state then attaches to `keep` as a page tool session of its own and asks the helper to open a tab. Every page tool call of a profile shares that profile's owner-only runtime folder, `/tmp/sm-browser-<uid>/<name>`, which holds the session sockets, the session list and a lock file. Two profiles never see each other's sessions. The folder path is short because socket paths have a length limit.

A lock file serializes the start and close of one profile, so a close never ends Chrome under a new start. `close` closes this state's tabs and detaches its session. When `list` then shows no other attached session, it also closes `keep` and stops the private display. A start that fails runs the same teardown, so a failed second start leaves a listed peer's Chrome alone. It first deletes the state's page tool files, because a failed attach or tab output can name another session's page.

A tab is this session's own when its Chrome target is the one the open call returned to `start`, or when its chain of openers leads to that target. The page tool's current tab can move to another session's tab, for example when a popup closes itself. The guard therefore checks before and after each command that the current tab is an own tab. When the check fails after a command, it withholds the output, deletes the snapshot and says the command may have reached another session's page. The tab commands read no page and skip that check, so a session can always find its own tab again. Every reply loses the page tool's list of all open tabs, and `tab-list` shows only own tabs, because another plot's page titles can be field facts. `tab-select` reaches only own tabs. `tab-close` goes through the helper by target, never by the page tool's index, so a shifted index cannot close a peer's tab. Ref-based commands are bound to the page they were read from. A key press or navigation in the short time between the two checks stays a known risk.

A Playwright-launched Chrome keeps drawing a covered or background window, so screenshots and timers work without focus. After a Mac launch, the runtime gives the front back.

## Trust boundary

Any process of the operator's user can drive a profile's Chrome through its owner-only socket, as it can read the profile folder. There is no token, extension or port. `run` cuts every page and link address at its query or fragment, because these can carry an account name or a sign-in flow value. A snapshot file the page tool saves keeps its link addresses whole. The cut scans each run of address characters once, so a hostile page cannot slow it down. The page tool uses the real home to find Chrome, so `PWTEST_CLI_GLOBAL_CONFIG` replaces its global settings, which could otherwise redirect it to another browser.

The page tool saves each download into the state's `playwright/.playwright-cli` folder, not into `~/Downloads`. Close deletes it with the state. Each session attached to the profile saves its own copy of a download, and its own close deletes that copy.

## Private display

See [browser profiles at runtime](browser-runtime.md) for tab ownership, downloads, display setup and cleanup.

## Credential and capture boundary

The Python consumer receives resolved values through `op run`. It sends them through private standard input to arguments of a document handle, which runs only in the document it checked, so a redirect never receives a value. Values do not enter child command arguments or page-script source. Browser and page-tool children receive a restricted environment without credentials, proxy configuration or runtime-injection options. Responses use fixed diagnostics rather than raw errors. A fill that fails after input names the helper's own check that stopped it, such as `SUBMIT_UNAVAILABLE`.

The input helper uses native DOM input setters, input and change events and a DOM click. This updates controlled forms without focus or typed keys, and it works on a tab that draws no frames, which happens on a remote desktop. Destination and control checks run before each step's input, so a later step cannot send a value to an unexpected host. Before input, a disabled submit control needs only to be unique and visible, because a disabled button often lets the pointer through to the page behind it. A submit control must become enabled and reachable before its final check and click. The helper repeats that check for up to five seconds, because a page can enable its button from a timer, and Chrome delays timers in a tab it does not draw. A label whose `control` is the exact input counts as that input, because floating labels sit over their field.

Some services put the login form in an embedded frame from another origin, so a step can name one frame. The helper then works only in the one direct child frame at that origin and path, and it refuses none or several. The frame's document checks its own destination, fields and control, as a top-level page does. That document cannot see the top page, so the helper also checks that the tab stays on the step's address and that the top page shows the frame element at the centre of each field and the control. It does these checks before input and again before the click. Deeper frames and page-tool work inside a frame are out of scope.

The helper has two more actions for a program that decides from its own code and not from a model. `look` reports the page's path and which of the named selectors are visible. `press` clicks the one visible match only on the exact page and only when its text is exactly the expected word. The `browser` entry offers neither.

Snapshots show filled passwords. The guard checks before and after each page action because Chrome can reveal saved values. A filled password or code, or a frame that does not answer, blocks the action or withholds its output and deletes its snapshot. The helper clears passwords and codes after each step and usernames at the end of the fill, because a later step can need the username. Console capture is disabled because sites can log input. `run-code` would repeat its code and stays refused. Fill observes only bounded same-origin POST outcomes around a verified submit. See the [submit report](../src/skills/browser-login/login.md#submit-report) for its fields and limits.

These guards reduce accidental capture. They do not restrict what arbitrary DOM evaluation could read. The [skill](../src/skills/browser-login/SKILL.md#start-and-work-on-the-page) owns the permitted page commands and DOM-read limits. The runtime allowlist is a transport boundary, not authority for a service change.

## Proof

The [testing guide](testing.md) owns regression commands and evidence conventions. [The skill](../src/skills/browser-login/SKILL.md#verify-and-close) owns live-result verification. Fixtures establish protocol and custody behavior. Real launched workers establish delivery, native approval behavior and service login. Success on one host or service does not establish success on another. Private account facts and service-specific traps belong in the owning vault note.

## Upgrade from task-owned profiles

Close active states using the worker that opened them. Start a fresh worker after upgrading. Choose its profile at the first sign-in. Previous Chrome sessions and saved profiles stay on disk.
