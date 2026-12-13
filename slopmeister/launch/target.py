"""Resolve the declared plot, the repository and the machine prerequisites before any mutation."""

from __future__ import annotations

from collections.abc import Sequence
import fcntl
import json
import os
from pathlib import Path
import shlex
import shutil
import subprocess
import sys

from slopmeister.agy import native as agy_native
from slopmeister.install.check import state_directory
from slopmeister.install.payload import gated_git
from slopmeister.launch import manager_route, terminal
from slopmeister.launch.model import (
    CLAUDE_PROCESS,
    CODEX_PROCESS,
    REPORT,
    ROOT,
    SEPARATE_TOOLS,
    Launch,
    die,
    plain,
)
from slopmeister.launch.workspace import git, session_root
from slopmeister.opencode import native
from slopmeister.paths import plot_declarations
from slopmeister.plots import load_all, query
from slopmeister.session import launch_identity, prompt_record, repositories
from slopmeister.threads import occupants
from slopmeister.workstation.kickoff import MODE_LINES, MODES

DIST = ROOT / "dist"


def _shape(launch: Launch, default: str) -> None:
    default_root = os.environ.get("HOME", "") + default[1:] if default.startswith("~") else default
    default_worktree = Path(default_root) / ".worktrees" / launch.name if default else None
    worktree_used = bool(
        default_worktree and (default_worktree.exists() or default_worktree.is_symlink())
    )
    prior_directory = session_root() / launch.name
    directory_used = prior_directory.exists() or prior_directory.is_symlink()
    if not launch.repo_arg and not launch.directory_requested:
        adopt = launch.redispatch or launch.confirm
        flag = "--confirm" if launch.confirm else "--redispatch"
        if adopt and directory_used and worktree_used:
            raise die(
                f"both directory and worktree use session name '{launch.name}'; "
                f"pass --directory or the repository path with {flag}"
            )
        if adopt and directory_used:
            launch.directory_requested = True
        else:
            launch.repo_arg = default
    if not (launch.redispatch or launch.abandon or launch.confirm):
        if not launch.directory and directory_used:
            raise die(f"directory session already uses name '{launch.name}'")
        if launch.directory and worktree_used:
            raise die(f"repository worktree already uses name '{launch.name}'")


def policy(launch: Launch) -> None:
    try:
        declared = load_all(plot_declarations()).get(launch.plot, {})
    except (ValueError, OSError) as error:
        raise plain(str(error)) from error
    target = declared.get("target", {})
    launch.light_allowed = target.get("light_tier") == "on"
    launch.unattended = target.get("unattended") is True
    repository = target.get("repository", {})
    _shape(launch, repository.get("default", ""))


def gated_commands(launch: Launch) -> list[str]:
    """The Git and deliver commands Claude and Codex ask for, as glob rules for OpenCode and agy,
    which have no approval menu and refuse them. A directory session has none, as for Claude and
    Codex. A glob path covers every spelling of `git -C <path>` and a relative helper path, and
    the ` *` form covers the arguments."""
    if launch.directory:
        return []
    declared = load_all(plot_declarations()).get(launch.plot, {})
    repository = declared.get("target", {}).get("repository", {})
    commit, shipping = repository.get("commit", "-"), repository.get("shipping", "deny")
    rules = [" ".join(words).replace("*/", "*") for words in gated_git(commit, shipping, Path("*"))]
    return [form for rule in rules for form in (rule, rule + " *")]


def foreign_names(repo: Path, names: Sequence[str]) -> list[str]:
    """The worktree gets HEAD, and the checkout's own files sit in its parent folder, which the
    tool also reads. A staged file is refused too, because a commit puts it in HEAD."""
    tracked = set(git(repo, "ls-tree", "--name-only", "HEAD").stdout.splitlines())
    # Without -z, Git quotes a name with special characters, which hides its first folder.
    listed = git(repo, "ls-files", "-z").stdout.split("\0")
    tracked |= {path.split("/", 1)[0] for path in listed}
    return [name for name in names if os.path.lexists(repo / name) or name in tracked]


def foreign_found(launch: Launch, names: Sequence[str]) -> tuple[Path, str] | None:
    """The first foreign name in the main checkout or, on a redispatch, in the saved worktree or a
    saved companion, because the tool starts in that worktree and reads the companions too."""
    if launch.repo is None:
        return None
    places = [launch.repo]
    if launch.redispatch:
        try:
            rows = repositories.members(launch.repo / ".worktrees" / launch.name)
        except OSError, ValueError, subprocess.SubprocessError:
            rows = []  # adopting the workspace refuses a missing worktree or repository list later
        places += [launch.repo / ".worktrees" / launch.name]
        places += [Path(row["worktree"]) for row in rows[1:]]
    for place in places:
        if found := foreign_names(place, names):
            return place, found[0]
    return None


