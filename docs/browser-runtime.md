# Browser profiles at runtime

[Browser login and setup](browser-login.md)

## One Chrome per profile

The first `start` of a profile opens that profile's Chrome as a page tool session named `keep`, with `open --persistent --profile=<folder> --browser=chrome`. It adds `--headed` when starting [with a display](#private-display). The page tool starts Chrome with `--remote-debugging-pipe`, so Chrome opens no network port. Each state then attaches to `keep` as a page tool session of its own and has the page helper open its own tab. Every page tool call of a profile shares that profile's owner-only runtime folder, `/tmp/sm-browser-<uid>/<name>`, which holds the session sockets, the session list and a lock file. Two profiles never see each other's sessions. The folder path is short because socket paths have a length limit.

A lock file serializes the start and close of one profile, so a close never ends Chrome under a new start. `start` releases it before its page loads, so a slow page holds no other session. `close` closes this state's tabs and detaches its session. When `list` then shows no other attached session, it also closes `keep`. A failed start checks for attached peers before closing Chrome. If cleanup cannot confirm closure of an owned tab, the command reports the retained state path.

A socket file that refuses a connection comes from a killed session and is ignored. Silent sockets do not prove that Chrome has ended. Chrome's `SingletonLock` in the profile must be gone or name a process that no longer runs, and the page tool must list no open session. Only then `close` removes the state and reports success. In any other case it keeps the state and refuses. After a crash another program can get Chrome's old process number, and then `start` and `close` refuse until that program ends, so wait for its end or restart the computer and try again. `close` also refuses a state folder with an entry that `ikarus` did not create.

A tab is this session's own when its Chrome target is the one the open call returned to `start`, or when its opener is own. Each state's page tool holds only those tabs. Its `browser.initPage` setting runs `own-tabs.cjs`, which reports every other tab closed to this page tool only, so a peer's tab shifts no number and no command can reach it. `start` refuses unless exactly one tab is left, then saves `filtered` in the state. A state without it, such as one of an earlier release, can only be closed.

The page helper connects to every tab of the profile but acts only on own ones. Openers come from Chrome's own target list, so a peer's tab that shows an alert blocks no other session. When an own tab cannot be identified, the helper stops, because a credential field there would stay unread. Popups have a number in `tab-list` and end with the session's own tab. Every reply loses the page tool's list of open tabs, because a page title can be a field fact.

Background windows keep drawing while the profile is running.

Under the profile lock, the launcher replaces an old keeper `cli.config.json` of any mode with a fresh owner-only config. It does this only for a regular file owned by the current user with one link inside the private keeper directory, and names any other file it refuses. Never change permissions on a shared profile to work around a refusal.

## Trust boundary

Any process of the operator's user can drive a profile's Chrome through its owner-only socket, as it can read the profile folder. There is no token, extension or port. `run` cuts every page and link address at its query or fragment, because these can carry an account name or a sign-in flow value. A snapshot file the page tool saves keeps its link addresses whole. The cut scans each run of address characters once, so a hostile page cannot slow it down. The page tool uses the real home to find Chrome, so `PWTEST_CLI_GLOBAL_CONFIG` replaces its global settings, which could otherwise redirect it to another browser.

The page tool saves each download into the state's `playwright/.playwright-cli` folder, not into `~/Downloads`. Close deletes it with the state. A state saves only the downloads of its own tabs.

`start` and `close` try to leave no second copy of a download on the computer. The keeper holds every tab, so its page tool would save each download again. Its `browser.initPage` setting runs `keeper.cjs`, which stops that. Chrome also writes its own file into `keeper/tmp/playwright-artifacts-*`. `own-tabs.cjs` lets the library delete it as soon as the session's own copy is complete. Under the profile lock, `start` and `close` remove what a killed session left in that folder and in `keeper/.playwright-cli`, with the snapshot of the blank start page. They do this only when no session is attached, and only for regular files of the current user with one name directly in these two folders. Links and subfolders stay. A warning names a folder whose files could not be removed. They stay, and the command goes on. When `keeper/.playwright-cli` itself is a link or belongs to another user, `start` opens no new browser, because the page tool would write through it.

When a session closes or is killed during a download while another session stays attached, Chrome's file stays until the last session closes. A Chrome that an earlier release started still saves second copies until its last session closes, so close every state once after an update.

## Private display

On Linux, `start` selects headless Chrome when both `DISPLAY` and `WAYLAND_DISPLAY` are empty or unset. If Playwright reports a missing display or Chrome exits with `SIGTRAP` during the initial blank launch, `start` retries once headless under the profile lock. It never retries page navigation or a submission. Use `--private-display` to start headless directly. Use it from the first start on a display without a screen, for example on a desktop with no monitor. There the first window of a new profile opens, but a popup can end that Chrome, and restoring the saved window position can crash each later start with `SIGTRAP`. The Playwright launcher removes `DISPLAY` and `WAYLAND_DISPLAY` and starts Chrome headless. It starts no separate display service. Later starts reuse the running Chrome even if they specify a different display mode. Close each state when finished. There is no 30-minute shutdown guarantee.
