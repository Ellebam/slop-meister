"""Render each Orca bot's SOUL.md and Claude settings, see docs/orca.md#bots."""

import json
from pathlib import Path
import tomllib

from slopmeister.errors import SlopmeisterError
from slopmeister.paths import CHECKOUT, DEFAULT_VAULT
from slopmeister.paths import PLOTS as PLOT_SOURCES
from slopmeister.render.settings import helper_rules, without_menus

SETTINGS = "bot-settings.json.tmpl"
# A bot reads the vault and runs the launcher from the main checkout, as its SOUL.md says.
DIRECTORIES = (f"$HOME/{DEFAULT_VAULT}", f"$HOME/{CHECKOUT}")
# The vault commit and read-only status every launched session runs, see payload.py.
VAULT_COMMIT = ".vault-git/bin/slopmeister-vault"
VAULT_CHECK = ".vault-git/bin/vaultgit status --porcelain --untracked-files=all --"
# Each job file here is one bot, and bot.md is the part every bot shares.
JOBS = PLOT_SOURCES / "home" / "orca" / "bots"
SHARED = "bot.md"
# A job file opens with this TOML front matter, which names the plots the bot serves.
FENCE = "+++\n"
CLOSE = "\n" + FENCE + "\n"
NAMES = tuple(sorted(job.stem for job in JOBS.glob("*.md") if job.name != SHARED))
READS = ".claude/service-actions"


def job(path: Path, known: set[str] | None = None) -> tuple[tuple[str, ...], str]:
    """A job file's plots and its text without the front matter.

    The front matter is the fence, one `plots` list and the fence again, then one blank line.
    With known plot names, a plot outside them is refused.
    """
    text = path.read_text()
    end = text.find(CLOSE, len(FENCE) - 1)
    if not text.startswith(FENCE) or end < 0:
        raise SlopmeisterError(f"{path}: expected +++ front matter and a blank line")
    try:
        matter = tomllib.loads(text[len(FENCE) : end + 1])
    except tomllib.TOMLDecodeError as error:
        raise SlopmeisterError(f"{path}: invalid TOML front matter: {error}") from error
    plots = matter.get("plots")
    if set(matter) != {"plots"} or not isinstance(plots, list):
        raise SlopmeisterError(f"{path}: front matter takes exactly one key, plots, a list")
    allowed = plots if known is None else known
    unknown = [plot for plot in plots if not isinstance(plot, str) or plot not in allowed]
    if unknown:
        raise SlopmeisterError(f"{path}: unknown plots {unknown}")
    return tuple(plots), text[end + len(CLOSE) :]


def jobs(bots: Path = JOBS, known: set[str] | None = None) -> dict[str, tuple[str, ...]]:
    """The plots each bot serves, from its job file's front matter. No folder means no bots."""
    if not bots.is_dir():
        return {}
    files = (path for path in sorted(bots.glob("*.md")) if path.name != SHARED)
    return {path.stem: job(path, known)[0] for path in files}


def reads(
    declarations: dict[str, dict], served: dict[str, tuple[str, ...]] | None = None
) -> dict[str, list[tuple[str, str]]]:
    """Each bot's read actions as (plot, action), for the bots that have one.

    A bot gets its plots' reads only, writes stay with a worker behind native approval. Without
    a mapping of the plots each bot serves, the job files of this checkout give it.
    """
    found = {}
    for bot, plots in (jobs() if served is None else served).items():
        pairs = [
            (plot, action)
            for plot in plots
            for action in declarations.get(plot, {}).get("target", {}).get("service_actions", [])
            if not action.endswith("-write")
        ]
        if len({action for _, action in pairs}) != len(pairs):
            raise ValueError(f"bot {bot}: two of its plots select the same read action")
        if pairs:
            found[bot] = pairs
    return found


def render_bots(plots: Path, out: Path, manifest: list, inputs: tuple) -> None:
    claude, contract, declarations = inputs
    bots = plots / "home" / "orca" / "bots"
    served = jobs(bots, set(declarations))
    _render_souls(bots, out, manifest)
    if claude is None:
        return
    shared = _shared(claude, contract)
    (out / "claude" / "bots").mkdir(exist_ok=True)
    (out / "claude" / "bots" / SETTINGS).write_text(json.dumps(shared, indent=2) + "\n")
    manifest.append(("settings", SETTINGS, "home"))
    for bot, pairs in reads(declarations, served).items():
        root = f"$HOME/.orca/bots/{bot}/{READS}"
        own = json.loads(json.dumps(shared))
        own["permissions"]["allow"].extend(
            f"Bash({root}/{action}/entry.py *)" for _, action in pairs
        )
        own["permissions"]["deny"].append(f"Edit(/{root}/**)")
        (out / "claude" / "bots" / bot).mkdir()
        (out / "claude" / "bots" / bot / "settings.json.tmpl").write_text(
            json.dumps(own, indent=2) + "\n"
        )
        manifest.append(("settings", f"{bot}/settings.json.tmpl", "home"))


def _render_souls(bots: Path, out: Path, manifest: list) -> None:
    """Each bot's SOUL.md is its job file followed by the part every bot shares."""
    shared = bots / SHARED
    if not shared.is_file():
        return
    for path in sorted(bots.glob("*.md")):
        if path == shared:
            continue
        soul = out / "orca" / "bots" / path.stem / "SOUL.md"
        soul.parent.mkdir(parents=True, exist_ok=True)
        soul.write_text(job(path)[1] + "\n" + shared.read_text())
        manifest.append(("bot", f"{path.stem}/SOUL.md", "home"))


def _shared(claude: dict, contract: dict) -> dict:
    """Every bot's settings, a declared manager's rules.

    Bots keep their home permission mode. Bot settings omit ask menus and the rendered
    contract denies (including GitLab secret-route tokens) apply. Terminal input and prompt
    answers stay out of the explicit allow list and are governed by the agreement and bot rules.
    Keep the compaction and housekeeping hooks. The other hooks track launcher sessions.
    """
    bot = {key: value for key, value in claude.items() if key not in ("hooks", "autoMode")}
    compact = [
        {
            "matcher": entry["matcher"],
            "hooks": [
                *entry["hooks"],
                {"type": "command", "command": "~/.claude/bot-housekeeping-hook.sh compact"},
            ],
        }
        for entry in claude["hooks"].get("SessionStart", [])
        if entry.get("matcher") == "compact"
    ]
    watch_cmd = "~/.claude/bot-housekeeping-hook.sh watch"
    watch = [{"hooks": [{"type": "command", "command": watch_cmd}]}]
    bot["hooks"] = {"SessionStart": compact, "UserPromptSubmit": watch}
    permissions = {key: list(value) for key, value in claude["permissions"].items()}
    permissions["additionalDirectories"] = list(DIRECTORIES)
    helpers, _ = helper_rules(DIRECTORIES[1])
    vault = [f"Bash($HOME/{VAULT_COMMIT} {verb} *)" for verb in ("commit", "adopt")]
    vault.append(f"Bash($HOME/{VAULT_CHECK} *)")
    permissions["allow"].extend([*helpers, *vault])
    without_menus(permissions)
    bot["permissions"] = permissions
    return bot
