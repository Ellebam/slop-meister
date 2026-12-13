"""Launch and confirm an interactive agy worker from its native conversation store."""

from __future__ import annotations

import json
import os
from pathlib import Path
import subprocess

from slopmeister import paths
from slopmeister.agy import native
from slopmeister.agy.rules import GUARD, agy_path_denies
from slopmeister.install.models import PayloadContext
from slopmeister.install.payload import permission_paragraph
from slopmeister.install.prepare import AGY_TOTAL_LIMIT
from slopmeister.install.roles import BYPASS, TERMINAL_INPUT
from slopmeister.install.service_actions import planned_agreement
from slopmeister.launch import model
from slopmeister.launch.model import BROKER_MARK, NOTICE_VARIABLE, Delivery, Launch, Stop, shq
from slopmeister.launch.target import foreign_found, gated_commands
from slopmeister.paths import DIST, ROOT, plot_declarations, session_root
from slopmeister.plots import acceptance, load_all
from slopmeister.removal import SCRATCH
from slopmeister.render.settings import permission_contract
from slopmeister.threads import occupants
from slopmeister.workstation import agy_hooks
from slopmeister.workstation.rules import AGY_LIVE
from slopmeister.workstation.rules import status as policy_status

SETTINGS = DIST / "agy/settings.json"
SESSION_POLL = 60
# agy cuts one rules file above 24,000 bytes; prepare.py writes a .agents/AGENTS.md continuation
# when AGENTS.md exceeds that limit, up to the combined budget proved on agy.
RULES_TOTAL_LIMIT = AGY_TOTAL_LIMIT
# agy would load these as rules or skills beside the agreement the launcher installs.
FOREIGN = ("GEMINI.md", ".agent", "_agents", "_agent")
DOCS = "see docs/agy.md"
# A command no global rule names, so only a guard that reads the session list refuses it.
PROBE = "slopmeister-agy-guard-probe"


def _workspace_path(launch: Launch) -> Path:
    name = getattr(launch, "name", "")
    if launch.directory:
        return Path(os.path.abspath(session_root() / name))
    repo = getattr(launch, "repo", None) or Path.cwd()
    return Path(os.path.abspath(repo / ".worktrees" / name))


def _agreement_size(launch: Launch) -> int:
    """The installed AGENTS.md: the plot render, the permission paragraph, the role texts and
    any compact service-action section, as slopmeister/install/prepare.py joins them."""
    data = load_all(plot_declarations()).get(launch.plot, {})
    target = data.get("target", {})
    repository = target.get("repository", {})
    permission = "-" if launch.directory else repository.get("commit", "-")
    shipping = "deny" if launch.directory else repository.get("shipping", "deny")
    context = PayloadContext(
        ROOT, launch.plot, permission, launch.directory, shipping, acceptance(data)
    )
    # require() admits only an unattended plot, whose agreement carries the bypass role.
    roles = TERMINAL_INPUT + "\n" + BYPASS
    render = (DIST / "codex/plots" / f"{launch.plot}.md").read_bytes().rstrip(b"\n")
    content = render + b"\n\n" + permission_paragraph(context) + b"\n" + roles.encode() + b"\n"
    actions = target.get("service_actions", [])
    if actions:
        content += b"\n" + planned_agreement(_workspace_path(launch), actions).encode()
    return len(content)


def require(launch: Launch) -> None:
    """Runs before anything is prepared, so a refusal leaves no workspace behind."""
    target = load_all(plot_declarations()).get(launch.plot, {}).get("target", {})
    # agy has no approval menu, so it runs only where the plot opted out of asking first.
    if target.get("unattended") is not True:
        raise model.die(
            f"plot '{launch.plot}' does not set target.unattended = true, and agy cannot ask "
            f"before a command; use Claude or Codex, {DOCS}"
        )
    size = _agreement_size(launch)
    if size > RULES_TOTAL_LIMIT:
        raise model.die(
            f"plot '{launch.plot}' gives a {size}-byte agreement and agy reads at most "
            f"{RULES_TOTAL_LIMIT} bytes across its agreement files; use Claude or Codex, {DOCS}"
        )
    # A user-level true is inherited over the launch's false, so the worker could spend credits.
    user = native.store(Path.home()) / "settings.json"
    try:
        credits = json.loads(user.read_text()).get("useG1Credits") if user.exists() else None
    except (OSError, ValueError, AttributeError) as error:
        raise model.die(f"cannot read useG1Credits from {user}: {error}, {DOCS}") from error
    if credits not in (None, False):
        raise model.die(
            f"{user} sets useG1Credits, so agy may spend paid AI credits; "
            f"remove that key first, {DOCS}"
        )
    if found := foreign_found(launch, FOREIGN):
        place, name = found
        raise model.die(f"agy would also load {name} from {place}; use Claude or Codex, {DOCS}")
    _require_guard(launch)


def git_denies(launch: Launch) -> list[str]:
    return [f"command({words})" for words in gated_commands(launch)]


def _guard_answer(cwd: Path, session: list[str]) -> dict:
    """Run the installed hook on the probe as agy runs it."""
    hook = GUARD["PreToolUse"][0]["hooks"][0]
    assert isinstance(hook, dict)
    command = hook["command"]
    timeout = hook["timeout"]
    assert isinstance(command, str) and isinstance(timeout, int | float)
    event = json.dumps({"toolCall": {"args": {"CommandLine": PROBE}}, "cwd": str(cwd)})
    env = {**os.environ, "SLOPMEISTER_AGY_DENY": json.dumps(session)}
    try:
        done = subprocess.run(
            [os.path.expanduser(word) for word in command.split()],
            input=event, env=env, capture_output=True, text=True, timeout=timeout,
        )  # fmt: skip
        answer = json.loads(done.stdout)
    except OSError, ValueError, subprocess.TimeoutExpired:
        return {}
    return answer if isinstance(answer, dict) else {}


