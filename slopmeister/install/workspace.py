"""Mutate a validated session workspace and install its fixed configuration."""

from __future__ import annotations

import fcntl
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import stat

from slopmeister.install import snapshot as session_snapshot
from slopmeister.install.models import InstallContext
from slopmeister.install.preflight import (
    DIRECTORIES,
    NATIVE_DIRS,
    ROOTS,
    GitOptions,
    configuration_roots,
    directory_parent,
    git,
    protected,
    refuse,
    repository_paths,
    safe_path,
)
from slopmeister.removal import SCRATCH
from slopmeister.render.settings import TOOL_TIMEOUT, bypass_rule, without_menus
from slopmeister.session.repositories import save
from slopmeister.session.verify import keep_copies, snapshot


def remove(path: Path) -> None:
    if path.is_symlink() or path.is_file():
        path.unlink()
    elif path.is_dir():
        shutil.rmtree(path)


def write_file(path: Path, value: tuple[bytes, int]) -> None:
    """Content is written owner-only, so a private file is never readable before its chmod."""
    content, mode = value
    path.parent.mkdir(parents=True, exist_ok=True)
    path.unlink(missing_ok=True)
    with os.fdopen(os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "wb") as stream:
        stream.write(content)
    path.chmod(mode)


FIXED = ("ci-rerun", "deliver")


def lock_service_actions(repo: Path, enabled: bool) -> None:
    roots = (
        [repo / native / "service-actions" for native in (".codex", ".claude")] if enabled else []
    )
    # Fixed helper entries run without approval, so a session must not be able to replace them.
    natives = (".agents", ".claude")
    fixed = [repo / native / "skills" / skill for native in natives for skill in FIXED]
    roots.extend(root for root in fixed if root.is_dir())
    for root in roots:
        for path in [root, *root.rglob("*")]:
            if root.name in FIXED or path.is_dir():
                path.chmod(0o555 if path.is_dir() else 0o444)


def worktree_relative(repo: Path, path: Path) -> str:
    """Git resolves the private exclusion file from the worktree root."""
    return os.path.relpath(path.resolve(), repo.resolve())


def prepare_repository(context: InstallContext) -> bool:
    push = _push_branch(context.repo, context.request.push_branch)
    common, gitdir = repository_paths(context.repo)
    baseline = git(context.repo, ("rev-parse", "--revs-only", "HEAD^{commit}")).decode().strip()
    entries = git(context.repo, ("ls-tree", "-rz", baseline)).split(b"\0") if baseline else []
    roots = configuration_roots(entries)
    if git(context.repo, ("ls-files", "--", ":(literal)" + SCRATCH)):
        refuse("session scratch basename is tracked in the repository")
    allocation = context.request.allocation
    if allocation:
        if git(context.repo, ("ls-files", "--", ":(literal)" + allocation)):
            refuse("allocation basename is tracked in the repository")
        roots.append(allocation)
    _configuration_paths(context.repo, roots)
    if context.request.action == "--preflight":
        safe_path(context.repo / ".worktrees")
        print("Slopmeister configuration preflight passed")
        return False
    _linked_worktree(context.repo, common, gitdir)
    context.common, context.gitdir, context.roots = common, gitdir, roots
    context.state_dir = gitdir / "slopmeister-config"
    _pristine(context)
    context.state.update(
        baseline=baseline or git(context.repo, ("mktree",), GitOptions(data=b"")).decode().strip(),
        ship_target=_ship_target(context.repo, push),
    )
    return True


def _configuration_paths(repo: Path, roots: list[str]) -> None:
    for relative in roots:
        path = repo / relative
        safe_path(path, link=True)
        if (
            path.name in NATIVE_DIRS
            and path.exists()
            and not path.is_dir()
            and not path.is_symlink()
        ):
            refuse("configuration directory is a regular file: " + relative)


def _linked_worktree(repo: Path, common: Path, gitdir: Path) -> None:
    registered = b"worktree " + os.fsencode(repo) + b"\0"
    invalid = (
        gitdir == common
        or gitdir.parent != common / "worktrees"
        or not (repo / ".git").is_file()
        or (repo / ".git").is_symlink()
        or registered not in git(repo, ("worktree", "list", "--porcelain", "-z"))
        or (gitdir / "gitdir").read_text().strip() != str(repo / ".git")
    )
    if invalid:
        refuse("configuration requires a registered linked worktree; main is never a destination")


def _req(path: Path | None) -> Path:
    assert path is not None
    return path


def _pristine(context: InstallContext) -> None:
    status = git(
        context.repo, ("status", "--porcelain", "--untracked-files=all", "--ignored=matching")
    )
    if _req(context.state_dir).exists() or status:
        refuse("configuration destination must be pristine and not already prepared")
    context.indexed = git(context.repo, ("ls-files", "-v", "-z")).split(b"\0")
    if any(entry and not entry.startswith(b"H ") for entry in context.indexed):
        refuse("configuration destination has existing index flags")
    ignored = (
        git(
            context.repo,
            ("config", "--path", "--get", "core.excludesFile"),
            GitOptions(optional=True),
        )
        .decode()
        .strip()
    )
    default = Path(os.environ.get("XDG_CONFIG_HOME", str(Path.home() / ".config"))) / "git/ignore"
    excludes = Path(ignored) if ignored else default
    if not excludes.is_absolute():
        excludes = context.repo / excludes
    context.ignore_bytes = excludes.read_bytes() if excludes.is_file() else b""


