# Architecture

## The package

The workspace builds one command, `slop`. The [binary](../crates/slop/src/main.rs) collects module declarations, selects the command and passes it to the owning crate. See [Contributing](../CONTRIBUTING.md#rust-candidate) to build it.

| Responsibility | Crate |
|---|---|
| Shared types, state, bounded processes and paths | [slop-core](../crates/slop-core) |
| Agent policy and native command guards | [slop-policy](../crates/slop-policy) |
| Rendering, checks, installation and rollback | [slop-setup](../crates/slop-setup) |
| Launch, workspaces, planets, slots, claims and recovery | [slop-session](../crates/slop-session) |
| Proof, review and delivery | [slop-spine](../crates/slop-spine) |
| Approval and service actions | [slop-secrets](../crates/slop-secrets) |
| Note history and synchronization | [slop-cellar](../crates/slop-cellar) |
| Transcript reading and timing | [slop-transcripts](../crates/slop-transcripts) |
| Board, collector and receiver | [slop-serve](../crates/slop-serve) |
| Browser, desktop and CI integrations | [slop-tools](../crates/slop-tools) |

## Global agent configuration

Read [planet composition](plot-shape.md) and [command policy](permissions.md) before changing instructions. The public renderer stages [assets](../assets) privately. It composes global rules, planet fragments and skills for each client. Generated files under `dist/` stay local. The [installer](home-install.md) previews the managed entries and records recoverable changes.

## Delivered code

The build embeds public assets, including browser resources. The launcher binds each session to a release and prepares its own instruction and permission files. See [launcher](launcher.md) for workspace checks. Use [service actions](service-actions.md) for selected integrations. Keep credentials outside the checkout, generated instructions and logs.

## Dependency rules

Use the owning crate's public API. The [graph check](../xtask/src/main.rs) enforces allowed dependency edges. Developer tools and [test helpers](../crates/slop-testkit) stay outside the runtime. Check dependency changes with the lockfile and the [advisory and license gate](../.github/workflows/slop.yml).

## Budgets

[Size limits](budgets.md) apply to sources and composed instructions.

## Tests

Use [testing](testing.md) for isolation and browser prerequisites. The [command tests](../crates/slop/tests) exercise real binaries with disposable inputs.

## The gate

`task check` runs offline checks. See [the required jobs](testing.md#workstation-and-ci-boundaries) for the additional candidate checks.
