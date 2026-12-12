"""Reload a running session's agreements and skills from its source checkout's merged rules."""

from __future__ import annotations

import dataclasses
import fcntl
import json
from pathlib import Path
import subprocess

from slopmeister.install import check
from slopmeister.install import snapshot as session_snapshot
from slopmeister.install.models import InstallContext, InstallRequest, PayloadContext
from slopmeister.install.payload import ACCEPTANCE_LINE, payload
from slopmeister.install.preflight import git, refuse, safe_path
from slopmeister.install.prepare import (
    AGY_OVERFLOW_PATH,
    AGY_TOTAL_LIMIT,
    _agy_continuation,
    _context,
    _service_actions,
    _terminal_role,
)
from slopmeister.install.roles import BYPASS, HOUSEKEEPING, WEEKLY
from slopmeister.install.workspace import (
    _discard,
    _save_snapshot,
    lock_service_actions,
    remove,
    write_file,
)
from slopmeister.plots.declaration import ACCEPTANCE, acceptance
from slopmeister.removal import SCRATCH
from slopmeister.session import git_environment, launch_identity
from slopmeister.session.repositories import save

RELOAD_ROOTS = ("AGENTS.md", "CLAUDE.md", ".agents/skills", ".claude/skills")
OPTIONAL_ROOTS = (AGY_OVERFLOW_PATH,)
UNSAVED_ROLES = tuple(text.split(".", 1)[0] for text in (WEEKLY, HOUSEKEEPING))
STATE_FILES = (session_snapshot.DIRECTORY, "config-install.py")
REMOTE_SECONDS = 30


def _origin_main(root: Path) -> bytes:
    """A stalled remote or a credential prompt refuses the reload instead of blocking the worker."""
    command = ["git", "-C", str(root), "ls-remote", "origin", "refs/heads/main"]
    environment = {**git_environment.child(), "GIT_TERMINAL_PROMPT": "0"}
    try:
        result = subprocess.run(command, capture_output=True, stdin=subprocess.DEVNULL,
                                env=environment, timeout=REMOTE_SECONDS)  # fmt: skip
    except subprocess.TimeoutExpired:
        refuse(f"origin main did not answer within {REMOTE_SECONDS} seconds, reload again later")
    if result.returncode:
        refuse("Git could not read origin main: " + result.stderr.decode(errors="replace").strip())
    return result.stdout.split(b"\t", 1)[0].strip()


def _reload_source(root: Path, state: dict) -> None:
    """A reload takes only rules merged to main, from the checkout that launched the session."""
    if str(root) != state.get("source_root"):
        refuse(f"reload this session with {state.get('source_root')}/bin/slopmeister")
    # The payload walks the rendered tree, so an ignored file there is a rule Git never merged.
    rows = git(root, ("status", "--porcelain", "-z", "--ignored")).split(b"\0")
    if any(row and (not row.startswith(b"!! ") or row.startswith(b"!! dist/")) for row in rows):
        refuse(
            "the Slopmeister checkout has uncommitted changes or ignored files under dist, "
            "reload takes only merged rules"
        )
    if git(root, ("rev-parse", "HEAD")).strip() != _origin_main(root):
        refuse("the Slopmeister checkout is not at origin main, update it and reload again")


def _reload_context(request: InstallRequest) -> tuple[InstallContext, dict[str, bytes]]:
    """The launch role comes from saved state and the agreement, never from new arguments."""
    probe = _context(request)
    state = check.check(
        check.CheckContext(probe.repo, request.target, probe.permission, probe.grants)
    )
    _reload_source(probe.root, state)
    agreements = {name: (probe.repo / name).read_bytes() for name in RELOAD_ROOTS[:2]}
    if any(role.encode() in text for role in UNSAVED_ROLES for text in agreements.values()):
        refuse("a weekly session keeps its launch rules, start a fresh session")
    saved = {key: state.get(key) for key in ("proof_owner", "session", "manager_run")}
    context = _context(dataclasses.replace(request, **saved))
    launched = (state.get("shipping", "deny"), state.get("service_actions", []))
    if (context.shipping, context.state["service_actions"]) != launched or not _same_acceptance(
        acceptance(context.data), agreements["AGENTS.md"]
    ):
        refuse("plot permissions changed since launch, start a fresh session for new rules")
    context.state_dir = check.state_directory(context.repo)[0]
    return context, agreements


def _same_acceptance(current: str, agreement: bytes) -> bool:
    """The launched agreement names the acceptance, and one launched before the setting had
    the baseline."""
    if ACCEPTANCE_LINE.encode() not in agreement:
        return current == ACCEPTANCE[0]
    return f"{ACCEPTANCE_LINE}{current},".encode() in agreement


def _saved_tool(workspace: Path) -> str | None:
    try:
        record = launch_identity.path(workspace)
        tool = launch_identity.private_json(record, "launcher identity file").get("tool")
    except OSError, ValueError:
        return None
    return tool if isinstance(tool, str) else None


