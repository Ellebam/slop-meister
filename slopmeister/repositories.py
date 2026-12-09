"""Attach another repository using a running session's existing plot and approval policy."""

import argparse
import fcntl
from pathlib import Path
import re
import shlex
import subprocess

from slopmeister import removal
from slopmeister.agy import launch as agy
from slopmeister.errors import SlopmeisterError
from slopmeister.install.check import CheckContext, check
from slopmeister.install.models import InstallRequest
from slopmeister.install.payload import declaration
from slopmeister.install.preflight import (
    GitOptions,
    configuration_roots,
    protected,
    reject_git_context,
    safe_path,
)
from slopmeister.install.preflight import git as install_git
from slopmeister.install.prepare import prepare
from slopmeister.install.snapshot import source_identity
from slopmeister.install.workspace import record_push_branch
from slopmeister.opencode import launch as opencode
from slopmeister.session import launch_identity
from slopmeister.session import repositories as saved
from slopmeister.threads import occupants

# The files each tool reads besides Slopmeister's own configuration.
FOREIGN = {"agy": agy.FOREIGN, "opencode": opencode.FOREIGN}


def validate(repo: Path, name: str, destination: Path) -> Path:
    repo = repo.expanduser().absolute()
    safe_path(repo)
    safe_path(destination)
    common = Path(saved.git(repo, "rev-parse", "--path-format=absolute", "--git-common-dir"))
    if common != repo / ".git":
        raise ValueError("name the repository's main checkout")
    if destination.exists():
        raise ValueError(f"repository destination already exists: {destination}")
    if saved.git(repo, "for-each-ref", f"refs/heads/{name}"):
        raise ValueError(f"task branch already exists in {repo}")
    return repo


def _push_branches(launch) -> None:
    if not launch.push_branches:
        return
    if launch.directory or launch.abandon:
        raise ValueError("--push-branch needs a repository session and is not taken with --abandon")
    named = [launch.repo, *(Path(value).expanduser() for value in launch.repositories)]
    if set(launch.push_branches) - {str(path.resolve()) for path in named}:
        reason = "--push-branch names a repository outside this launch"
        if launch.redispatch:
            reason += (
                "; for an existing companion use repository add --workspace <primary> "
                "--repo <main-checkout> --push-branch <branch>"
            )
        raise ValueError(reason)


def preflight(launch) -> None:
    _push_branches(launch)
    if not launch.repositories:
        return
    if launch.directory or launch.redispatch or launch.abandon:
        raise ValueError("--repository requires a fresh repository session")
    seen = {str(launch.repo.resolve())}
    names = set()
    primary = launch.repo / ".worktrees" / launch.name
    for value in launch.repositories:
        repo = Path(value).expanduser().absolute()
        if str(repo) in seen or repo.name in names:
            raise ValueError("duplicate repository or companion name")
        validate(repo, launch.name, primary / saved.DIRECTORY / repo.name)
        if launch.tool in FOREIGN:
            # Refused before preparation, the add checks the start commit again.
            _refuse_foreign(launch.tool, repo, _start(repo))
        prepare(InstallRequest("--preflight", launch.plot, str(repo), None, []))
        seen.add(str(repo))
        names.add(repo.name)


def _check_primary(workspace: Path, state: dict) -> str | None:
    """The saved tool of a launched primary, None while its first launch prepares it."""
    if not state.get("repository_add") or state.get("session"):
        raise ValueError("add repositories from a prepared primary workspace")
    check(CheckContext(workspace, state["plot"], state["commit"], state["grants"]))
    identity = launch_identity.path(workspace)
    if not identity.exists():
        return None
    return launch_identity.private_json(identity, "launcher identity").get("tool")


def _refuse_foreign(tool: str | None, repo: Path, start: str) -> None:
    """The companion worktree gets exactly this commit, and the session's tool reads it too."""
    names = FOREIGN.get(tool or "", ())
    listed = saved.git(repo, "ls-tree", "--name-only", start).splitlines() if start else []
    # A case variant reaches the tool through the rules path on a case-insensitive filesystem.
    tracked = {name.casefold() for name in listed}
    found = [name for name in names if name.casefold() in tracked]
    if found:
        raise ValueError(
            f"{tool} would also load {found[0]} from companion {repo}; "
            f"use Claude or Codex, see docs/{tool}.md"
        )


def _on_session_branch(workspace: Path, rows: list[dict]) -> None:
    # Members are saved with the primary's branch, and redispatch requires the session branch.
    # A first add saves the row read after the live check, so that row is checked as well.
    branches = {saved.git(workspace, "branch", "--show-current")}
    if len(rows) == 1:
        branches.add(rows[0]["branch"])
    if branches != {workspace.name}:
        raise ValueError(
            f"the primary must have its session branch {workspace.name} checked out. "
            "Record another remote branch with --push-branch instead of switching. "
            "See plot-session recovery.md, Another branch checked out"
        )


