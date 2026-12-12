"""Verify a prepared session against its saved configuration snapshot."""

from __future__ import annotations

from dataclasses import dataclass
import hashlib
import json
from pathlib import Path
import re

from slopmeister.errors import SlopmeisterError
from slopmeister.install import snapshot as session_snapshot
from slopmeister.install.preflight import (
    ROOTS,
    directory_parent,
    refuse,
    repository_info,
    repository_paths,
    safe_path,
    setting,
)
from slopmeister.install.workspace import worktree_relative
from slopmeister.session.verify import (
    Restore,
    apply_restore,
    compare,
    missing_directories,
    plan_restore,
    snapshot,
)

VERSION = 3


@dataclass(frozen=True)
class CheckContext:
    repo: Path
    target: str
    permission: str
    grants: list[str]
    # Recovery callers put Git-written delivered entries back, a drift report only reads.
    restore: bool = True


@dataclass(frozen=True)
class CheckedState:
    context: CheckContext
    state_dir: Path
    state: dict
    roots: list[str]


def state_directory(repo: Path) -> tuple[Path, bool]:
    directory = not (repo / ".git").exists()
    if directory:
        directory_parent(repo)
        return repo / ".slopmeister-config", True
    _, gitdir = repository_paths(repo)
    return gitdir / "slopmeister-config", False


def _identity(state: dict, context: CheckContext, directory: bool) -> None:
    if state.get("worktree") != str(context.repo):
        refuse(
            f"this workspace moved from {state.get('worktree')} to {context.repo} and its saved "
            "configuration cannot verify it; no automatic recovery exists, do not commit or push, "
            "stop and report this to the operator"
        )
    expected = (
        state["version"] == VERSION
        and state["plot"] == context.target
        and state["commit"] == context.permission
        and state["directory"] == directory
        and state["grants"] == context.grants
    )
    if not expected:
        refuse("saved configuration identity or permission disagrees with this launch")
    if state.get("shipping", "deny") not in ("allow", "deny"):
        refuse("saved shipping permission is invalid")


def _roots(state: dict) -> list[str]:
    roots = state["roots"]
    unsafe = (
        not isinstance(roots, list)
        or any(
            not isinstance(path, str)
            or path.startswith("/")
            or any(part in ("", ".", "..") for part in path.split("/"))
            for path in roots
        )
        or not set(ROOTS).issubset(roots)
    )
    if unsafe:
        refuse("saved configuration roots are incomplete or unsafe")
    return roots


def _files(checked: CheckedState) -> Restore | None:
    context, state_dir, state, roots = (
        checked.context,
        checked.state_dir,
        checked.state,
        checked.roots,
    )
    selected = [path for path in roots if path != state["allocation"]]
    planned = plan_restore(context.repo, state, state_dir, selected) if context.restore else None
    compare(planned.expected if planned else snapshot(context.repo, selected), state["files"])
    if missing_directories(context.repo, planned):
        refuse("saved configuration lacks a required native directory")
    helper = state_dir / "config-install.py"
    safe_path(helper)
    if hashlib.sha256(helper.read_bytes()).hexdigest() != state["helper_sha256"]:
        refuse("saved configuration helper has changed")
    if not state.get("snapshot_sha256"):
        refuse("saved configuration lacks its snapshot record")
    try:
        session_snapshot.verify(state_dir, state["snapshot_sha256"])
    except SlopmeisterError as error:
        refuse(str(error))
    return planned


def _delivery_isolation(checked: CheckedState, excludes_file: str | None = None) -> None:
    context, state_dir, state = (
        checked.context,
        checked.state_dir,
        checked.state,
    )
    if not re.fullmatch(r"[0-9a-f]{40}|[0-9a-f]{64}", state["baseline"]):
        refuse("saved repository baseline is invalid")
    expected = worktree_relative(context.repo, state_dir / "exclude")
    observed = (
        setting(context.repo, "core.excludesFile") if excludes_file is None else excludes_file
    )
    if observed != expected:
        refuse("saved delivery exclusion is not wired to this worktree")
    safe_path(state_dir / "exclude")
    digest = hashlib.sha256((state_dir / "exclude").read_bytes()).hexdigest()
    if digest != state["exclude_sha256"]:
        refuse("saved ignore rules have changed")


def check(context: CheckContext) -> dict:
    directory = not (context.repo / ".git").exists()
    excludes_file: str | None = None
    if directory:
        directory_parent(context.repo)
        state_dir = context.repo / ".slopmeister-config"
    else:
        _, gitdir, excludes_file = repository_info(context.repo)
        state_dir = gitdir / "slopmeister-config"
    safe_path(state_dir / "state.json")
    state = json.loads((state_dir / "state.json").read_text())
    _identity(state, context, directory)
    roots = _roots(state)
    checked = CheckedState(context, state_dir, state, roots)
    planned = _files(checked)
    if not directory:
        _delivery_isolation(checked, excludes_file)
    if planned:
        apply_restore(context.repo, state_dir, planned, state)
    print("Slopmeister configuration verified")
    return state