def _push_branch(repo: Path, name: str | None) -> str | None:
    if name is None:
        return None
    ref = "refs/heads/" + name
    normal = git(repo, ("check-ref-format", "--normalize", ref), GitOptions(optional=True))
    if name.startswith("-") or normal.decode().strip() != ref:
        refuse("push branch is not a valid branch name: " + name)
    return name


def _ship_target(repo: Path, push: str | None) -> dict:
    options = GitOptions(optional=True)
    remote = git(repo, ("remote", "get-url", "--push", "--all", "origin"), options).decode().strip()
    branch = git(repo, ("branch", "--show-current")).decode().strip()
    # The remote branch a suffixed worktree or a companion pushes to, which may differ locally.
    return {"remote": remote, "branch": branch, "push": push or branch}


def record_push_branch(repo: Path, state_dir: Path, state: dict, name: str) -> None:
    """Update only this verified member's remote branch."""
    state["ship_target"]["push"] = _push_branch(repo, name)
    save(state_dir / "state.json", state)


SERVICE_ROOTS = tuple(native + "/service-actions" for native in (".codex", ".claude"))


def _unlock(path: Path) -> None:
    """The install locks its directories read-only, so moving or removing them unlocks first."""
    for child in [path, *path.rglob("*")]:
        if child.is_dir() and not child.is_symlink():
            child.chmod(0o755)


def _discard(path: Path) -> None:
    if path.is_dir():
        _unlock(path)
        shutil.rmtree(path)


def _replace_service_actions(repo: Path, files: dict) -> None:
    for root in SERVICE_ROOTS:
        _discard(repo / root)
    for relative, value in files.items():
        if relative.split("/", 2)[1:2] == ["service-actions"]:
            write_file(repo / relative, value)
    lock_service_actions(repo, (repo / ".codex/service-actions").is_dir())


def _save_snapshot(repo: Path, state_dir: Path, roots: list[str]) -> None:
    state = json.loads((state_dir / "state.json").read_text())
    kept = {
        path: entry
        for path, entry in state["files"].items()
        if not any(path == root or path.startswith(root + "/") for root in roots)
    }
    state["files"] = {**kept, **snapshot(repo, roots)}
    save(state_dir / "state.json", state)
    if not state.get("directory"):
        keep_copies(repo, state_dir, state["files"])


def _bypass_text(
    path: Path, text: str, *, keep_gitlab: bool = False, claude_denies: tuple[str, ...] = ()
) -> str:
    if path.suffix == ".json":
        access = json.loads(text)
        before = json.dumps(access["permissions"], sort_keys=True)
        without_menus(access["permissions"], claude_denies)
        if json.dumps(access["permissions"], sort_keys=True) == before:
            return text
        return json.dumps(access) + "\n"
    if path.suffix == ".rules":
        return "".join(
            bypass_rule(line, keep_gitlab=keep_gitlab) for line in text.splitlines(keepends=True)
        )
    text = re.sub(r"\[mcp_servers\.[^\]\n]+\.tools\.run\]\napproval_mode=[^\n]*\n", "", text)
    return re.sub(r"(?m)^tool_timeout_sec=\d+$", f"tool_timeout_sec={TOOL_TIMEOUT}", text)


def refresh_bypass(
    repo: Path,
    state_dir: Path,
    gitlab_denials: str,
    *,
    keep_gitlab: bool = False,
    claude_denies: tuple[str, ...] = (),
) -> None:
    """Refresh saved bypass rules on redispatch for Claude and Codex."""
    rules = sorted((repo / ".codex/rules").glob("*.rules"))
    changed = []
    for path in [repo / ".claude/access-settings.json", repo / ".codex/config.toml", *rules]:
        if not path.is_file():
            continue
        text = path.read_text()
        fresh = _bypass_text(path, text, keep_gitlab=keep_gitlab, claude_denies=claude_denies)
        if path.name == "permissions.rules" and keep_gitlab and gitlab_denials:
            existing = set(fresh.splitlines(keepends=True))
            fresh += "".join(
                line for line in gitlab_denials.splitlines(keepends=True) if line not in existing
            )
        if fresh != text:
            write_file(path, (fresh.encode(), stat.S_IMODE(path.stat().st_mode)))
            changed.append(path.relative_to(repo).as_posix())
    if changed:
        with (state_dir / "repositories.lock").open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            _save_snapshot(repo, state_dir, changed)


