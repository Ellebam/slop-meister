# Install the chosen home entries

Use a verified release and [matching sources](testing-rust.md#stage-the-rust-workspace). Run from the checkout root. Check the target home and review the intended files before allowing any writes.

```sh
slop render
slop render --check
task home:diff
slop install --diff .claude/CLAUDE.md .codex/AGENTS.md
```

The preview shows pending changes. After approval, install only the selected home-relative paths with `slop install .claude/CLAUDE.md .codex/AGENTS.md`. Use `task home:install` only for an approved full installation. It checks the render before invoking `slop install --all`. Review the [permissions](permissions.md) and [bot definitions](orca.md#bots) separately.

Repeat the preview and run `slop install drift` and `slop doctor`. Preserve existing edits, backups and private files. Review any adoption request against the live content. Stop on unsafe paths or changed ownership. Use `slop install --rollback <managed-path>` only after confirming the prior content and the replacement target. Never print live settings or saved approvals.

Use `slop install clean` to preview retired files. Apply only an approved cleanup with `slop install clean --apply`. Changed, linked or referenced wrappers need separate review. Leave running sessions on their pinned releases.

## Optional weekly sessions

Use `slop node schedule weekly` for updates or `slop node schedule glean` for a recap. These commands can start workers. Each requires an owner-only file in `~/.config/slopmeister/` named `weekly.json` or `glean.json`. Use absolute directories and a declared plot.

```json
{"checkout":"/Users/demo/dev/slop-meister","repository":"/Users/demo/dev/shop","plot":"example-app"}
```

The job stays idle without its file or with a matching `weekly-paused` or `glean-paused` marker under `~/.config/slop/` or `~/.config/slopmeister/`. Check managed services with `slop node units --check`. Review [weekly sessions](weekly-sessions.md) before enabling a schedule.
