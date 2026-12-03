# Size budgets

`slopmeister quality` enforces these size limits.

| What | Limit |
|---|---|
| Python, shell and other runtime sources, including instructions and configuration | 400 lines |
| Global instruction source | 200 lines |
| Nesting depth | 3 |
| Cyclomatic complexity | 10, enforced by Ruff |
| `README.md`, `docs/*.md`, `src/skills/*/SKILL.md` and `plots/*/skills/*/SKILL.md` | 2,000 words |
| Always-loaded renders, `dist/*/CLAUDE.md`, `dist/*/AGENTS.md` and `dist/*/plots/*.md` | 2,000 words |

Words are whitespace-separated, including tables and code. Repository documents have no line cap. Shared and plot-owned skill entrypoints retain their runtime-source line cap. Ruff also enforces at most five parameters per function through PLR0913, statement and branch limits, import order and formatting. Shellcheck uses the inventory's Bash classification, including extensionless plot launchers.

Every session or bot loads the always-loaded renders on every turn, so their words carry the `loaded_words` metric. A plot render counts together with the role text the installer appends to every ordinary session, `EVERY_SESSION` and `NIGHT_STANDING` in `slopmeister/install/roles.py`, so new rule text cannot move there unseen. Per-launch permission lines and the manager, proof and weekly roles are outside the count. Skill side files load only on demand and have no word cap. The runtime inventory still excludes generated output, and this count reads only these renders.

`quality-allowlist.json` holds operator-approved exceptions with a path, metric, owner, rationale, exact ceiling and lower target. Targets are at most 400 lines or 2,000 words. Growth, missing paths and obsolete entries fail. When an exceptional file shrinks, its ceiling must decrease to the measured size. The service-action reference retains its word exception at its delivered size. Each always-loaded render above the cap holds a `loaded_words` exception at its measured size. A change that adds words to one fails unless it removes as many. Only the operator raises a ceiling, as one visible line in `quality-allowlist.json` that the pull request body names, so the merge approval covers it. `bin/slopmeister quality --inventory` shows the exceptions and runtime `oversized_400` count.