def _move_service_actions(source: Path, destination: Path) -> None:
    """Move only the trees the source holds, so a rollback after a failed staging step keeps
    every tree that staging never moved."""
    for root in SERVICE_ROOTS:
        if (source / root).is_dir():
            _discard(destination / root)
            _unlock(source / root)
            (destination / root).parent.mkdir(parents=True, exist_ok=True)
            (source / root).rename(destination / root)


def refresh_service_actions(repo: Path, state_dir: Path, files: dict) -> None:
    """Replace a verified workspace's service-action install with the current release, as a
    fresh launch writes it, so a redispatch never starts write tools an earlier release built.
    A failure restores the verified install, so the next redispatch can retry."""
    staged = repo / SCRATCH / "service-actions-refresh"
    # A repository add saves its member under this lock, so its record survives this save. The
    # lock also covers the staged copies, which another refresh would otherwise discard.
    with (state_dir / "repositories.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        # The cleanup makes directories writable, so a linked staging path must stop it first.
        safe_path(staged)
        _discard(staged)
        try:
            _move_service_actions(repo, staged)
            _replace_service_actions(repo, files)
            _save_snapshot(repo, state_dir, list(SERVICE_ROOTS))
        except BaseException:
            _move_service_actions(staged, repo)
            lock_service_actions(repo, (repo / ".codex/service-actions").is_dir())
            raise
        _discard(staged)
    print("Slopmeister service actions refreshed")


def prepare_directory(context: InstallContext) -> None:
    if context.request.push_branch:
        refuse("a directory session has no branch to push")
    if context.repo.exists():
        refuse("session directory already exists")
    directory_parent(context.repo)
    context.roots = list(ROOTS)
    context.state_dir = context.repo / ".slopmeister-config"


def write_workspace(context: InstallContext) -> None:
    if context.directory:
        context.repo.mkdir(parents=True, mode=0o700)
    else:
        _enable_worktree_config(context)
        for relative in context.roots:
            remove(context.repo / relative)
    for relative, value in context.files.items():
        write_file(context.repo / relative, value)
    lock_service_actions(context.repo, (context.repo / ".codex/service-actions").is_dir())
    for name in DIRECTORIES:
        (context.repo / name).mkdir(parents=True, exist_ok=True)
    (context.repo / SCRATCH).mkdir(mode=0o700)
    _state_helpers(context)
    if not context.directory:
        _delivery_isolation(context)
    state_file = _req(context.state_dir) / "state.json"
    state_file.write_text(json.dumps(context.state, indent=2) + "\n")
    state_file.chmod(0o600)


def _enable_worktree_config(context: InstallContext) -> None:
    args = (
        "config",
        "--file",
        str(_req(context.common) / "config"),
        "--type=bool",
        "--get",
        "extensions.worktreeConfig",
    )
    if git(context.repo, args, GitOptions(optional=True)).strip() != b"true":
        git(context.repo, ("config", "extensions.worktreeConfig", "true"))


def _state_helpers(context: InstallContext) -> None:
    """The private state directory: the session snapshot and the entry that runs from it."""
    state_dir = _req(context.state_dir)
    state_dir.mkdir(mode=0o700)
    root = session_snapshot.write(context.root, state_dir)
    digests = session_snapshot.state_entries(state_dir, root)
    roots = [path for path in context.roots if path != context.request.allocation]
    context.state.update(
        roots=context.roots,
        files=snapshot(context.repo, roots),
        helper_sha256=digests["config-install.py"],
        snapshot=str(root),
        snapshot_sha256=session_snapshot.digest(root / session_snapshot.MANIFEST),
        source_identity=session_snapshot.source_identity(context.root),
    )


def _delivery_isolation(context: InstallContext) -> None:
    _excludes(context)
    _route_excludes(context)


def _excludes(context: InstallContext) -> None:
    exclude = _req(context.state_dir) / "exclude"
    rules = "".join("/" + path + "\n" for path in context.roots).encode()
    exclude.write_bytes(
        context.ignore_bytes
        + b"\n"
        + rules
        + f"/{SCRATCH}/\n/.slopmeister-repos/\n/*-NOTES.md\n".encode()
    )
    context.state["exclude_sha256"] = hashlib.sha256(exclude.read_bytes()).hexdigest()
    tracked = [
        entry[2:]
        for entry in context.indexed
        if entry and protected(os.fsdecode(entry[2:]), context.roots)
    ]
    if tracked:
        options = GitOptions(data=b"\0".join(tracked) + b"\0")
        git(context.repo, ("update-index", "--skip-worktree", "-z", "--stdin"), options)
    shared = _req(context.common) / "info/exclude"
    prior = shared.read_bytes() if shared.exists() else b""
    if b"/.worktrees/" not in prior.splitlines():
        shared.parent.mkdir(exist_ok=True)
        shared.write_bytes(prior + b"\n/.worktrees/\n")


def _route_excludes(context: InstallContext) -> None:
    value = worktree_relative(context.repo, _req(context.state_dir) / "exclude")
    git(context.repo, ("config", "--worktree", "core.excludesFile", value))
    if git(context.repo, ("status", "--porcelain", "--untracked-files=all")):
        refuse("configuration preparation did not produce a clean worktree")