def saved_roles(launch: Launch) -> None:
    """Redispatch keeps a managed worker's live manager route, which a new --managed-by sets or
    replaces."""
    state, _ = state_directory(launch.wt)
    record = state / "state.json"
    saved = json.loads(record.read_text()) if record.is_file() and not record.is_symlink() else {}
    run = saved.get("manager_run")
    if launch.managed_by:
        # Only a plain worker has a route, so a proof session never gains one.
        if saved.get("proof_owner"):
            raise die("--managed-by on a redispatch binds a plain worker; this is a proof session")
    elif isinstance(run, str) and prompt_record.ROUTE.fullmatch(run):
        if manager_route.live(run):
            launch.manager_run = run
        else:
            print(
                f"plot-session: saved manager route {run} is not live; prompts wait in the "
                "terminal until a redispatch passes --managed-by",
                file=sys.stderr,
            )


def save_route(launch: Launch) -> None:
    """After closure, a new --managed-by replaces only the saved route, under the lock a
    repository add holds, so a companion it registers meanwhile stays recorded."""
    if not launch.managed_by:
        return
    state, _ = state_directory(launch.wt)
    with (state / "repositories.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        saved = json.loads((state / "state.json").read_text())
        saved["manager_run"] = launch.manager_run
        repositories.save(state / "state.json", saved)


def owners(launch: Launch) -> None:
    """A proof owner's terminal comes only from its own launch record, and a manager bot only
    from its host's Orca bot list.

    That binds a proof session to its owner's instance, and a prompt notice never takes an
    address from kickoff or issue text.
    """
    if launch.proof_for:
        handle = _recorded_handle(launch.state_dir / f"{launch.proof_for}.orca")
        if handle is None:
            raise die(
                f"--proof-for {launch.proof_for} needs that session's launch record and its live "
                "Orca terminal; launch the owner first"
            )
        launch.proof_handle = handle
    if launch.managed_by:
        launch.manager_run = manager_route.resolve(launch.managed_by)


def declaration(launch: Launch) -> None:
    """The declared task source gates the fetch flags, so a dispatcher never guesses."""
    launch.delivery = query.query(plot_declarations(), launch.plot, None)
    launch.tasks = query.query(plot_declarations(), launch.plot, "tasks")
    if not (
        launch.redispatch
        or launch.abandon
        or launch.confirm
        or launch.name.startswith(launch.plot + "-")
    ):
        raise die(f"session name must begin with '{launch.plot}-'")
    if not launch.directory and launch.delivery == "-":
        raise die(f"plot '{launch.plot}' has no repository section and takes no repository path")


def saved_tool(launch: Launch) -> None:
    """A recovery of an agy or OpenCode worker, or with --tool agy or opencode, stops before a
    claim or closure touches it unless both tools match, because a redispatch without --tool
    reads such a worker as a Claude worker. The closure stops the workspace's one occupant, so a
    process of another tool there refuses too."""
    if not (launch.redispatch or launch.abandon):
        return
    saved = launch.tool
    root = session_root() if launch.directory else launch.repo and launch.repo / ".worktrees"
    try:
        if root:
            record = launch_identity.path(root / launch.name)
            saved = launch_identity.private_json(record, "launcher identity file").get("tool")
    except OSError, ValueError:
        pass
    if not {launch.tool, saved} & set(SEPARATE_TOOLS):
        return
    if launch.tool != saved:
        raise die(f"the saved worker runs {saved}, so its recovery needs --tool {saved}")
    if root is None:
        return
    try:
        census = occupants.census(os.path.realpath(root / launch.name), launch.name)
    except occupants.CensusError as error:
        raise die(f"cannot check for a live {saved} worker: {error}") from error
    foreign = sorted({p.kind for p in census if p.inside or p.named} - {saved})
    if foreign:
        raise die(f"a {', '.join(foreign)} process occupies the {saved} worker's workspace")


def repository(launch: Launch) -> None:
    """Require the supplied clone root before fetching an issue or preparing a worktree."""
    if launch.directory:
        return
    home = os.environ.get("HOME", "")
    spelled = home + launch.repo_arg[1:] if launch.repo_arg.startswith("~") else launch.repo_arg
    if not os.path.isdir(spelled):
        raise die(f"target repository not found: {launch.repo_arg}")
    top = git(Path(spelled), "rev-parse", "--show-toplevel")
    if (
        top.returncode
        or not top.stdout.strip()
        or Path(top.stdout.strip()).resolve() != Path(spelled).resolve()
    ):
        raise die(f"not a non-bare git repository: {launch.repo_arg}")
    launch.repo = Path(top.stdout.strip())


def sources(launch: Launch) -> None:
    for flag, needed in (("--issue", "github"), ("--note", "vault")):
        if getattr(launch, flag[2:]) and launch.tasks != needed:
            raise die(
                f"target '{launch.plot}' is declared {launch.tasks}, {flag} needs {needed}, "
                "pipe the kickoff on stdin instead"
            )
        if flag == "--issue" and launch.issue and launch.repo is None:
            raise die(
                "--issue runs gh inside the target checkout and this launch has none, "
                "pipe the kickoff on stdin instead"
            )
    if launch.issue_id and not (launch.tasks == "github" and launch.repo):
        raise die("issue association requires a GitHub repository plot")


def rendered(launch: Launch) -> None:
    if (
        not ((DIST / "claude").is_dir() and (DIST / "codex").is_dir())
        or not (DIST / "manifest.tsv").is_file()
    ):
        raise die("dist/ missing or incomplete — run bin/slopmeister render first")
    for tool in ("claude", "codex"):
        if not (DIST / tool / "plots" / f"{launch.plot}.md").is_file():
            raise die(
                f"no rendered plot at dist/{tool}/plots/{launch.plot}.md, "
                f"author plots/{launch.plot}/ and run task materialize"
            )


def name_lookup(launch: Launch) -> bool:
    """Whether a live process or the launcher's own live terminal record carries this name."""
    if occupants.matching(CLAUDE_PROCESS.format(name=launch.name)):
        return True
    # A Codex process carries no name, so its launch record is what a duplicate would replace.
    return _recorded_handle(launch.orca_file) is not None


def _recorded_handle(record: Path) -> str | None:
    """The live Orca terminal a launch record names, or None."""
    handle = "" if record.is_symlink() or not record.is_file() else record.read_text().strip()
    live = terminal.terminals() if handle else None
    return handle if live is not None and handle in live else None


def staged_file(launch: Launch, supplied: str = "") -> None:
    """The slot allocation, a regular file never named like the worktree's own git file."""
    launch.wt_file = supplied or os.environ.get("PLOT_SESSION_WORKTREE_FILE", "")
    if not launch.wt_file:
        return
    path = Path(launch.wt_file)
    if not path.is_file() or path.is_symlink():
        raise die(f"PLOT_SESSION_WORKTREE_FILE is not a regular file: {launch.wt_file}")
    launch.wt_file_name = path.name
    if launch.wt_file_name[:4].lower() == ".git":
        raise die(
            f"PLOT_SESSION_WORKTREE_FILE may not be named {launch.wt_file_name}, "
            "that is the worktree's own git file"
        )


def require_slot(launch: Launch, argv: Sequence[str]) -> None:
    if launch.directory or launch.redispatch or launch.abandon:
        return
    if launch.wt_file_name == ".slot.env":
        return
    body = launch.kickoff
    if launch.tool == "codex":
        body = body.removeprefix(f"{launch.name}\n\n")
    mode = next(
        (line for line in body.replace("\r", "").split("\n")[:MODE_LINES] if line in MODES), ""
    )
    if mode != "Mode: spine":
        return
    if query.query(plot_declarations(), launch.plot, "slots") == "none\t-\t-":
        return
    options = next((number for number, arg in enumerate(argv) if arg.startswith("--")), len(argv))
    tail = list(argv[options:])
    if launch.extra:
        tail = tail[: -(len(launch.extra) + 1)]
    if "--tier" in tail:
        # The retry repeats the redacted reason, never a credential typed into it.
        tail[tail.index("--tier") + 2] = launch.tier_reason
    retry = shlex.join(["task", "slot:up", "--", str(launch.repo), launch.plot, launch.name, *tail])
    instruction = (
        "\nPipe the same kickoff on stdin again." if not (launch.issue or launch.note) else ""
    )
    if launch.extra:
        instruction += "\nAppend the original native tool arguments after --."
    raise plain(
        f"plot-session: plot '{launch.plot}' requires a slot for Mode: spine. "
        "No worktree or worker was created.\n"
        f"Retry: {retry}{instruction}"
    )


def codex_clients() -> set[int]:
    return set(occupants.matching(CODEX_PROCESS))


def binaries(launch: Launch) -> None:
    """Only the selected tool's binary is required."""
    if launch.tool == "claude":
        launch.claude_bin = shutil.which("claude") or ""
        if not launch.claude_bin:
            raise die("claude not found on PATH" + REPORT)
        return
    if launch.tool == "opencode":
        try:
            launch.opencode_bin = native.binary()
            if not launch.abandon:  # abandon starts no session
                native.require_provider(os.environ)
        except native.Blocked as blocked:
            raise die(str(blocked)) from blocked
        return
    if launch.tool == "agy":
        try:
            launch.agy_bin = agy_native.binary()
        except agy_native.Blocked as blocked:
            raise die(str(blocked)) from blocked
        return
    if not os.access(launch.codex_bin, os.X_OK):
        raise die(f"codex not found at {launch.codex_bin}" + REPORT)
    launch.codex_baseline = codex_clients()
