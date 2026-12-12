"""Prepare a worktree or a session directory, and trust the root each tool keys trust on."""

from __future__ import annotations

import os
from pathlib import Path
import stat
import subprocess

from slopmeister.errors import SlopmeisterError
from slopmeister.install.models import InstallRequest
from slopmeister.install.preflight import reject_git_context
from slopmeister.install.prepare import prepare
from slopmeister.install.reload import reload as reload_rules
from slopmeister.install.trust import TrustRequest, trust
from slopmeister.launch.model import REPORT, Launch, Stop, die, plain
from slopmeister.paths import claude_pointer, optional_vault, session_root
from slopmeister.paths import claude_store as selected_store
from slopmeister.removal import SCRATCH
from slopmeister.session import repositories

PROBE_TIMEOUT = 30
WORKTREE_TIMEOUT = 120


def git(repo: Path, *args: str) -> subprocess.CompletedProcess[str]:
    try:
        return subprocess.run(
            ["git", "-C", str(repo), *args], capture_output=True, text=True, timeout=PROBE_TIMEOUT
        )
    except subprocess.TimeoutExpired as error:
        raise die("git workspace inspection timed out") from error


def grants(launch: Launch) -> None:
    """The installer writes grants into each tool's workspace settings, never the launch line."""
    try:
        vault = optional_vault()
    except SlopmeisterError as error:
        raise die(str(error)) from error
    launch.vault = vault
    granted = [str(vault)] if vault else []
    if not launch.directory and launch.plot == "slopmeister":
        granted.append(str(launch.repo))
    launch.grants = [item for path in granted for item in ("--grant", path)]


def claude_store(launch: Launch) -> None:
    """Chosen again at every start, so a redispatch follows a changed account selection."""
    try:
        # An abandon starts no Claude session, so an unusable selection must not block it.
        switcher = not launch.abandon
        store = selected_store(launch.claude_wt, switcher=switcher)
        launch.claude_root, launch.claude_switched = store
        if os.environ.get("ORCA_CLAUDE_PROFILE_POINTER"):
            launch.claude_pointer = claude_pointer(os.environ).absolute()
    except SlopmeisterError as error:
        raise die(str(error)) from error


def _trust_key(launch: Launch) -> str:
    """Claude keys a worktree on its main checkout and a folder on its trusted parent."""
    if not launch.directory:
        assert launch.repo is not None
        common = git(launch.repo, "rev-parse", "--path-format=absolute", "--git-common-dir")
        return os.path.realpath(Path(common.stdout.strip()).parent)
    if launch.tool == "claude":
        return os.path.realpath(session_root())
    return str(launch.wt)


def _store(launch: Launch) -> tuple[Path, str]:
    if launch.tool == "claude":
        return launch.claude_config, "Claude"
    return launch.codex_home / "config.toml", "Codex"


def _trust(launch: Launch, mode: str, failure: str) -> None:
    if launch.tool in ("opencode", "agy"):
        return  # OpenCode keeps no folder trust store, and agy's is no launch condition.
    store, label = _store(launch)
    request = TrustRequest(mode, store, _trust_key(launch) if mode == "write" else str(launch.wt))
    named = launch.claude_wt if launch.tool == "claude" else launch.wt
    try:
        trust(request, launch.tool)
    except SystemExit as error:
        raise die(f"{label} trust entry {failure.format(named)}: {error}") from error


def trust_check(launch: Launch) -> None:
    if launch.tool == "claude":
        claude_store(launch)
    _trust(launch, "check", "refused for {}")


def trust_write(launch: Launch) -> None:
    failure = "not written for {}, the working directory exists and the launch did not start"
    _trust(launch, "write", failure)


def _refuse_existing(launch: Launch) -> None:
    repo = launch.repo
    assert repo is not None
    if git(repo, "rev-parse", "--verify", "-q", "HEAD").returncode:
        raise die(f"target repository has no commit yet: {repo}")
    parent = repo / ".worktrees"
    if parent.is_symlink() or (parent.exists() and not parent.is_dir()):
        raise die(
            f"{parent} is a symlink or not a directory, refusing to write through it" + REPORT
        )
    refs = git(
        repo,
        "for-each-ref",
        "--format=%(refname)",
        f"refs/heads/{launch.name}",
        f"refs/heads/{launch.name}/",
    ).stdout.splitlines()
    if f"refs/heads/{launch.name}" in refs:
        raise die(f"branch '{launch.name}' already exists in {repo}, pick a new session name")
    if refs:
        raise die(f"branches exist under '{launch.name}/' in {repo}, pick a new session name")
    if launch.wt.exists():
        raise die(f"worktree path already exists: {launch.wt}, pick a new session name")