def _guard_refuses_session_denies(cwd: Path) -> bool:
    """Only the session list may change the answer, so a global rule that names the probe
    cannot pass for a guard that reads the list."""
    if agy_hooks.status(Path.home()) != "unchanged":
        return False
    denied = _guard_answer(cwd, [f"command({PROBE})"])
    return (
        _guard_answer(cwd, []).get("decision") == "allow"
        and denied.get("decision") == "deny"
        and PROBE in str(denied.get("reason"))
    )


def _require_guard(launch: Launch) -> None:
    """agy refuses the global and the plot's Git denies only through the installed guard, and
    a guard from before session denies existed would let every Git deny through. The guard reads
    the global denies from the installed agy settings, so stale settings would let them through."""
    if policy_status(Path.home(), AGY_LIVE) != "unchanged":
        raise model.die(
            f"the agy guard reads the global denies from {AGY_LIVE}, which is missing or "
            f"out of date; run task home:install, {DOCS}"
        )
    if not _guard_refuses_session_denies(launch.repo or Path.cwd()):
        raise model.die(
            f"agy refuses denied commands only through the installed guard, which is missing or "
            f"does not refuse session denies yet; run task home:install, {DOCS}"
        )


def settings(launch: Launch) -> str:
    """The granted roots, the vault and for Slopmeister its checkout, are the only outside
    directories agy may use without asking, as Claude and Codex receive them. They are no
    --add-dir, because agy loads rules and skills from every added folder."""
    rules = json.loads(SETTINGS.read_text())
    # Trust for this session only, so the worker opens without the folder trust question.
    rules["trustedWorkspaces"] = [os.path.realpath(launch.wt)]
    granted = launch.grants[1::2]
    rules["permissions"]["allow"] += [
        f"{kind}({root})" for root in granted for kind in ("read_file", "write_file")
    ]
    contract = permission_contract(ROOT / "src/permissions.toml")
    rules["permissions"]["deny"] += agy_path_denies(contract, Path.home(), launch.wt)
    rules["permissions"]["deny"] += git_denies(launch)
    return json.dumps(rules, separators=(",", ":"))


def environment(launch: Launch) -> str:
    """agy applies no deny list itself. The guard hook inherits this environment, which the
    worker's shell cannot change, and refuses the session's Git denies from it."""
    wt = shq(str(launch.wt))
    denies = json.dumps(git_denies(launch), separators=(",", ":"))
    # The resuming shell may name another vault than the one this launch granted.
    vault = "".join(shq(value) + " " for value in paths.vault_env(launch.vault))
    return (
        f"env {vault}{BROKER_MARK} SLOPMEISTER_SESSION_WORKSPACE={wt} "
        f"SLOPMEISTER_AGY_DENY={shq(denies)} "
        f"TMPDIR={shq(str(launch.wt / SCRATCH))} {shq(launch.agy_bin)} "
        f"--settings {shq(settings(launch))}"
    )


def line(launch: Launch) -> str:
    selected = f" --model {shq(launch.model)}" if launch.model_set else ""
    wt = shq(str(launch.wt))
    prompt = f'"$(cat {shq(str(launch.kickoff_file))})${{{NOTICE_VARIABLE}}}"'
    return f"cd {wt} && {environment(launch)}{selected} -i {prompt}"


def resume(launch: Launch, session: str) -> str:
    """A resumed worker keeps the launch's permission rules."""
    return f"cd {shq(str(launch.wt))} && {environment(launch)} --conversation {shq(session)}"


def pids(launch: Launch) -> list[int]:
    candidates = occupants.matching("agy", exact=True)
    if not candidates:
        return []
    args_map = occupants.args_by_pid(candidates)
    non_helpers = []
    for pid in candidates:
        text = args_map.get(pid)
        if not text:
            text = occupants.process_text(pid, "args=")
        if text and not occupants.AGY_HELPER_ARGS.search(text):
            non_helpers.append(pid)
    if not non_helpers:
        return []
    target_cwd = os.path.realpath(launch.wt)
    cwds = occupants.cwds_by_pid(non_helpers)
    matched = []
    for pid in non_helpers:
        location = cwds.get(pid)
        if not location:
            location = occupants.cwd(pid)
        if location == target_cwd:
            matched.append(pid)
    return matched


def evidence_path(launch: Launch) -> Path:
    return launch.state_dir / f"{launch.name}.agy.jsonl"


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


def _root() -> Path:
    return native.store(Path.home())


def confirm(launch: Launch, delivery: Delivery, marker: float, wait: int = SESSION_POLL) -> None:
    last = "no agy conversation read yet"
    for step in (0.0, *model.poll_steps(wait)):
        if step:
            model.pause(step)
        try:
            found = native.find(_root(), launch.wt, launch.kickoff, marker)
        except native.Blocked as blocked:
            last = str(blocked)
            continue
        _write(evidence_path(launch), found, launch.kickoff)
        delivery.evidence, delivery.session = str(evidence_path(launch)), found["session"]
        return
    raise Stop(
        1,
        f"plot-session: process {delivery.pid} is live in {launch.wt} but its kickoff is not "
        f"proven after {wait}s: {last}\nNever relaunch over the live process, inspect "
        "it in its Orca terminal, then confirm it with --confirm once it starts.",
    )


def refresh(launch: Launch, delivery: Delivery) -> None:
    """The model appears once the worker answers, so the evidence is read again."""
    try:
        found = native.find(_root(), launch.wt, launch.kickoff, 0, delivery.session)
    except native.Blocked:
        return
    _write(Path(delivery.evidence), found, launch.kickoff)
