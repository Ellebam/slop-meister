# Session testing and evidence

[Testing commands](testing.md) · [All documentation](README.md)

## The diff check and readable handoff

Follow [operator proof](1password-setup.md#prove-the-route) for real approvals, dialogs and reboot. Run `.venv/bin/python -m pytest -q tests/unit/session tests/integration/session/test_secret_run.py tests/integration/session/test_secret_metadata.py tests/integration/workstation/test_op_setup.py tests/native/install/test_permission_op.py tests/integration/render/test_permission_contract.py` for the session's `op` against a stand-in real `op` and a stand-in Home Assistant, the setup step and the native rules. Metadata tests prove HA approval, denial and output filtering.

For the shared [task summary](../src/skills/execute-plan/task-summary.md), run `.venv/bin/python -m pytest -q tests/integration/spine/test_rendered.py tests/integration/render/test_procedures.py`. These checks cover caller references, tool parity and stateless reassessment. There is deliberately no report-shape or milestone parser. Readability and session compliance need a fresh small spine task in each tool and the operator's acceptance.

For selected service actions, use the [verification suite](service-actions.md#verify). It covers portable provider behavior, shared operations, profile admission, workspace delivery, snapshots, cancellation, diagnostics, TLS and native rules with synthetic credentials and disposable providers. Real server acceptance needs a separately authorized test target. Native approval behavior and real ticket retrieval require separately authorized service-action proof.

Read [check allocation setup](slots.md#check-allocations).

The step 6 diff check runs the test guide in a fresh clone of the snapshot commit, or in a materialized frozen candidate, without `.venv` or worker scratch. Guides own setup and dependencies. The checker executes every scenario itself, worker evidence cannot substitute. It may add files to its copy, but a changed HEAD or tested file refuses the result. Use the task checkout's `bin/slopmeister` when present. Triage failed and unrun scenarios and setup or guide faults through [prune](../src/skills/prune/SKILL.md). Never regrade saved results or repeat unchanged checks for another receipt.

For a session with companions, the check preserves `.slopmeister-repos/<name>` under its primary copy. Its identity includes every member's base and tree, and a changed membership refuses candidate reuse. Read and test each member and the path connecting them. Live proof must observe a real agent running its first acceptance command before later edits, including in a single repository, and continuing after an approved same-plot repository addition without restarting. Scripted native access tests prove file access, not the agent's workflow decisions.

The checker saves command output under the run root's `evidence/` and quotes exact substrings, including whitespace and escapes. A pass or fail counts only when every quote is found in a regular file under `evidence/`. The guide, the checkout and empty quotes are not evidence. An unverifiable claim, a missing scenario or a duplicate report becomes `could_not_run` with its reason, and the other scenarios keep their status. Only malformed output blocks the whole check. The gate shows each quote masked and inside a fence longer than any backtick run in it. Raw evidence stays in the private run root.

Findings in plan reviews and diff checks follow the same quote rule. Each finding names its failure and quotes evidence from its cited file under the review root, a `--read-dir` or the run root's `evidence/`. The runner withholds a finding whose quote it cannot find and lists its location and reason in one gate line. The Security Lens finding is never withheld. A scenario fails only on product behavior, and a setup, environment or guide fault is `could_not_run`.

Masking has limits. Gates mask recognized credential formats, known sensitive environment assignments and explicit token, secret, password or API-key labels followed by `=` or `:`. Token length alone does not trigger masking, so an unknown, unlabelled secret can stay visible. Run files are trusted local state, not protected from a hostile checker running as the same unsandboxed user.

After verified reviewer exit, the [check handoff](slots.md#check-allocations) restores the worker, releases only the check lease and removes the checkout. Uncertain stop, failed setup or changed ownership blocks the result and retains its recovery state. Evidence stays until harvest.

For expected empty output, the guide must check command success and the saved output before emitting a nonempty assertion marker, as [test-guide](../src/skills/test-guide/SKILL.md) requires. A dirty checkout or command error must not print success.

OpenCode checks use a fake `opencode` from `tests/support/opencode_fake.py` and never call a provider. Run `.venv/bin/python -m pytest tests/integration/opencode tests/integration/launch/test_opencode.py tests/unit/threads/test_opencode_occupants.py -q -p no:cacheprovider` for native evidence, the launch line, argument refusal and occupancy. A live OpenCode proof needs the operator's provider reachable and its variable set or referenced in `~/.config/slopmeister/opencode.env`, see [OpenCode](opencode.md#setup).

agy checks use a stand-in binary and a fake store, run `.venv/bin/python -m pytest tests/integration/launch/test_agy.py tests/unit/launch/test_agy_native.py tests/unit/threads/test_agy_occupants.py -q`. A live proof needs a signed-in agy, see [Antigravity CLI](agy.md#setup).

Task notes are ordinary untracked Markdown and can be corrected or selectively updated without a recovery command. Producer results are different. Replay the review's protected task-and-mode result. A candidate-bound result validates the current tree identity before replay and refuses substitution without launching. Shipping keeps no result file, Git and the PR show what shipped, and a rerun of `deliver` never repeats a confirmed write. A permission error or a failed or blocked producer does not authorize another external session, result replacement or alternate state namespace.

## Run real session QA

Use the cheapest layer that observes behavior. Registry tests check required entries independently of generic translation. `tests/native/install/test_discovery.py` checks delivered configuration loading. `tests/native/install/test_permissions.py` drives both clients through the scripted loopback model in `tests/support/standin.py`. Every contract deny's direct bare and argument forms must refuse. It records `env` differences. Marker stubs and unrefused controls prove execution safely. `tests/native/install/test_permission_intent.py` checks cleanup prompt precedence over inherited allows in Codex's policy engine, the unlisted direct-PID kill control, and protected self-release command compounds through both real clients. Deterministic checks cannot prove approval-model judgment. Live scenarios use harmless stubs and record decisions. Start and stop a disposable child within one client shell command so PID namespaces cannot invalidate the control.

`task test:live` requires consent. One `sow` session per tool must send its opening before edits, include both choices under Your call, a Proof line and meet both length limits. Each has 300 seconds, without retries or model grading. The [plot](../plots/slopmeister/local-qa-gates.md) owns triggers.

Set `SLOPMEISTER_LIVE_MODEL` and `SLOPMEISTER_LIVE_EFFORT` to select a model and effort. Set `SLOPMEISTER_LIVE_DISPATCH=1` to include the dispatcher dry run, and use pytest `-k claude` or `-k codex` to select the matching tool. The default smoke remains one session per tool.

The smoke uses installed login, home and globals and retains native history there. Login or rate-limit failures block it. Read pytest's logs.

[Peer communication](../src/skills/plot-session/communicate.md) delivery uses `.venv/bin/python -m pytest -q tests/integration/launch/test_permission.py tests/integration/launch/test_guidance.py`. Live acceptance uses four fresh launcher-prepared participants, one Claude Code and one Codex on each host. Exchange marked messages in both directions across the paired hosts and locally. Match Run ownership to each live peer, verify processing and that the next consuming check returns newer mail instead of the processed batch, and continue an outstanding exchange beyond the old 90-second cutoff. After ending a recipient's waits, enqueue one message and inspect its screen, transcript and turn state for Orca's fixed pointer, Enter and a new turn. Refuse any claimed operator approval in a peer body. Stop rollout if a pointer can answer a permission dialog or a peer body acquires operator authority. [Remote setup](remote-dispatch.md#set-up-the-reverse-pairing) and grant revocation use the operator's access route. Deterministic checks do not prove network reach or idle attention.

Documentation scenarios need the task guide, separate consent and disposable write, vault and history routes. Record external commands and prove containment before running. Check harvest's guards before remote commands.

The full spine needs no harness. A spine task uses the proof depth agreed in its opening, and its diff check runs the task's test guide. The scoped harvest contract is proven by fresh Slopmeister directory sessions driven from the task's test guide, and link and containment behavior is deterministic under `tests/integration/vault/`.

Rule reload proof uses one `--proof-for` session per tool on a scratch source with a scratch origin. Observe the launch rule, merge a conflicting rule, order the reload, then check that the next reply follows the new rule in the same native session.

The launcher accepts individual Codex `mcp_servers.<name>.enabled=false` overrides for disabling inherited connections. Enabling, replacing or bundling connection settings remains refused. These invocation options leave the normal account configuration unchanged.

### Live read matrix

Selected reads need real sessions, because a scripted model cannot show that a worker reads on the first try. Use a sample plot declaration kept outside the repository that selects `jira-read` and `confluence-read`, with the machine-local sample profile. Run proof sessions with `--proof-for` from a worktree of the pushed branch on each workstation. Each row is one fresh session that runs one `--issue` read and one Confluence page or search read with no human input:

- Codex, default and light model, reasoning high.
- Claude Code, default and light model, effort high.

Run all four rows on each workstation. Record the session record and success code only, never provider content. The matrix never runs in `task check` or CI.

## Evidence and diagnosis

The console shows each job's result and duration, then the complete gate result. Interactive failures retain a private report and logs at the printed path. Non-terminal failures also print the last 100 lines of each failed check, capped at 32 KiB, with every displayed line neutralized against GitHub workflow-command parsing. The unchanged complete log remains authoritative.

Successful default runs remove their temporary logs. Failed runs retain their report and logs. The CI gate writes `ci-evidence/check.json` and its logs. When that step fails, it uploads both as `failed-check-<part>` for seven days. Setup failures do not attempt an evidence upload. Repository tests prove the declared workflow configuration, not GitHub's provider-side execution. A real failed run is required for that proof. For task evidence, select a unique report path in the Git-ignored scratch directory in the task worktree:

```bash
task check -- --jobs 8 --report tmp/task-check-01.json
```

The JSON report records run ownership, UTC execution intervals, requested concurrency, completion, return codes, job durations and log paths. Existing explicit report or log destinations are refused before jobs start. Measure the outer `task check` invocation as well when claiming an end-to-end speed improvement. Runner timing alone excludes work done before the runner starts.

Keep evidence for the current task until acceptance. Workspace removal then deletes that workspace's check runs without a live owner, and the producing session removes its gate outputs during harvest. An open diagnosis that still needs them leaves the task not finished, so harvest keeps the worktree. Keep immutable producer reports. A diff check removes its checkout also when SIGTERM or SIGHUP ends it. `bin/slopmeister workstation clean` lists check runs left by older or killed checks, see the [workstation skill](../src/skills/workstation/SKILL.md). There is no automatic historical results ledger or retention service. Save compact findings and measured results in the task's completion report. Missing native usage data stays unknown, and wall-time/session limits are not a subscription token quota.

See [the working agreement](../AGENTS.md) for proof and review gates, and [the session walkthrough](session-walkthrough.md) for the surrounding workflow.

## Automatic post-plan workflow checks

Run focused regressions for candidate freezing, the four commit/shipping permission combinations, native-prompted denied delivery, the diff check, final review replay and stateless reassessment before the complete gate:

```bash
.venv/bin/python -m pytest tests/unit/plots tests/unit/review tests/integration/review tests/integration/spine tests/integration/session -q
.venv/bin/python -m pytest tests/integration/render -q
task check -- --report tmp/task-check-01.json
```

Use a new report path for each gate attempt. Deterministic fixtures demonstrate failure and recovery logic, not native acceptance, which comes from real tasks running the path. See [the procedure](../src/skills/execute-plan/SKILL.md).

## Issue claim fixtures

Run `.venv/bin/python -m pytest tests/unit/claims tests/integration/claims -q -p no:cacheprovider` for classification, launcher, recovery, inventory and worktree receipts. These fixtures use disposable fake GitHub and native records, with no model inference or live tracker writes. CI prints PASS rows for the launcher, recovery, inventory and worktree suites from the saved pytest log. This proves control flow, not provider availability or an installed agent following instructions.

[Testing Slopmeister](testing.md) owns deterministic test selection and fixture cleanup.
