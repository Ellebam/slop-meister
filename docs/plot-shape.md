# Compose a planet

A planet combines shared rules with a project's own answers. The renderer turns those sources into the instructions each tool loads. What a launched session then receives is in [the launcher](launcher.md).

[Overview](../README.md) · [All documentation](README.md) · [Context and ownership](context-layer.md)

## Contents

- [Sources](#sources)
- [Declaration](#declaration)
- [The rendered shape](#the-rendered-shape)
- [Planet procedure trees](#planet-procedure-trees)
- [Procedure fill-in points](#procedure-fill-in-points)
- [What fails the render](#what-fails-the-render)

## Sources

Shipped planets live under [assets/plots/](../assets/plots/). [code](../assets/plots/code/plot.md) and [freeform](../assets/plots/freeform/plot.md) are bases. [slopmeister](../assets/plots/slopmeister/) composes directly on code. [inject](../assets/plots/inject/) is a middle planet that other planets compose on.

| File or field | Rule |
|---|---|
| [plot.md](../assets/plots/code/plot.md) | A base document. It cannot share a directory with plot.toml. |
| [plot.toml](../assets/plots/slopmeister/plot.toml) | Makes a directory a composing planet. Requires `[plot] base`. |
| `base` | The base or middle planet this one composes on. A planet without a repository uses freeform, and a freeform planet may still use a repository worktree. |
| `open-points` | On a middle planet only, the markers it leaves open for the planets composing on it. |
| `<point>.md` | Fills the matching marker. An empty file explicitly opts out. |
| `skills/` | Optional planet-owned procedures, see [below](#planet-procedure-trees). |

A base declares each insertion point on its own line, `{{FILL:project}}` for example, and [project.md](../assets/plots/slopmeister/project.md) in the composing planet fills it. Every marker needs a fragment and every fragment needs a marker. Point names use lowercase letters, digits and hyphens. Apart from `skills/`, a planet directory holds only plot.toml and fragments, and hidden entries are ignored.

A middle planet keeps exactly the markers its `open-points` names and has no render of its own. It composes on a base document, so at most one middle planet sits between a base and a launchable planet. The [example application](../assets/plots/example-app/plot.toml) demonstrates direct composition on code with project fragments and a planet-owned skill.

## Declaration

Each composing planet has exactly one plot.toml. A `[target]` table makes it launchable. The shipped inventory has nine directories: `code`, `example-app`, `example-client`, `example-notes`, `freeform`, `home`, `inject`, `slopmeister` and `vault`. The five directories `code`, `freeform`, `home`, `inject` and `vault` are non-launchable. `ikarus plots list` includes all planet directories. A non-launchable directory has `template` in its second column and `-` in the remaining columns. The table name is only technical, it names no second concept beside the planet.

```toml
[plot]
base = "code"

[target]
tasks = "github"

[target.repository]
commit = "allow"
shipping = "allow"

[slots]
none = true
```

| Field | Values and meaning |
|---|---|
| `tasks` | `github`, `vault` or `manual`, which kickoff fetcher the launcher allows. |
| `repository` | Omit it, and `slots`, for a planet without a repository. |
| `repository.commit` | Required. `allow` or `deny`, see [Git approval](launcher.md#git-in-a-prepared-worktree). |
| `repository.shipping` | `allow` or `deny`, omitted means deny. With both `allow`, the fixed deliver helper pushes the task branch and updates its PR without asking, or on another forge only pushes the recorded remote branch through `--push-only`. |
| `repository.default` | Optional absolute or `~/` checkout path, used when the launch names no repository. |
| `service_actions` | Optional fixed read and write actions, see [service actions](service-actions.md). |
| `readiness` | Optional [worker checklist](slots.md#worker-readiness) for host tools, service logins, setup files and slot listeners. |
| `mcp_servers` | Optional `[target.mcp_servers.<name>]` tables, each exactly `command` and `args`, which launched Claude sessions of this planet load beside strict MCP and Codex sessions read as optional servers from the delivered `.codex/config.toml`. Pin package versions. A planet with a write action cannot declare one. |
| `unattended` | Old switch without effect. Only `true` is accepted. Choose between full permission, the default, and ask-first with [`permissions.mode`](permissions.md). |
| `night_mode` | Retired. A plot that still sets it is refused with a message that names [Autopilot](../assets/skills/launch-agent/hypergrowth.md), which a bot holds and which is the only unattended grant. |
| `light_tier` | Optional. `on` allows the light model tier of [Swarm mode](../assets/skills/launch-agent/swarm-mode.md) for this planet's workers. Omitted, every launch stays on the default tier. The former `cheap_tier` key is refused with a message that names this one. |
| `slots` | Required with a repository, `none = true` or resources per [slots](slots.md#the-definition). |
| `[autopilot] acceptance` | Optional, needs `target`. `proof`, `live`, `by-risk` or `operator`, omitted means `proof`. Sets when an Autopilot grant accepts this plot's work, see [Autopilot](../assets/skills/launch-agent/hypergrowth.md#acceptance). Session rules name the value. The older table name `[hypergrowth]` means the same, and a file with both tables is refused. |
| `[plot] seed` | `true` records that outside configuration was reviewed into Ikarus. It changes nothing at runtime. |

The [shared validator](../crates/slop-session/src/plots/mod.rs) checks the whole tree before answering any lookup. Unknown fields, wrong types, contradictions, invalid names and unsafe paths fail with the file, key and reason, and nothing is trimmed or coerced. `ikarus plots show <name>` reads one planet, with `--commit`, `--shipping`, `--tasks` or `--slots` for one field. Use `ikarus plots list` for the source directory inventory as TSV. Template rows cannot launch a session.

`ikarus plots list`, `ikarus plots show` and `ikarus slot status` without a repository use `PLOT_DECLARATIONS` when set, then local `plots/`, then the checkout’s `assets/plots/`. Outside a source tree they use the installed release and merged overlay that launch reads first. This can populate the private render cache. For `ikarus slot status --host <alias>` the lookup and cache are on the selected host. If a launch or render holds the lock, retry when it finishes.

The installed overlay entry may link to a trusted checkout. Its `plots/` directory, planet directories and declaration files must be regular entries. A broken or unsafe source reports an error. `ikarus plots declare` writes only to the selected source directory, never to the installed cache. For your own project run it [in the private overlay](context-layer.md#onboard-a-project).

## The rendered shape

The base owns the single H1, the section headings and their order. Fragments add content only at declared points.

- A fragment cannot add an H1 outside a code fence. Subsections, and H2 sections at a tail point, are allowed.
- Headings use ATX syntax. Backtick and tilde fences count as code.
- Fragments are inserted once, top to bottom, with trailing whitespace removed. Nested markers fail except at a middle planet's open points.
- `{{TOOL}}` is substituted after composition. `dist/` receives one planet file per rendered tool (`claude` and `codex`). `agy` and OpenCode reuse the Codex rendering (`AGENTS.md` and `.agents/skills/`).

A shared procedure under [assets/skills/](../assets/skills/) can carry tool blocks, each opened by a `{{TOOL:claude}}` or `{{TOOL:codex}}` line and closed by a `{{/TOOL}}` line. Everything outside the blocks is shared. Blocks cannot nest, appear in frontmatter or appear in planet sources, and code fences do not exempt them from validation.

## Planet procedure trees

Every procedure under [assets/skills/](../assets/skills/) reaches every session. A planet adds to that set with `skills/<name>/` folders in its own directory, and the folders are the whole declaration, so a planet cannot lose a shared procedure by forgetting to name it.

| Folder contents | Meaning | Constraint |
|---|---|---|
| Its own `SKILL.md` | The planet's own procedure. A shared name is shadowed for this planet only. | `skill.meta.yaml` is optional and carries Codex interface keys only. |
| No `SKILL.md` | A patch that adds this folder's files to the shared procedure of that name. | The shared procedure must exist, and rendered text must reference every added file. |

| Tool difference | Handling |
|---|---|
| A procedure has Claude-only frontmatter such as `effort` | Claude keeps it, Codex keeps only `name` and `description`. |
| A planet's procedure shows Task or Docker format tokens | Exact dot-name tokens such as `{{.Names}}` stay literal. |

Planet procedures render under `dist/<tool>/targets/<plot>/skills/`, with manifest kind `target-skill`. A symlink anywhere in the tree fails the render. Delivery only adds, so withholding a shared procedure from one planet is not expressible.

## Procedure fill-in points

[local-qa](../assets/skills/local-qa/SKILL.md) and [test-guide](../assets/skills/test-guide/SKILL.md) describe generic work but need a project's commands. They name headings in the agreement's `Proving it here` section, and each composing planet fills them.

| Point | Project supplies |
|---|---|
| `local-qa-drive` | How to exercise the change through its real interface. |
| `local-qa-gates` | Checks that run only on this machine. |
| `test-guide-access` | How the independent check reaches the change. |

The base owns each heading and a generic lead sentence, and an empty fragment leaves that generic rule alone. These procedures carry no double-brace tokens and render identically for both tools.

> [!IMPORTANT]
> Heading text binds procedure and agreement, so rename both together. A new point needs a fragment in every planet on that base. The [renderer tests](../crates/slop/tests/setup.rs) catch either side moving alone.

## What fails the render

The [renderer](../crates/slop-setup/src/render/mod.rs) reads only repository sources and is deterministic, two renders are byte-identical. `ikarus render --check` compares against the local `dist/`, and every failure names the file to fix.

| Area | Rejected input |
|---|---|
| Sources | Missing base, a directory with both plot.md and plot.toml, symlinked source, unexpected planet file, CR line endings. |
| Points | Missing or unused fragment, duplicate or invalid point name, unfilled marker. |
| Middle planets | Invalid open points, a different surviving marker set, or composition onto a planet that leaves no points open. |
| Procedure trees | A patch on a missing shared procedure, an added file nothing references, unsupported Claude metadata, a symlink. |
| Tokens | An unsupported double-brace token, a malformed or nested tool block, a marker in a forbidden place. |

The [global source](../assets/home/global.md) is installed separately and composes with no planet. [Vault tooling](../assets/plots/vault/) and [test data](../fixtures/) are not planets.
