# Run sessions beside each other

Many agents can work on one project at the same time, and each agent tests its own running copy of the app. A slot gives each worktree its own ports and, when the project needs them, its own Docker Compose services.

Dispatch using [Choose the worker command](../assets/skills/launch-agent/dispatcher.md#choose-the-worker-command). Freeform sessions without stack resources may use the plain launcher.

[Overview](../README.md) · [All documentation](README.md) · [Slot procedure](../assets/skills/slot/SKILL.md)

## Commands

```text
task slot:up -- <repo> <plot> <name> [--slot <n>] [launcher args]
task slot:status -- [<repo>]
task slot:down -- <repo> <plot> <name> [--force] [--slot <n>]
```

A same-plot session can pass repeated `--repository <checkout>` launcher arguments. The primary holds the one session allocation. Companion source repositories do not each consume a slot. The combined acceptance command uses that allocation, and teardown checks and removes the recorded companions before the primary. A task needing another resource policy follows the existing scope decision.

Use `<plot>-<ticket>-<one or two words>` for new session names, keeping them near twenty characters. `slot:up` checks the full planet prefix before claiming resources. `slot:down` keeps accepting existing names. Recover a saved slot through [launcher redispatch](../assets/skills/launch-agent/SKILL.md) with its exact name.

> [!IMPORTANT]
> Every slot hands off to the same launcher preparation, with the kickoff and launcher arguments. The declaration independently selects agent commit permission.

`slot:up` accepts `--host <alias>` before native tool arguments. Allocation and all recovery run on the owning host. See [remote dispatch](remote-dispatch.md).

## The definition

Each repository planet declares its resources in `[slots]` inside plot.toml. A planet without a repository has no slots table. A repository without resources declares only `none = true`.

```toml
[target.readiness]
tools = ["node@24", "npm", "./bin/check"]
files = [".env.local"]
logins = ["gh"]
listeners = ["PG_PORT"]

[slots]
max = 3
compose = "docker/compose.yml"
setup = ["task", "setup"]

[slots.ports]
PG_PORT = 45432
```

Slot N adds N to each `ports` value. `max` accepts integers from 1 to 99 and defaults to 6. Resources require a port. `none = true` must stand alone.

Read the project's compose files and environment examples first. Reuse its variable names and manifest. The repository owns stack conventions. Ikarus owns allocation, readiness, attribution and teardown.

| Field | Validation |
|---|---|
| Variable names | Matching `^[A-Z][A-Z0-9_]*$`. |
| Reserved names | `SLOT`, `SLOT_TARGET`, `SLOT_NAME`, `SLOT_PROJECT`, `SLOT_DATA`, `SLOT_COMPOSE`. |
| Ports | Integers from 1024 to 65535, never booleans or quoted numbers. Every expanded slot must stay in range, and the port sets of all slot numbers must be disjoint, before any app starts listening. |
| `setup` | Optional nonempty argument array, executed directly after worker stack readiness with the slot environment. No shell parsing. |
| Compose path | A nonempty relative path with no `..` segment or control character. Spaces are literal. It must name a readable file at allocation time. Its resolved path must remain inside the checkout, including through symlinks. |

`task slot:status` reports permitted cross-planet overlap because planets may run separately. Allocation checks live listeners before using ports.

Run `ikarus plots list` to validate and list every planet declaration. `task check` covers the command through the [layered slot tests](../crates/slop/tests/session_launch/clients.rs). The [shared validator](../crates/slop-session/src/plots/mod.rs) supplies normalised rows through `ikarus plots show <name>`. Resources are never rendered into session instructions.

## Allocate a slot

1. Try slot numbers in ascending order through `max`. Skip numbers with a live allocation or a data directory. With `--slot <n>`, check only the requested number.
2. Bind each port without address reuse on IPv4 and, where available, IPv6. Hold both binds until the claim. A busy port skips that number during automatic selection. If no candidate works, the error lists the ports that blocked selection and names every taken slot number. For a slot that a stopped removal left behind it prints the release command. An explicit request fails on the first busy port.
3. Check the Compose manifest and project, then claim the private slot directory by atomic creation. A competing claim stops allocation.
4. Save the allocation as sorted `KEY=value` lines in `.slot.env` under the slot directory and in the prepared worktree. Never source it. Compose reads the private copy through `--env-file`.
5. Mark preparation pending in `$SLOT_DATA/prepared.json`. Start the declared Compose project and wait for readiness. Run the declared setup command with the slot environment and a 900-second limit. Mark preparation complete only after success.
6. Verify the worktree, allocation, services and declared outputs before opening the worker.

### Recover interrupted setup

The preparation record tracks the setup command's exit status. Check required output in the command before returning success. For example, a script that creates `.env.local` can end with `test -s .env.local || exit 1`. A zero exit alone cannot show whether a particular file exists.

If Compose or setup fails, the worker stays closed. Keep the worktree and slot. A nonzero setup exit reports the exit code and the path to `$SLOT_DATA/setup.log`. The latest failed run replaces this private file. It can contain sensitive output.

Fix the cause and run `ikarus launch <repo> <plot> <name> --redispatch` with the original options and kickoff. Before stopping the previous worker, the launcher checks the allocation copies, owner, lease, declaration and preparation record. It checks again after stopping the worker, repeats pending preparation and skips completed preparation. Setup must tolerate a retry after partial work. Restore changed ports or Compose path before retrying. Restore changed setup arguments only while preparation is pending. Raising `max` does not invalidate the allocation.

Older slots may have no preparation record. If Compose or setup is configured, check that repeating it is safe for existing data. Then use `ikarus slot up <repo> <plot> <name> --redispatch` with the original options and kickoff. A missing allocation copy or an unsafe record blocks recovery. Preserve the workspace for inspection. To release an intact allocation after inspecting the worker, use `ikarus slot down <repo> <plot> <name>` under the [slot procedure](../assets/skills/slot/SKILL.md).

## Worker readiness

Each planet can list what it needs in the optional `[target.readiness]` table. Use up to 32 unique entries per list. Leave out unused lists.

- `tools` names programs on PATH. Use `gnu-tar` for GNU tar, or pin a numeric version prefix for node, npm, python3, rustc or cargo. Prefix setup-built executables with `./`.
- `files` names nonempty readable setup outputs relative to the workspace. Files and local executables must be regular files without symlinks. The check never reads their contents.
- `logins` accepts gh and glab. The launcher checks service login status without printing command output. Worker client identity is separate.
- `listeners` lists keys in `slots.ports` that must accept a loopback connection after setup. Include the database port. Omit ports reserved for later use. Give the database a Compose health check. Every declared service with nonzero replicas must be running and healthy if monitored, or have exited successfully. Services with zero replicas and manual `docker compose run` containers are excluded.

Fresh `--preflight` checks host inputs without allocation. Launch checks those inputs again and verifies the prepared workspace. For a completed slot, redispatch checks the outputs before stopping the worker and never repeats setup. For interrupted setup, `--redispatch --preflight` reports pending preparation without running it. Actual redispatch retries pending preparation and checks the outputs before opening the worker. The result gives `readiness_ms` excluding setup and client startup. Probes share five seconds, with at most two seconds per command and 100 ms per connection. A command stream holds at most 64 KiB, and 1 MiB for `docker compose config` and `docker compose ps`.

On a managed launch, the command reports the manager, host, worker, failed check, fix and elapsed check time. If setup ran but left an output missing or unsafe, escalate the setup or checklist defect to the operator. When setup was already complete, check the local file first. Inspect any retained worktree, slot and claim before recovery. After repairing a prepared workspace, check the same launch with `--redispatch --preflight`. Release resources only through the ordered slot procedure.

## Check allocations

An independent test borrows the calling worker's existing allocation for a clean checkout of its committed head or frozen candidate. It requires matching worker and owned-state `.slot.env` files and a declared setup command. It allocates no second slot, Compose project or simulator. Different worker slots can be checked concurrently. A second check of the same worker refuses.

## Independent checks

Run service tests separately from read-only reviews. The tester borrows the calling worker's existing allocation for a clean checkout of its committed head or frozen candidate. It requires matching worker and owned-state `.slot.env` files and a declared setup command. It allocates no second slot or Compose project. Different worker slots can be checked concurrently. A second check of the same worker refuses. Directory subjects cannot take a slot.

The check discards all disposable worker-slot data before testing and again on return, including application records, authentication state and uploaded objects. Preserve needed evidence outside disposable slot data before starting. The worker must not use its slot while the check holds it. Repository application entrypoints enforce this exclusion. Arbitrary external clients are not fenced by the advisory lease.

The declared setup command implements three explicit lifecycle phases through `SLOPMEISTER_SLOT_PHASE`. Each successful phase must print exactly `SLOPMEISTER_SLOT_PHASE_OK=<phase>`. An absent command, nonzero exit, timeout or missing acknowledgement blocks the check. A command that ignores the phase never counts as a reset.

1. `stop` runs in the worker checkout before admission. It stops only recorded application processes, verifies their birth identities, and refuses unknown listeners. The worker keeps its stack.
2. `reset` runs in the clean checker checkout. It installs required dependencies and resets the slot through the repository's own setup route. The checker starts applications from its clean checkout as its guide prescribes.
3. After verified tester exit, `stop` runs in the checker checkout and `reset` runs in the worker checkout. A failing verdict returns that stopped, reset slot to the worker without restarting the rejected application. A passing check also requires `ready` to leave worker applications running for operator testing. Interrupted executions and explicit recovery use the full restoration route. No unverified stop, failed reset or required readiness failure releases the lease.

The lease is `tester.json` inside the existing worker state directory. A held file lock excludes another check and ordinary teardown. Setup phases receive `SLOPMEISTER_SLOT_CHECK_RUN` naming the private check run. Their unique mode-600 logs live under its `evidence/` directory. The original worker `setup.log` and unrelated state stay intact. Repository applications keep process receipts under `SLOT_DATA/applications`. Ordinary slot release calls the declared stop phase before removing those receipts or the worker stack. Failed stops retain the slot.

Cleanup verifies ownership and both allocation copies, restores the worker, removes only the checker checkout and lease, and retains evidence. It never removes the worker's Compose project, allocation file or state directory. A cleanup failure blocks the review result. Uncertain process exit, changed identity, failed setup or incomplete deletion keeps a visible recovery lease and the checkout. Status reports the held lease beside its worker.

After the test command ends and its cause is resolved, recover the exact worker shown by status:

```text
task slot:down -- <repo> <plot> <worker-name> --slot <n>
```

Workspace removal and `ikarus install clean` keep a check run that a lease names, held or not, and print this command. When a check lease exists, this command restores the worker and releases only that lease. It does not release the worker slot. Recovery refuses a live review lock, changed ownership, remaining checker or failed restoration, including with `--force`. Legacy separate tester records are preserved for explicit repair, never interpreted as worker leases.

## Inspect live work

| Command | Shows |
|---|---|
| `task slot:status` | Definitions expanded for every slot and ports shared by planets. |
| `task slot:status -- <repo>` | Live slots with number and name, and leftovers of a stopped removal with the command that [releases them](slot-release.md#finish-a-stopped-release). |

Status runs on demand, never in a loop.

## Check the mechanism

The [unit](../crates/slop-session/src/slots/), [integration](../crates/slop/tests/session_launch/clients.rs) and [native](../crates/slop/tests/session.rs) suites use scratch repositories, [fixture definitions](../crates/slop-session/src/slots/mod.rs), suppressed launches and disposable listeners. Their overrides are `PLOT_DECLARATIONS`, `SLOT_STATE_DIR` and a test-owned `CODEX_HOME`.

The suite does not touch Docker. Real container, volume and network behaviour needs the separate local QA run described by the [procedure](../assets/skills/slot/SKILL.md). A borrowed stack needs one real Compose diff check, proving the same worker resources remain and no checker checkout or lease remains.
