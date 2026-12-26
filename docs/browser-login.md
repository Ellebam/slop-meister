# Browser login

An agent can sign in to a website for its task. It uses its own Chrome profile and fills in passwords from 1Password without seeing them. Codes and approvals follow fixed rules. Workers use the [browser-login skill](../assets/skills/browser-login/SKILL.md), which owns the steps, and the [secret-access contract](1password-access.md) owns the `op` routes. The private notes hold one login index for all your own planets, so an agent looks up the 1Password reference and the source of the code there and never searches 1Password for a login. This guide covers setup and how it works inside.

When Playwright startup fails, check stderr for the failed step and a safe diagnostic. Follow [browser recovery](../assets/skills/browser-login/recover.md#failures) for the JSON reason.

[Launcher](launcher.md) · [Agent machines](agent-hosts.md) · [Testing](testing.md)

## Rust browser commands

`ikarus browser start --mode playwright --profile NAME URL` starts new profiles empty. Use `--private-display` for headless operation. Pass the returned state to `ikarus browser run STATE snapshot` and `ikarus browser close STATE`. Use the approved `op` route for fills and to supply `BROWSER_LOGIN_OTP` to `ikarus authenticator code STATE --account ACCOUNT`. For a request on this task's sign-in that matches by number or, on a personal account, by code, follow the approval rules before `ikarus authenticator approve STATE --account ACCOUNT`. It accepts only `https://login.microsoftonline.com` and `https://login.live.com`, and `authenticator code` only the first. Verify the resulting page.

For non-sensitive pages, use `--mode orca` with an isolated profile ID. Set `mode = "orca"` under `[browser]` in `~/.config/ikarus/config.toml` to change the default. Flags take precedence. Switch at a verified checkpoint in a fresh session. Keep refusals in force.

## Route and setup

The browser skill drives a persistent agent profile through pinned Playwright. A separate consumer enters credentials on the same connection. It never uses the operator's Chrome.

| Need | Provided by |
|---|---|
| Google Chrome | The operator, once per machine |
| Node | The machine, see [Agent machines](agent-hosts.md#who-provides-what) |
| The pinned page tool | `task browser:install`, once per machine and after a version change |
| A client certificate, where a service requires one | The operator, `task browser:certificate -- <vault> <document item> <url pattern>` in their own terminal. On Linux it imports the certificate and writes Chrome's selection policy. On a Mac the certificate must be in the login keychain, and the task opens a configuration profile with the policy, which the operator installs in System Settings, General, Device Management. Chrome reads this policy on a Mac only from such a profile. The vault's login file names the arguments |

`task browser:install` copies `assets/home/playwright/package.json` and its lockfile to `$XDG_DATA_HOME/slopmeister/playwright/` (default `~/.local/share/slopmeister/playwright/`) and runs `npm ci --ignore-scripts`. The lockfile pins package versions and integrity hashes. On a Mac it patches tabs to open and select in the background. Close every state before a reinstall. A version change needs a refreshed lockfile, that patch, no console log in task state, a live login and two sessions on one profile, because the attach, socket, session lists, downloads and the events that `own-tabs.cjs` and `keeper.cjs` use are Playwright internals. `host/browser-copies.test.mjs` checks a real download with both scripts.

Configure [session op](1password-access.md#set-up-a-machine), then follow the skill in a fresh launched worker. The [launcher](launcher.md) owns delivery of fixed configuration. Missing machine prerequisites belong to [workstation setup](../assets/skills/workstation/SKILL.md).

Chrome asks a person to choose a client certificate, and no agent can answer that prompt, so a service page hangs until someone does. The certificate task therefore also writes Chrome's `AutoSelectCertificateForUrls` policy for that URL pattern. The policy covers every profile on a Linux machine, and on a Mac every Chrome profile of the account that installs it, the operator's own included. The rule has no certificate filter and each run replaces it, so it suits one certificate and one service per machine. The task refuses to run in an agent session. On Linux it reads the private key through real `op` and keeps the file in a private temporary directory only until the import ends.

## Profiles

Profiles live outside repositories and the vault in `~/.local/state/slopmeister/browsers/<name>`. Use at most 32 lowercase letters, digits or dashes. The parent and profiles are owner-only. `start` rejects links, foreign owners and shared permissions. On Mac, `tmutil addexclusion` excludes profiles from Time Machine.

The skill defaults to the planet name. Use `--profile` to share a profile across planets. Sign-ins persist after Chrome closes.

A new profile copies from the operator's `Default` Chrome profile the `Bookmarks` file, the `Extensions` folder and, of `Preferences` and `Secure Preferences`, only the settings keys for extensions, protection, the browser, the bookmark bar, the search provider, language and spelling. Account, sign-in, sync and Google keys stay behind, and so do cookies, passwords, history and extension storage. A copied password manager therefore starts signed out. A profile that exists is never copied again. With no operator profile, the new profile starts empty.

## One Chrome per profile

A page that holds a frame from another extension can lose its tab. The route blocks 1Password's frames, so a 1Password update or another extension is a possible cause, not a proven diagnosis. A failed start keeps its state when the new tab may still be open. A page has about 50 seconds to load.

The first start selects [headed or headless Chrome](browser-runtime.md#private-display). Later sessions share it. Each state owns its own tab. See [browser runtime](browser-runtime.md#one-chrome-per-profile) for startup, locking and cleanup.

A tab is this session's own when its Chrome target is the one the open call returned to `start`, or when its opener is own. Each state's page tool holds only those tabs. Its `browser.initPage` setting runs `own-tabs.cjs`, which reports every other tab closed to this page tool only, so a peer's tab shifts no number and no command can reach it. `start` refuses unless exactly one tab is left, then saves `filtered` in the state. A state without it, such as one of an earlier release, can only be closed.

The page helper connects to every tab of the profile but acts only on own ones. Openers come from Chrome's own target list, so a peer's tab that shows an alert blocks no other session. When an own tab cannot be identified, the helper stops, because a credential field there would stay unread. Popups have a number in `tab-list` and end with the session's own tab. Every reply loses the page tool's list of open tabs, because a page title can be a field fact.

A Playwright-launched Chrome keeps drawing a covered or background window, so screenshots and timers work without focus. After a Mac launch, the runtime gives the front back.

## Trust boundary

Any process of the operator's user can drive a profile's Chrome through its owner-only socket, as it can read the profile folder. There is no token, extension or port. `run` cuts every page and link address at its query or fragment, because these can carry an account name or a sign-in flow value. A snapshot file the page tool saves keeps its link addresses whole. The cut scans each run of address characters once, so a hostile page cannot slow it down. The page tool uses the real home to find Chrome, so `PWTEST_CLI_GLOBAL_CONFIG` replaces its global settings, which could otherwise redirect it to another browser.

The page tool saves each download into the state's `playwright/.playwright-cli` folder, not into `~/Downloads`. Close deletes it with the state. A state saves only the downloads of its own tabs. `start` and `close` also try to [remove second copies](browser-runtime.md#trust-boundary) when no session is attached.

## Private display

See [browser profiles at runtime](browser-runtime.md) for tab ownership, downloads, headless startup and cleanup.

## Credential and capture boundary

The browser client receives resolved values through `op run`. It sends them through private standard input to arguments of a document handle, which runs only in the document it checked, so a redirect never receives a value. Values do not enter child command arguments or page-script source. Browser and page-tool children receive a restricted environment without credentials, proxy configuration or runtime-injection options. Responses use fixed diagnostics rather than raw errors. A fill that fails after input names the helper's own check that stopped it, such as `SUBMIT_UNAVAILABLE`.

The input helper uses native DOM input setters, input and change events and a DOM click. This updates controlled forms without focus or typed keys, and it works on a tab that draws no frames, which happens on a remote desktop. Destination and control checks run before each step's input, so a later step cannot send a value to an unexpected host. Before input, a disabled submit control needs only to be unique and visible, because a disabled button often lets the pointer through to the page behind it. A submit control must become enabled and reachable before its final check and click. The helper repeats that check for up to five seconds, because a page can enable its button from a timer, and Chrome delays timers in a tab it does not draw. A label whose `control` is the exact input counts as that input, because floating labels sit over their field.

Some services put the login form in an embedded frame from another origin, so a step can name one frame. The helper then works only in the one direct child frame at that origin and path, and it refuses none or several. The frame's document checks its own destination, fields and control, as a top-level page does. That document cannot see the top page, so the helper also checks that the tab stays on the step's address and that the top page shows the frame element at the centre of each field and the control. It does these checks before input and again before the click. Deeper frames and page-tool work inside a frame are out of scope.

The helper has two more actions for a program that decides from its own code and not from a model. `look` reports the page's path and which of the named selectors are visible. `press` clicks the one visible match only on the exact page and only when its text is exactly the expected word. The `browser` entry offers neither.

A step can take a code that arrives by mail while the `fill` is open. The approval route sets no time limit on an approved command, so the helper stops its own 55-second limit at that step and waits up to ten minutes. It listens on a socket in the owner-only state folder. `ikarus browser code STATE` reads the code from standard input and hands it over. The helper takes one fitting code, then starts a new 55-second limit and goes on. The wait ends early when the tab closes or the calling process stops. `run` and a second `fill` are refused from the start of such a `fill` until it ends, because a snapshot could hold the code. No command line, output or state file holds the code. The reply that carried it stays in the message store, where any process of the operator's user can read it. The code is valid once and for minutes, so nothing cleans it up. The mailbox is the second lock of such an account, so an agent with access to it holds that lock too. The [skill](../assets/skills/browser-login/login.md#mailed-codes) owns the limits.

Snapshots show filled passwords. Guards check before (except alert answers) and after page actions because Chrome can reveal saved values. A filled password or code, or a frame that does not answer, blocks the action or withholds its output and deletes its snapshot. The helper clears passwords and codes after each step and usernames at the end of the fill, because a later step can need the username. Console capture is disabled because sites can log input. `run-code` would repeat its code and stays refused. Fill observes only bounded same-origin POST outcomes around a verified submit. See the [submit report](../assets/skills/browser-login/login.md#submit-report) for its fields and limits.

These guards reduce accidental capture. They do not restrict what arbitrary DOM evaluation could read. The [skill](../assets/skills/browser-login/SKILL.md#start-and-work-on-the-page) owns the permitted page commands and DOM-read limits. The runtime allowlist is a transport boundary, not authority for a service change.

## Proof

The [testing guide](testing.md) owns regression commands and evidence conventions. [The skill](../assets/skills/browser-login/SKILL.md#verify-and-close) owns live-result verification. Fixtures establish protocol and custody behavior. Real launched workers establish delivery, native approval behavior and service login. Success on one host or service does not establish success on another. Private account facts and service-specific traps belong in the owning vault note.

## Upgrade from task-owned profiles

Close active states using the worker that opened them. Start a fresh worker after upgrading. Choose its profile at the first sign-in. Previous Chrome sessions and saved profiles stay on disk.
