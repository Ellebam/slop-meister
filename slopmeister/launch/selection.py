"""Settle the model and the effort of a launch, and report the model with its source."""

from __future__ import annotations

from dataclasses import dataclass
import json
import os
import shlex
import stat

from slopmeister.launch import arguments, override, tier
from slopmeister.launch.model import Launch


def _saved_tokens(launch: Launch) -> list[str] | None:
    """The tokens of the replaced worker's saved line, None without a saved file."""
    # workspace.adopt refuses an unusable state path or a non-regular file before anything is
    # touched, and a nonblocking open keeps a FIFO from hanging the launch before that.
    try:
        descriptor = os.open(launch.command_file, os.O_RDONLY | os.O_NONBLOCK)
    except FileNotFoundError, NotADirectoryError:
        return None
    with os.fdopen(descriptor) as stream:
        if not stat.S_ISREG(os.fstat(descriptor).st_mode):
            return None
        lines = stream.read().splitlines()
    return shlex.split(lines[-1]) if lines else []


def _saved_tail(launch: Launch) -> list[str]:
    """The tokens of the replaced worker's saved line before its kickoff separator."""
    tokens = _saved_tokens(launch)
    if tokens is None:
        return []
    if "--" not in tokens:
        raise ValueError(f"saved command has no kickoff separator: {launch.command_file}")
    return tokens[: len(tokens) - 1 - tokens[::-1].index("--")]


# The model option and the kickoff option that follows it in each tool's saved line.
SAVED_MODEL = {"agy": ("--model", "-i"), "opencode": ("-m", "--prompt")}


def _saved_model(launch: Launch) -> str | None:
    """The model before the kickoff option of the replaced agy or OpenCode worker's saved line."""
    option, kickoff = SAVED_MODEL[launch.tool]
    tokens = _saved_tokens(launch) or []
    head = tokens[: tokens.index(kickoff)] if kickoff in tokens else []
    return head[head.index(option) + 1] if option in head[:-1] else None


def native(tool: str, setting: str, value: str) -> list[str]:
    if setting == "model":
        return ["--model", value]
    return ["--effort", value] if tool == "claude" else ["-c", f'model_reasoning_effort="{value}"']


def _model(tool: str, tokens: list[str]) -> str:
    """The model that native tokens select. A client takes the last of several."""
    return "".join(arguments.named_models(tool, tokens)[-1:])


@dataclass(frozen=True)
class Worker:
    """What the saved line of a replaced worker names."""

    tool: str
    model: str = ""
    effort: tuple[str, ...] = ()


def _worker(launch: Launch, named: str) -> Worker:
    tool = launch.tool
    if not launch.redispatch or launch.tier:
        return Worker(tool)
    if tool in SAVED_MODEL:
        return Worker(tool, _saved_model(launch) or "")
    if named and arguments.selector(tool, launch.extra, "effort"):
        return Worker(tool)
    tokens = _saved_tail(launch)
    if tokens:
        # Only a Codex line sets its store under this name.
        tool = "codex" if any(token.startswith("CODEX_HOME=") for token in tokens) else "claude"
    # Another tool does not know the effort option of the old one.
    effort = arguments.selector(tool, tokens, "effort") if tool == launch.tool else []
    return Worker(tool, _model(tool, tokens), tuple(effort))


def _name(launch: Launch, model: str) -> None:
    """Make this the only model that the launch names. Codex refuses a second model option."""
    while old := arguments.selector(launch.tool, launch.extra, "model"):
        starts = range(len(launch.extra))
        at = next(i for i in starts if launch.extra[i : i + len(old)] == old)
        del launch.extra[at : at + len(old)]
    launch.model, launch.model_set, launch.claim_model = model, True, model


def _why(launch: Launch, models: override.Models, named: str, worker: Worker) -> str:
    """Why the launch cannot start on the named or the saved model, empty when it can."""
    wanted = named or worker.model
    if not wanted:
        return ""
    if not named and worker.tool != launch.tool:
        return f"the replaced worker ran on {worker.tool}"
    return models.unfit(launch.tool, wanted)


def _settle(launch: Launch, named: str, worker: Worker) -> tuple[str, str, str]:
    """The model, the effort of its tier and why the wanted model gave way. Reports the model."""
    wanted = named or worker.model
    models, record = override.load(), tier.record(launch)
    term = launch.tier or models.term(launch.tool, wanted, record)
    model, effort, source = models.pick(launch.tool, term)
    why = _why(launch, models, named, worker)
    # JSON encoding keeps a model name from injecting terminal controls into the report.
    if why:
        moved = f"from {json.dumps(wanted)} to {json.dumps(model)}"
        print(f"plot-session: model changed {moved}, {why} (from {source})")
        _name(launch, model)
    else:
        if wanted:
            model, source = wanted, "the command line" if named else "the saved command"
        print(f"plot-session: model {json.dumps(model)} (from {source})")
    overridden = model != wanted and (term, launch.tool) in models.active
    if overridden and not launch.tier:
        # Only a record tells the next redispatch the tier of a model that an override gave.
        launch.tier, launch.tier_reason = term, str(record.get("reason", ""))
    if launch.tier:
        _name(launch, model)
    return model, effort, why


def select(launch: Launch) -> None:
    """Settle the model and the effort, and report the model with its source. A model that the
    tool cannot use gives way to the tool's own model for that tier. A redispatched worker
    otherwise keeps its saved choice. Runs before anything is prepared or closed."""
    if launch.abandon:
        return
    named = launch.model if launch.model_set else _model(launch.tool, launch.extra)
    if len(arguments.named_models(launch.tool, launch.extra)) > 1:
        _name(launch, named)
    worker = _worker(launch, named)
    if launch.tool == "opencode":
        launch.model = named or worker.model
        launch.model_set = bool(launch.model)
        return
    model, effort, why = _settle(launch, named, worker)
    if launch.tool == "agy":
        # The model name carries the effort, so the model is the whole selection.
        launch.model, launch.model_set = model, True
        return
    chosen = [] if named or launch.model_set else list(native(launch.tool, "model", model))
    if not arguments.selector(launch.tool, launch.extra, "effort"):
        saved = () if why else worker.effort
        chosen += saved or native(launch.tool, "effort", effort)
    launch.extra[:0] = chosen