def add_worktree(launch: Launch) -> None:
    if launch.repo is None:
        raise die(
            f"target '{launch.plot}' is declared {launch.delivery} and needs a repository path"
        )
    if git(launch.repo, "rev-parse", "--git-common-dir").returncode:
        raise die(f"not a git repository: {launch.repo}")
    launch.wt = launch.repo / ".worktrees" / launch.name
    _refuse_existing(launch)
    launch.claude_wt = launch.repo.resolve() / ".worktrees" / launch.name
    if launch.wt_file_name:
        tracked = git(launch.repo, "ls-tree", "--name-only", "HEAD").stdout.lower().splitlines()
        if launch.wt_file_name.lower() in tracked:
            raise die(
                f"the target tracks {launch.wt_file_name} in HEAD, refusing to copy over it"
                + REPORT
            )
    trust_check(launch)
    argv = ["git", "-C", str(launch.repo), "worktree", "add", "--quiet", "--no-track"]
    argv += ["-b", launch.name, f".worktrees/{launch.name}"]
    try:
        added = subprocess.run(argv, timeout=WORKTREE_TIMEOUT)
    except subprocess.TimeoutExpired as error:
        raise die(
            f"git worktree add timed out: {launch.wt}, branch {launch.name}. "
            "A partial worktree with an initializing lock may remain. Inspect git worktree list "
            "before git worktree unlock/remove; preserve work before retrying."
        ) from error
    if added.returncode:
        raise Stop(added.returncode)


def _install(launch: Launch, action: str) -> None:
    workspace = launch.repo if action == "--preflight" else launch.wt
    request = InstallRequest(
        action,
        launch.plot,
        str(workspace),
        (launch.wt_file_name or None) if action in ("--preflight", "--prepare") else None,
        launch.grants[1::2],
        weekly_update=launch.weekly_update and action == "--prepare",
        weekly_housekeeping=launch.weekly_housekeeping and action == "--prepare",
        proof_owner={"name": launch.proof_for, "handle": launch.proof_handle}
        if launch.proof_for and action in ("--prepare", "--directory")
        else None,
        manager_run=launch.manager_run if action in ("--prepare", "--directory") else None,
        push_branch=launch.push_branches.get(str(launch.repo.resolve()))
        if launch.push_branches and launch.repo is not None
        else None,
        refresh=launch.redispatch,
    )
    try:
        reject_git_context()
        reload_rules(request) if action == "--reload" else prepare(request)
        if action == "--check" and not launch.directory:
            repositories.members(launch.wt)
    except (ValueError, OSError, KeyError, TypeError) as error:
        raise die(
            f"config-install: {error}; preserve this workspace "
            "and report the refusal to the operator"
        ) from error


def prepare_worktree(launch: Launch) -> None:
    grants(launch)
    _install(launch, "--preflight")
    add_worktree(launch)
    _install(launch, "--prepare")
    trust_write(launch)
    print(f"plot-session: worktree ready at {launch.wt} (branch {launch.name}, plot {launch.plot})")


def prepare_directory(launch: Launch) -> None:
    root = session_root()
    launch.wt = root / launch.name
    probe = root
    while not probe.is_dir():
        probe = probe.parent
    launch.claude_wt = Path(os.path.realpath(probe)) / launch.wt.relative_to(probe)
    grants(launch)
    trust_check(launch)
    _install(launch, "--directory")
    (launch.wt / f"{launch.name}-NOTES.md").write_bytes(b"")
    trust_write(launch)
    print(
        f"plot-session: session directory ready at {launch.wt} "
        f"(plot {launch.plot}, notes {launch.name}-NOTES.md, "
        f"{'vault granted' if launch.grants else 'no vault set up'})"
    )


