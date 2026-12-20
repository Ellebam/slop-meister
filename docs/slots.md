# Run sessions beside each other

A slot gives each worktree ports and optional Compose resources. Dispatch using [Choose the worker command](../assets/skills/plot-session/dispatcher.md#choose-the-worker-command). Freeform sessions without stack resources may use the plain launcher.

[Overview](../README.md) · [All documentation](README.md) · [Slot procedure](../assets/skills/slot/SKILL.md)

## Commands

```text
task slot:up -- <repo> <plot> <name> [--slot <n>] [launcher args]
task slot:status -- [<repo>]
task slot:down -- <repo> <plot> <name> [--force] [--slot <n>]
```

A same-plot session can pass repeated `--repository <checkout>` launcher arguments. The primary holds the one session allocation. Companion source repositories do not each consume a slot. The combined acceptance command uses that allocation, and teardown checks and removes the recorded companions before the primary. A task needing another resource policy follows the existing scope decision.

Use `<plot>-<ticket>-<one or two words>` for new session names, keeping them near twenty characters. `slot:up` checks the full plot prefix before claiming resources. `slot:down` keeps accepting existing names. Recover a saved slot through [launcher redispatch](../assets/skills/plot-session/SKILL.md) with its exact name.

> [!IMPORTANT]
> Every slot hands off to the same launcher preparation, with the kickoff and launcher arguments. The declaration independently selects agent commit permission.

`slot:up` accepts `--host <alias>` before native tool arguments. Allocation and all recovery run on the owning host. See [remote dispatch](remote-dispatch.md).

## The definition

Each repository plot declares its resources in `[slots]` inside plot.toml. A plot without a repository has no slots table. A repository without resources declares only `none = true`.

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

Read the project's compose files and environment examples first. Reuse its variable names and manifest. The repository owns stack conventions. Slopmeister owns allocation, readiness, attribution and teardown.

| Field | Validation |
|---|---|
| Variable names | Matching `^[A-Z][A-Z0-9_]*$`. |
| Reserved names | `SLOT`, `SLOT_TARGET`, `SLOT_NAME`, `SLOT_PROJECT`, `SLOT_DATA`, `SLOT_COMPOSE`. |
| Ports | Integers from 1024 to 65535, never booleans or quoted numbers. Every expanded slot must stay in range, and the port sets of all slot numbers must be disjoint, before any app starts listening. |
| `setup` | Optional nonempty argument array, executed directly after worker stack readiness with the slot environment. No shell parsing. |
| Compose path | A nonempty relative path with no `..` segment or control character. Spaces are literal. It must name a readable file at allocation time. Its resolved path must remain inside the checkout, including through symlinks. |

`task slot:status` reports permitted cross-plot overlap because plots may run separately. Allocation checks live listeners before using ports.

Run `slop plots list` to validate and list every plot declaration. `task check` covers the command through the [layered slot tests](../crates/slop/tests/session_launch/clients.rs). The [shared validator](../crates/slop-session/src/plots/mod.rs) supplies normalised rows through `slop plots show <name>`. Resources are never rendered into session instructions.

## Allocate a slot

1. Pick the lowest number unused by the repository's worktrees and Slopmeister's `tmp/slots/` data directories, or use `--slot <n>`.
2. Expand the ports and check live listeners. A collision names the port.
3. Claim `tmp/slots/<plot>-slot<N>` with atomic directory creation. Concurrent allocation or leftover state stops launch.
4. Write sorted `KEY=value` lines for reserved keys and ports to `.slot.env`. Never source it. Compose reads it as data through `--env-file`.
5. Prepare the normal worktree, deliver fixed Slopmeister configuration and `.slot.env`, exclude the allocation from Git status and protect it from commits.
6. Resolve the repository-owned Compose manifest in that worktree and run Compose with `--wait`.
7. Run the declared setup once with a 900-second limit. Verify the worktree, allocation, services and declared outputs before opening the worker.

## Worker readiness

Each plot can list what it needs in the optional `[target.readiness]` table. Use up to 32 unique entries per list. Leave out unused lists.

- `tools` names programs on PATH. Use `gnu-tar` for GNU tar, or pin a numeric version prefix for node, npm, python3, rustc or cargo. Prefix setup-built executables with `./`.
- `files` names nonempty readable setup outputs relative to the workspace. Files and local executables must be regular files without symlinks. The check never reads their contents.
- `logins` accepts gh and glab. The launcher checks service login status without printing command output. Worker client identity is separate.
- `listeners` lists keys in `slots.ports` that must accept a loopback connection after setup. Include the database port. Omit ports reserved for later use. Give the database a Compose health check. Every declared service must be running and healthy if monitored, or have exited successfully.

Fresh `--preflight` checks host inputs without allocation. Launch checks those inputs again and verifies the prepared workspace. Redispatch checks the saved slot before stopping the worker, including with `--preflight`. It never repeats setup. The result gives `readiness_ms` excluding setup and client startup. Probes share five seconds, with at most two seconds and 64 KiB per command stream and 100 ms per connection.

On a managed launch, the command reports the manager, host, worker, failed check, fix and elapsed check time. If setup ran but left an output missing or unsafe, escalate the setup or checklist defect to the operator. On reuse, check the local file first. Inspect any retained worktree, slot and claim before recovery. After repairing a prepared workspace, check the same launch with `--redispatch --preflight`. Release resources only through the ordered slot procedure.

## Check allocations

The step 6 diff check's `--slot-target <plot>` borrows the calling worker's existing allocation for a clean checkout of its committed head or frozen candidate. It requires matching worker and owned-state `.slot.env` files and a declared setup command. It allocates no second slot, Compose project or simulator. Different worker slots can be checked concurrently. A second check of the same worker refuses.

## Independent checks

Add `--slot-target <plot>` to `slop review run --mode diff --guide <absolute-guide>` when its guide needs services. The check borrows the calling worker's existing allocation for a clean checkout of its committed head or frozen candidate. It requires matching worker and owned-state `.slot.env` files and a declared setup command. It allocates no second slot or Compose project. Different worker slots can be checked concurrently. A second check of the same worker refuses. Directory subjects cannot take a slot.

The check discards all disposable worker-slot data before testing and again on return, including application records, authentication state and uploaded objects. Preserve needed evidence outside disposable slot data before starting. The worker must not use its slot while the check holds it. Repository application entrypoints enforce this exclusion. Arbitrary external clients are not fenced by the advisory lease.

The declared setup command implements three explicit lifecycle phases through `SLOPMEISTER_SLOT_PHASE`. Each successful phase must print exactly `SLOPMEISTER_SLOT_PHASE_OK=<phase>`. An absent command, nonzero exit, timeout or missing acknowledgement blocks the check. A command that ignores the phase never counts as a reset.

1. `stop` runs in the worker checkout before admission. It stops only recorded application processes, verifies their birth identities, and refuses unknown listeners. The worker keeps its stack.
2. `reset` runs in the clean checker checkout. It installs required dependencies and resets the slot through the repository's own setup route. The checker starts applications from its clean checkout as its guide prescribes.
3. After verified reviewer exit, `stop` runs in the checker checkout and `reset` runs in the worker checkout. A failing verdict returns that stopped, reset slot to the worker without restarting the rejected application. A passing check also requires `ready` to leave worker applications running for operator testing. Interrupted executions and explicit recovery use the full restoration route. No unverified stop, failed reset or required readiness failure releases the lease.

The lease is `tester.json` inside the existing worker state directory. A held file lock excludes another check and ordinary teardown. Setup phases receive `SLOPMEISTER_SLOT_CHECK_RUN` naming the private check run. Their unique mode-600 logs live under its `evidence/` directory. The original worker `setup.log` and unrelated state stay intact. Repository applications keep process receipts under `SLOT_DATA/applications`. Ordinary slot release calls the declared stop phase before removing those receipts or the worker stack. Failed stops retain the slot.

Cleanup verifies ownership and both allocation copies, restores the worker, removes only the checker checkout and lease, and retains evidence. It never removes the worker's Compose project, allocation file or state directory. A cleanup failure blocks the review result. Uncertain process exit, changed identity, failed setup or incomplete deletion keeps a visible recovery lease and the checkout. Status reports the held lease beside its worker.

After the review command ends and its cause is resolved, recover the exact worker shown by status:

```text
task slot:down -- <repo> <plot> <worker-name> --slot <n>
```

Workspace removal and `slop install clean` keep a check run that a lease names, held or not, and print this command. When a check lease exists, this command restores the worker and releases only that lease. It does not release the worker slot. Recovery refuses a live review lock, changed ownership, remaining checker or failed restoration, including with `--force`. Legacy separate tester records are preserved for explicit repair, never interpreted as worker leases.

## Inspect live work

| Command | Shows |
|---|---|
| `task slot:status` | Definitions expanded for every slot and ports shared by plots. |
| `task slot:status -- <repo>` | Live slots, ports, labelled Compose resources, listeners and occupying workers attributed to worktree directories. |

Status makes two `lsof` passes, for listeners and working directories. A listener inside a slot's worktree but outside its port set is marked `stray`. Status runs on demand, never in a loop.

## Check the mechanism

The [unit](../crates/slop-session/src/slots/), [integration](../crates/slop/tests/session_launch/clients.rs) and [native](../crates/slop/tests/session.rs) suites use scratch repositories, [fixture definitions](../crates/slop-session/src/slots/mod.rs), suppressed launches and disposable listeners. Their overrides are `PLOT_DECLARATIONS`, `SLOT_STATE_DIR`, the non-Compose launcher double `SLOT_LAUNCHER`, and a test-owned `CODEX_HOME`.

The suite does not touch Docker. Real container, volume and network behaviour needs the separate local QA run described by the [procedure](../assets/skills/slot/SKILL.md). A borrowed stack needs one real Compose diff check, proving the same worker resources remain and no checker checkout or lease remains.
