"""Launch and confirm an interactive OpenCode worker from its native session store."""

from __future__ import annotations

import json
import os
from pathlib import Path

from slopmeister import paths
from slopmeister.launch import model
from slopmeister.launch.model import BROKER_MARK, NOTICE_VARIABLE, Delivery, Launch, Stop, shq
from slopmeister.launch.target import foreign_found, gated_commands
from slopmeister.opencode import native
from slopmeister.opencode.fetch import command as fetch_command
from slopmeister.removal import SCRATCH
from slopmeister.threads import occupants

SESSION_POLL = 60
# OpenCode appends a project's agent permissions after the launch rules, and the last matching
# rule wins, so a project `"*": "allow"` would lift every launch deny.
FOREIGN = ("opencode.json", "opencode.jsonc", ".opencode")
# OpenCode's own agents that run shell commands.
AGENTS = ("build", "plan", "general", "explore")


def quoted_forms(rule: str, literal: tuple[str, ...] = ()) -> list[str]:
    """OpenCode matches a command with its quotes, so `git 'push'` misses `git push`. Each word
    also gets a form whose `?` matches a quote. A `*` already matches an opening quote."""
    forms = [""]
    for word in rule.split(" "):
        if word == "*" or word in literal:
            options = [word]
        elif word.endswith("*"):
            options = [word, f"?{word}"] if not word.startswith("*") else [word]
        else:
            options = [word, f"{word}?" if word.startswith("*") else f"?{word}?"]
        forms = [f"{form} {option}".lstrip() for form in forms for option in options]
    return forms


def _defaults_guarded(bash: dict[str, str]) -> dict[str, str]:
    if not any(k.startswith("defaults ") and v == "deny" for k, v in bash.items()):
        return {}
    tails = (
        "-g",
        "-g *",
        "?-g?",
        "?-g? *",
        "-globalDomain*",
        "?-globalDomain?*",
        "NSGlobalDomain*",
        "?NSGlobalDomain?*",
        "*.GlobalPreferences*",
    )
    progs = ("defaults", "/usr/bin/defaults", "env *defaults", "*=* *defaults")
    shell_progs = ("defaults", "/usr/bin/defaults", "env *defaults")
    guarded: dict[str, str] = {}
    for action in ("write", "delete"):
        for tail in tails:
            for prog in progs:
                guarded[f"{prog} *{action} {tail}"] = "deny"
            for prog in shell_progs:
                pat = f"{prog} *{action} {tail}"
                guarded[f"*sh -c ?{pat}{'' if pat.endswith('*') else '?'}"] = "deny"
    return guarded


def require(launch: Launch) -> None:
    """Runs before anything is prepared, so a refusal leaves no workspace behind."""
    if found := foreign_found(launch, FOREIGN):
        raise model.die(
            f"OpenCode would also load {found[1]} from {found[0]}, whose rules can lift "
            "Slopmeister's denies; use Claude or Codex, see docs/opencode.md"
        )


def environment(launch: Launch) -> str:
    """The provider key comes from the environment or through op run, never from this file."""
    # The granted roots, the vault and for Slopmeister its checkout, reach OpenCode as the
    # only outside directories it may use without asking, as Claude and Codex receive them.
    granted = launch.grants[1::2]
    rules = {
        **native.permission(launch.unattended),
        "external_directory": {f"{g}/*": "allow" for g in granted},
    }
    # OpenCode refuses what Claude and Codex ask for in a denied plot. The last matching key
    # wins, and these follow every allow.
    bash = rules["bash"]
    # Keep the GitHub rule order. Only literal method and GET words open an explicit read
    # exception. Quoting those words would also grow the repeated maps past Linux's exec limit.
    github = {
        form: value
        for rule, value in bash.items()
        if rule.startswith("gh api ") and rule != "gh api *"
        for form in quoted_forms(rule, literal=("gh", "--method", "-X", "GET"))
    }
    token_prefixes = (
        "glab api ",
        "glab ci get ",
        "glab pipe get ",
        "glab pipeline get ",
        "gh pr merge ",
        "az repos pr update ",
        "glab mr create ",
    )
    token_denies = {
        form: value
        for rule, value in bash.items()
        if rule.startswith(token_prefixes) and value == "deny"
        for form in quoted_forms(
            rule,
            literal=(
                "glab",
                "gh",
                "az",
                "get",
                "pr",
                "merge",
                "repos",
                "update",
                "--status",
                "completed",
                "mr",
                "create",
            ),
        )
    }
    gated = dict.fromkeys(
        (form for rule in gated_commands(launch) for form in quoted_forms(rule)), "deny"
    )
    guarded = github | token_denies | _defaults_guarded(bash) | gated
    rules["bash"] = {k: v for k, v in bash.items() if k not in guarded} | guarded
    # A configured agent's rules follow the top-level ones, also from the operator's own files,
    # and the inline configuration merges last, so each agent that runs commands repeats them.
    agents = {name: {"permission": {"bash": guarded}} for name in AGENTS} if guarded else {}
    # The Claude fallback is off, so the global rules come from the copy home install writes.
    rules_file = str(Path.home() / ".codex/AGENTS.md")
    config = json.dumps(
        {"permission": rules, "agent": agents, "instructions": [rules_file]},
        separators=(",", ":"),
    )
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


def confirm(launch: Launch, delivery: Delivery, marker: float, wait: int = SESSION_POLL) -> None:
    since = int(marker * 1000)
    last = "no OpenCode session read yet"
    for step in (0.0, *model.poll_steps(wait)):
        if step:
            model.pause(step)
        try:
            _, found = native.find(_store(launch), launch.kickoff, since)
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
        f"it with: cd {shq(str(launch.wt))} && opencode session list, then confirm it with "
        "--confirm once it starts.",
    )


def refresh(launch: Launch, delivery: Delivery) -> None:
    """The model appears once the worker answers, so the evidence is exported again."""
    try:
        _, found = native.find(_store(launch), launch.kickoff, 0)
    except native.Blocked:
        return
    if found["session"] == delivery.session:
        _write(Path(delivery.evidence), found, launch.kickoff)