def _launch_text(context: InstallContext, launched: dict[str, bytes]) -> None:
    """Authority text keeps its launch form, a reload only brings new rules.
    The installed service actions stay fixed, so their command text must match the launch."""
    _terminal_role(context)
    bypass = BYPASS.encode()
    if any((bypass in context.files[name][0]) != (bypass in launched[name]) for name in launched):
        refuse("the plot's unattended choice changed since launch, start a fresh session")
    rules = {name: context.files[name][0] for name in launched}
    _service_actions(context)
    for name, text in launched.items():
        if not text.endswith(context.files[name][0][len(rules[name]) :]):
            refuse("service actions changed since launch, start a fresh session for new rules")
    size = len(context.files["AGENTS.md"][0])
    if size > AGY_TOTAL_LIMIT and _saved_tool(context.repo) == "agy":
        refuse(
            f"plot '{context.request.target}' gives a {size}-byte agreement and agy reads at most "
            f"{AGY_TOTAL_LIMIT} bytes across its agreement files; keep the current rules or start "
            "a fresh Claude or Codex session"
        )
    _agy_continuation(context)


def _install(context: InstallContext, state: dict, files: dict, snapshot: Path) -> None:
    repo, state_dir = context.repo, context.state_dir
    assert state_dir is not None
    snapshot.rename(state_dir / session_snapshot.DIRECTORY)
    for relative, value in files.items():
        write_file(repo / relative, value)
    root = state_dir / session_snapshot.DIRECTORY
    digests = session_snapshot.state_entries(state_dir, root)
    state.update(
        helper_sha256=digests["config-install.py"],
        snapshot_sha256=session_snapshot.digest(root / session_snapshot.MANIFEST),
        source_identity=session_snapshot.source_identity(context.root),
    )
    save(state_dir / "state.json", state)
    lock_service_actions(repo, (repo / ".codex/service-actions").is_dir())
    _save_snapshot(repo, state_dir, [*RELOAD_ROOTS, *OPTIONAL_ROOTS])


def _stage_moves(moves: list[tuple[Path, Path]], optional: frozenset[Path]) -> None:
    # A rename keeps each locked fixed skill and every mode, so a restore is exact.
    for current, kept in moves:
        if current in optional and not current.exists():
            continue
        kept.parent.mkdir(parents=True, exist_ok=True)
        current.rename(kept)


def _restore(
    context: InstallContext,
    moves: list[tuple[Path, Path]],
    saved: bytes,
    optional: frozenset[Path] = frozenset(),
) -> None:
    repo, state_dir = context.repo, context.state_dir
    assert state_dir is not None
    for current, kept in moves:
        if kept.exists():
            _discard(current) if current.is_dir() else remove(current)
            kept.rename(current)
        elif current in optional and current.exists():
            remove(current)
    (state_dir / "state.json").write_bytes(saved)
    lock_service_actions(repo, (repo / ".codex/service-actions").is_dir())


def _swap(context: InstallContext, files: dict) -> None:
    """Replace the rule trees and the snapshot together, or restore the verified launch copies."""
    repo, state_dir = context.repo, context.state_dir
    assert state_dir is not None
    staging = (repo / SCRATCH / "rules-reload", state_dir / "reload", state_dir / "reload-old")
    required = [(repo / name, staging[0] / name) for name in RELOAD_ROOTS]
    required += [(state_dir / name, staging[2] / name) for name in STATE_FILES]
    optional = [(repo / name, staging[0] / name) for name in OPTIONAL_ROOTS]
    moves = required + optional
    optional_paths = frozenset(current for current, _ in optional)
    created_optional = frozenset(current for current in optional_paths if not current.exists())
    # The staging folders are shared, so a waiting reload must not clear a running one's copies.
    with (state_dir / "repositories.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        for path in staging:
            safe_path(path)
            _discard(path)
        snapshot = session_snapshot.write(context.root, staging[1])
        # A repository add saves its member under this lock, so its record is read only here.
        saved = (state_dir / "state.json").read_bytes()
        try:
            _stage_moves(moves, optional_paths)
            _install(context, json.loads(saved), files, snapshot)
            check.check(
                check.CheckContext(repo, context.request.target, context.permission, context.grants)
            )
        except BaseException:
            _restore(context, moves, saved, created_optional)
            raise
        for path in staging:
            _discard(path)


def reload(request: InstallRequest) -> None:
    """Write the current agreements and skills into a verified running session, in place.
    Native settings, permission rules and service actions stay as the session launched."""
    context, launched = _reload_context(request)
    payload_context = PayloadContext(
        context.root,
        request.target,
        context.permission,
        context.directory,
        context.shipping,
        acceptance(context.data),
    )
    context.files, context.settings = payload(payload_context)
    _launch_text(context, launched)
    assert context.state_dir is not None
    snapshot = context.state_dir / session_snapshot.DIRECTORY
    session_snapshot.bake(context.files, snapshot, companion=bool(context.request.session))
    files = {name: value for name, value in context.files.items() if _reloaded(name)}
    _swap(context, files)


def _reloaded(name: str) -> bool:
    return any(
        name == root or name.startswith(root + "/") for root in (*RELOAD_ROOTS, *OPTIONAL_ROOTS)
    )