def _refuse_delivery(reason: str, workspace: Path, repo: Path, push: str | None) -> None:
    command = [
        "bin/slopmeister",
        "repository",
        "add",
        "--workspace",
        str(workspace),
        "--repo",
        str(repo),
    ]
    if push is not None:
        command += ["--push-branch", push]
    raise ValueError(
        f"{reason}. Use an existing checkout matching the launch source and permissions. "
        "If none is available, preserve this worktree and hand off to one newly named worker "
        "with all repositories under the approved plot. See docs/launcher-recovery.md.\n"
        f"Retry from a matching checkout: {shlex.join(command)}"
    )


def _request(workspace: Path, repo: Path, state: dict, push: str | None) -> InstallRequest:
    root, declared = declaration(state["plot"])
    target = declared["target"]
    policy = target["repository"]
    shipping = "deny" if state.get("proof_owner") else policy.get("shipping", "deny")
    # The companion gets the primary's role, so it may hold only the primary's launch authority.
    unattended = target.get("unattended") is True and not state.get("dispatcher")
    reason = ""
    if (policy["commit"], shipping, target.get("service_actions", []), unattended) != (
        state["commit"],
        state["shipping"],
        state.get("service_actions", []),
        state.get("unattended", False),
    ):
        reason = "plot permissions changed"
    elif str(root) != state.get("source_root") and state.get("source_identity") != source_identity(
        root
    ):
        reason = "session delivery differs"
    if reason:
        _refuse_delivery(reason, workspace, repo, push)
    return InstallRequest(
        "--preflight",
        state["plot"],
        str(repo),
        None,
        state["grants"],
        proof_owner=state.get("proof_owner"),
        session=str(workspace),
        weekly_housekeeping=bool(state.get("weekly_housekeeping")),
        push_branch=push,
    )


def _attach(workspace: Path, repo: Path, state: dict, push: str | None, tool: str | None) -> dict:
    # A launch passes its own tool, because a harvested session's identity can outlive it.
    saved_tool = _check_primary(workspace, state)
    tool = tool or saved_tool
    rows = saved.members(workspace)
    _on_session_branch(workspace, rows)
    for row in rows:
        if row["repository"] != str(repo):
            continue
        if row == rows[0] or push is None:
            raise ValueError("repository already belongs to this session")
        child = Path(row["worktree"])
        member = saved.read(child)
        check(CheckContext(child, state["plot"], state["commit"], state["grants"]))
        record_push_branch(child, saved.state_path(child).parent, member, push)
        return row | {"updated_push": push}

    request = _request(workspace, repo, state, push)
    destination = workspace / saved.DIRECTORY / repo.name
    validate(repo, rows[0]["branch"], destination)
    prepare(request)
    pending = dict(
        repository=str(repo),
        worktree=str(destination),
        branch=rows[0]["branch"],
        plot=state["plot"],
        commit=state["commit"],
        shipping=state["shipping"],
        status="pending",
    )
    state["repositories"] = [*rows, pending]
    path = saved.state_path(workspace)
    saved.save(path, state)
    member = _create_member(repo, destination, request, state, tool)
    state["repositories"][-1] = saved.record(destination, member)
    saved.save(path, state)
    return state["repositories"][-1]


def _rollback_member(repo: Path, destination: Path, branch: str, start: str) -> bool:
    try:
        if saved.git(repo, "rev-parse", "--revs-only", f"refs/heads/{branch}") != start or any(
            process.inside for process in occupants.census(str(destination))
        ):
            return False
        baseline = (
            start or install_git(destination, ("mktree",), GitOptions(data=b"")).decode().strip()
        )
        entries = install_git(destination, ("ls-tree", "-rz", baseline)).split(b"\0")
        roots = [*configuration_roots(entries), removal.SCRATCH]
        changed = install_git(destination, ("diff", "--name-only", "--no-renames", "-z", baseline))
        other = install_git(destination, ("ls-files", "--others", "-z"))
        if any(
            not protected(name.decode(), roots) for name in (changed + other).split(b"\0") if name
        ):
            return False
        install_git(
            repo, ("worktree", "remove", "--force", str(destination)), GitOptions(optional=True)
        )
        if destination.exists():
            removal.remove_tree(destination)
        saved.git(repo, "worktree", "prune")
        if start:
            saved.git(repo, "update-ref", "-d", f"refs/heads/{branch}", start)
        return True
    except OSError, ValueError, SlopmeisterError, subprocess.SubprocessError:
        return False


