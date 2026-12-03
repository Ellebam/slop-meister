"""Launch and confirm an interactive OpenCode worker from its native session store."""

from __future__ import annotations

import json
import os
from pathlib import Path

from slopmeister import paths
from slopmeister.launch import model
from slopmeister.launch.model import BROKER_MARK, NOTICE_VARIABLE, Delivery, Launch, Stop, shq
from slopmeister.opencode import native
from slopmeister.opencode.fetch import command as fetch_command
from slopmeister.removal import SCRATCH
from slopmeister.threads import occupants

SESSION_POLL = 60


def environment(launch: Launch) -> str:
    """The provider key comes from the environment or through op run, never from this file."""
    # The granted roots, the vault and for Slopmeister its checkout, reach OpenCode as the
    # only outside directories it may use without asking, as Claude and Codex receive them.
    granted = launch.grants[1::2]
    rules = {
        **native.permission(launch.unattended),
        "external_directory": {f"{g}/*": "allow" for g in granted},
    }
    # The Claude fallback is off, so the global rules come from the copy home install writes.
    rules_file = str(Path.home() / ".codex/AGENTS.md")
    config = json.dumps({"permission": rules, "instructions": [rules_file]}, separators=(",", ":"))
    wt = shq(str(launch.wt))
    # The shell may name another vault than the one this launch granted.
    vault = "".join(shq(value) + " " for value in paths.vault_env(launch.vault))
    # The fetch script resolves the configured keys the running shell lacks, so the command
    # carries no reference and keeps the launcher's own variables.
    fetch = " ".join(shq(part) for part in fetch_command()) + " "
    return (
        f"env {vault}OPENCODE_DISABLE_CLAUDE_CODE=1 {BROKER_MARK} "
        f"SLOPMEISTER_SESSION_WORKSPACE={wt} TMPDIR={shq(str(launch.wt / SCRATCH))} "
        f"OPENCODE_CONFIG_CONTENT={shq(config)} {fetch}{shq(launch.opencode_bin)}"
    )


def line(launch: Launch) -> str:
    selected = f" -m {shq(launch.model)}" if launch.model_set else ""
    wt = shq(str(launch.wt))
    prompt = f'"$(cat {shq(str(launch.kickoff_file))})${{{NOTICE_VARIABLE}}}"'
    return f"cd {wt} && {environment(launch)} {wt}{selected} --prompt {prompt}"


def resume(launch: Launch, session: str) -> str:
    """A resumed worker keeps the launch's key route and permission rules."""
    return f"cd {shq(str(launch.wt))} && {environment(launch)} -s {shq(session)}"


def pids(launch: Launch) -> list[int]:
    return [
        pid
        for pid in occupants.matching("opencode", exact=True)
        if occupants.cwd(pid) == os.path.realpath(launch.wt)
    ]


def _store(launch: Launch) -> native.Store:
    return native.Store(launch.opencode_bin, launch.wt, os.environ)


def evidence_path(launch: Launch) -> Path:
    return launch.state_dir / f"{launch.name}.opencode.jsonl"


def _write(path: Path, found: dict, prompt: str) -> None:
    """Claude-shaped rows, so the model report and the claim check read them unchanged."""
    ids = {"sessionId": found["session"], "cwd": found["directory"]}
    rows = [{"type": "user", **ids, "message": {"role": "user", "content": prompt}}]
    rows += [{"type": "assistant", **ids, "message": {"model": name}} for name in found["models"]]
    # The rows carry the kickoff, so they get the kickoff file's own 0600 mode.
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC | os.O_NOFOLLOW, 0o600)
    os.fchmod(fd, 0o600)
    with os.fdopen(fd, "w") as stream:
        stream.write("".join(json.dumps(row) + "\n" for row in rows))


def confirm(launch: Launch, delivery: Delivery, marker: float) -> None:
    since = int(marker * 1000)
    for _ in range(SESSION_POLL):
        try:
            _, found = native.find(_store(launch), launch.kickoff, since)
        except native.Blocked as blocked:
            last = str(blocked)
            model.pause(1)
            continue
        _write(evidence_path(launch), found, launch.kickoff)
        delivery.evidence, delivery.session = str(evidence_path(launch)), found["session"]
        return
    raise Stop(
        1,
        f"plot-session: process {delivery.pid} is live in {launch.wt} but its kickoff is not "
        f"proven after {SESSION_POLL}s: {last}\nNever relaunch over the live process, inspect "
        f"it with: cd {shq(str(launch.wt))} && opencode session list",
    )


def refresh(launch: Launch, delivery: Delivery) -> None:
    """The model appears once the worker answers, so the evidence is exported again."""
    try:
        _, found = native.find(_store(launch), launch.kickoff, 0)
    except native.Blocked:
        return
    if found["session"] == delivery.session:
        _write(Path(delivery.evidence), found, launch.kickoff)
