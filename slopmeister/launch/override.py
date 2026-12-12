"""The models a launch may use: the committed map under the temporary overrides of this host."""

from __future__ import annotations

from dataclasses import dataclass
from datetime import UTC, datetime
import json
from pathlib import Path
import tomllib

from slopmeister.launch.model import Launch, die
from slopmeister.review.config import TERMS, ReviewerConfig, load_config

FILE = ".config/slopmeister/models.toml"
MAP = "slopmeister/review/defaults.toml"
PAUSE = "pause"


@dataclass(frozen=True)
class Models:
    """The committed map and the active entries of the override file, by term or pause and tool."""

    base: ReviewerConfig
    active: dict[tuple[str, str], dict]

    def pick(self, tool: str, term: str) -> tuple[str, str, str]:
        """The model, the effort and the source of one tool's tier."""
        if entry := self.active.get((term, tool)):
            return entry["model"], entry["effort"], _until(entry)
        return *self.base.tier(tool, term), MAP

    def owners(self, model: str) -> set[str]:
        """The tools that the committed map gives this model to."""
        pairs = (table.items() for table in self.base.terms.values())
        owners = {tool for entries in pairs for tool, pair in entries if pair[0] == model}
        return owners | {tool for tool, name in self.base.cheapest.items() if name == model}

    def term(self, tool: str, model: str, record: dict) -> str:
        """The tier a saved model stands for. Two tiers can share a model while an override runs,
        so the tier record of the worker decides first."""
        overridden = (key[0] for key, entry in self.active.items() if entry.get("model") == model)
        found = next(overridden, self.base.tier_of(model))
        if record.get("model") == model:
            found = str(record.get("tier"))
        return found if tool in self.base.terms.get(found, {}) else "default"

    def foreign(self, tool: str, model: str) -> str:
        """Why the tool cannot run this model. A name that the map does not know can run."""
        owners = self.owners(model)
        if not owners or tool in owners:
            return ""
        return f"{tool} cannot run a model of {', '.join(sorted(owners))}"

    def unfit(self, tool: str, model: str) -> str:
        """Why a launch must not start on this model, empty when it can."""
        terms = [term for term in TERMS if tool in self.base.terms[term]]
        used = {self.pick(tool, term)[0] for term in terms}
        mapped = {self.base.tier(tool, term)[0] for term in terms}
        replaced = "an override replaces it" if model in mapped - used else ""
        return self.foreign(tool, model) or replaced


def _until(entry: dict) -> str:
    return f"~/{FILE}, until {entry['until'].isoformat()}"


def _entry(base: ReviewerConfig, section: str, tool: str, entry: object) -> dict:
    """One valid entry. A bad one refuses the launch, because skipping it would quietly bring
    back the model or the tool that it takes away."""
    place = f"~/{FILE} [{section}.{tool}]"
    tools = base.terms.get("default" if section == PAUSE else section, {})
    if tool not in tools:
        raise die(
            f"{place} is unknown, use [<{'|'.join(TERMS)}|{PAUSE}>.<tool>] with a tool that "
            f"has this tier in {MAP}"
        )
    keys = ("reason",) if section == PAUSE else ("model", "effort")
    if not isinstance(entry, dict) or set(entry) != {*keys, "until"}:
        raise die(f"{place} needs exactly the keys {', '.join(keys)} and until")
    for key in keys:
        value = entry[key]
        if not isinstance(value, str) or not value.strip() or not value.isprintable():
            raise die(f"{place} {key} must be one printable line of text")
    if not isinstance(entry["until"], datetime) or entry["until"].tzinfo is None:
        raise die(f"{place} until must be a time with its offset, like 2026-12-31T18:00:00+01:00")
    return entry


def load(now: datetime | None = None) -> Models:
    base = load_config()
    try:
        payload = tomllib.loads((Path.home() / FILE).read_text(encoding="utf-8"))
    except FileNotFoundError:
        payload = {}
    except (OSError, ValueError) as error:
        raise die(f"~/{FILE} is not readable TOML: {error}") from error
    active = {}
    for section, table in payload.items():
        for tool, value in (table if isinstance(table, dict) else {"": None}).items():
            entry = _entry(base, section, tool, value)
            if (now or datetime.now(UTC)) < entry["until"]:
                active[section, tool] = entry
    models = Models(base, active)
    for (section, tool), entry in active.items():
        if section != PAUSE and (wrong := models.foreign(tool, entry["model"])):
            name = json.dumps(entry["model"])
            raise die(f"~/{FILE} [{section}.{tool}] model {name} does not fit, {wrong}")
    return models


def admit(launch: Launch) -> None:
    """Refuse a paused tool and a broken file before anything is created."""
    if launch.tool == "opencode" or launch.abandon:
        return
    if pause := load().active.get((PAUSE, launch.tool)):
        reason = json.dumps(pause["reason"], ensure_ascii=False)
        end = pause["until"].isoformat()
        raise die(f"{launch.tool} is paused until {end}, reason {reason}, see ~/{FILE}")