def _registered(launch: Launch) -> None:
    assert launch.repo is not None
    expected = git(launch.repo, "rev-parse", "--path-format=absolute", "--git-common-dir")
    actual = git(
        launch.wt, "rev-parse", "--path-format=absolute", "--git-common-dir", "--show-toplevel"
    )
    if actual.returncode:
        raise die(f"existing workspace is not a registered worktree: {launch.wt}" + REPORT)
    actual_common, actual_top = actual.stdout.splitlines()[:2]
    if os.path.realpath(expected.stdout.strip()) != os.path.realpath(actual_common.strip()):
        raise die(f"existing workspace belongs to a different repository: {launch.wt}" + REPORT)
    if actual_top.strip() != str(launch.claude_wt):
        raise die(f"existing workspace is not the worktree root: {launch.wt}" + REPORT)
    if git(launch.wt, "symbolic-ref", "-q", "HEAD").stdout.strip() != f"refs/heads/{launch.name}":
        raise die(
            f"existing workspace must have branch {launch.name} checked out: {launch.wt}; "
            "plot-session recovery.md, Another branch checked out, moves it back" + REPORT
        )
    records = git(launch.repo, "worktree", "list", "--porcelain", "-z").stdout.split("\0")
    listed = {os.path.realpath(r[9:]) for r in records if r.startswith("worktree ")}
    if str(launch.claude_wt) not in listed:
        raise die(f"existing workspace is not registered: {launch.wt}" + REPORT)


def _output_paths(launch: Launch) -> None:
    """Secondary writes must not undermine adoption's promise to preserve every file."""
    store = _store(launch)[0]
    paths = (launch.state_dir, launch.kickoff_file, launch.command_file, store)
    for index, spelled in enumerate(paths):
        path = os.path.realpath(spelled)
        if os.path.exists(path):
            if index == 0 and not os.path.isdir(path):
                raise plain("redispatch state path is not a directory: " + path + REPORT)
            if index != 0 and not os.path.isfile(path):
                raise plain("redispatch output path is not a regular file: " + path + REPORT)
            if index != 3 and not os.access(path, os.W_OK):
                raise plain("redispatch output path is not writable: " + path + REPORT)
        if os.path.commonpath([str(launch.claude_wt), path]) == str(launch.claude_wt):
            raise plain(
                "redispatch state or trust path lies inside the adopted workspace: " + path + REPORT
            )
        parent = os.path.dirname(path)
        while not os.path.exists(parent):
            parent = os.path.dirname(parent)
        if not os.path.isdir(parent) or not os.access(parent, os.W_OK):
            raise plain("redispatch state or trust parent is not writable: " + parent + REPORT)


def _located(launch: Launch) -> None:
    if launch.directory:
        root = session_root()
    elif launch.repo is None:
        raise die(
            f"target '{launch.plot}' is declared {launch.delivery} and needs a repository path"
        )
    else:
        root = launch.repo / ".worktrees"
    launch.wt = root / launch.name
    if root.is_symlink() or launch.wt.is_symlink():
        raise die(f"redispatch refuses a symlinked workspace or root: {launch.wt}" + REPORT)
    if not launch.wt.is_dir():
        raise die(f"existing workspace not found: {launch.wt}, redispatch creates nothing")
    launch.claude_wt = launch.wt.resolve()
    if launch.wt_file:
        raise die("redispatch preserves workspace files, do not pass PLOT_SESSION_WORKTREE_FILE")
    if launch.directory and not git(launch.wt, "rev-parse", "--show-toplevel").returncode:
        raise die(f"session directory lies inside a git repository: {launch.wt}" + REPORT)
    if not launch.directory:
        _registered(launch)
    grants(launch)


def adopt(launch: Launch, private_scratch: bool = False) -> None:
    """Recovery reads the prepared workspace instead of replaying creation or configuration."""
    _located(launch)
    if private_scratch:
        # Before the install check, whose service-action refresh clears staging under it.
        scratch(launch)
    _install(launch, "--check")
    trust_check(launch)
    _output_paths(launch)


def scratch(launch: Launch) -> None:
    """The worker gets the scratch as TMPDIR, so it must still be the private folder its launch
    made."""
    try:
        info = (launch.wt / SCRATCH).lstat()
    except FileNotFoundError:
        info = None
    if (
        info is None
        or not stat.S_ISDIR(info.st_mode)
        or info.st_uid != os.getuid()
        or stat.S_IMODE(info.st_mode) != 0o700
    ):
        raise die(f"workspace scratch {SCRATCH} must be a private owned directory" + REPORT)


def reload(launch: Launch) -> None:
    """The running session's terminal, inbox, kickoff, notes and branch stay as they are."""
    _located(launch)
    _install(launch, "--reload")
    print(
        f"plot-session: rules reloaded at {launch.wt}, read CLAUDE.md (Claude Code) or AGENTS.md "
        "(Codex) again and follow it over your launch rules, and reread each skill before you "
        "use it"
    )