def _start(repo: Path) -> str:
    if "origin" not in saved.git(repo, "remote").splitlines():
        return saved.git(repo, "rev-parse", "--revs-only", "HEAD^{commit}")
    try:
        advertised = saved.git(repo, "ls-remote", "--symref", "origin", "HEAD")
        match = re.search(r"^ref: (refs/heads/[^\s]+)\tHEAD$", advertised, re.M)
        if not match:
            if (
                not advertised
                and not saved.git(repo, "rev-parse", "--revs-only", "HEAD^{commit}")
                and not saved.git(repo, "ls-remote", "origin")
            ):
                return ""
            raise ValueError("origin does not advertise a default branch")
        ref = match[1]
        saved.git(repo, "check-ref-format", ref)
        tracking = "refs/remotes/origin/" + ref.removeprefix("refs/heads/")
        saved.git(repo, "fetch", "--quiet", "--no-tags", "origin", f"+{ref}:{tracking}")
        return saved.git(repo, "rev-parse", "--verify", f"{tracking}^{{commit}}")
    except (ValueError, subprocess.SubprocessError) as error:
        raise ValueError(f"cannot select companion start in {repo}: {error}") from error


PERMISSION_DEFAULTS = {
    "commit": None,
    "shipping": None,
    "service_actions": [],
    "unattended": False,
}


def _create_member(repo, destination, request, state, tool) -> dict:
    # saved.read() bound the state to this workspace.
    path = saved.state_path(Path(state["worktree"]))
    rows = state["repositories"][:-1]
    branch = rows[0]["branch"]
    start, created = "", False
    try:
        start = _start(repo)
        _refuse_foreign(tool, repo, start)
        options = (
            ["--no-track", "-b", branch, str(destination), start]
            if start
            else ["--orphan", "-b", branch, str(destination)]
        )
        saved.git(repo, "worktree", "add", "--quiet", *options)
        created = True
        request.action, request.workspace = "--prepare", str(destination)
        prepare(request)
        member = saved.read(destination)
        # Preparation reads the plot again after a possibly slow origin fetch.
        # A primary launched before the opt-in keys existed saved neither, which means ask first.
        if any(
            member.get(key, default) != state.get(key, default)
            for key, default in PERMISSION_DEFAULTS.items()
        ):
            _refuse_delivery(
                "plot permissions changed", Path(state["worktree"]), repo, request.push_branch
            )
        if member["source_root"] != state.get("source_root") and member[
            "source_identity"
        ] != state.get("source_identity"):
            _refuse_delivery(
                "session delivery differs", Path(state["worktree"]), repo, request.push_branch
            )
        return member
    except BaseException:
        cleared = (
            _rollback_member(repo, destination, branch, start)
            if created
            else (
                not destination.exists()
                and not destination.is_symlink()
                and not saved.git(repo, "for-each-ref", f"refs/heads/{branch}")
            )
        )
        if cleared:
            state["repositories"] = rows
            saved.save(path, state)
        raise


def add(workspace: Path, repo: Path, push: str | None = None, tool: str | None = None) -> dict:
    """The launch passes its tool, a later add reads the primary's saved tool."""
    reject_git_context()
    workspace = workspace.absolute()
    safe_path(workspace)
    path = saved.state_path(workspace)
    with (path.parent / "repositories.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        return _attach(workspace, repo.expanduser().absolute(), saved.read(workspace), push, tool)


def main(argv) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=("add", "status"))
    parser.add_argument("--workspace", type=Path, required=True)
    parser.add_argument("--repo", type=Path)
    parser.add_argument("--push-branch")
    args = parser.parse_args(argv)
    try:
        if args.action == "add":
            if args.repo is None:
                parser.error("add requires --repo")
            row = add(args.workspace, args.repo, args.push_branch)
            if "updated_push" in row:
                print(
                    f"repository push branch updated: {row['worktree']} push={row['updated_push']}"
                )
                return 0
            print(f"repository added: {row['worktree']} (branch {row['branch']})")
            print(f"plot {row['plot']}: commit={row['commit']}, shipping={row['shipping']}")
            print(f"Read {row['worktree']}/AGENTS.md or CLAUDE.md before editing this member.")
        else:
            for row in saved.members(args.workspace.absolute()):
                push = saved.read(Path(row["worktree"]))["ship_target"].get("push", row["branch"])
                permissions = f"commit={row['commit']} shipping={row['shipping']}"
                print(f"{row['worktree']} {permissions} push={push}")
    except (OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
        print(f"repository: {error}")
        return 1
    return 0
