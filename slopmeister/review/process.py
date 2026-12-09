"""Reviewer subprocess execution primitives."""

from __future__ import annotations

from collections.abc import Mapping, Sequence
from dataclasses import dataclass
import os
from pathlib import Path
import subprocess

from slopmeister import paths
from slopmeister.check import jobs
from slopmeister.errors import SlopmeisterError
from slopmeister.review.config import command_timeout_seconds
from slopmeister.review.redact import redact, sanitize_text
from slopmeister.review.schema import CrossToolReviewError, ReviewErrorCategory

CHILD_ENV_KEYS = ("PATH", "HOME", "USER", "TMPDIR", "LANG", "LC_ALL", "LC_CTYPE")
STDERR_TAIL_LINES = 20
STDERR_LINE_CHARS = 300
_Popen = subprocess.Popen


class _AnchoredPopen(_Popen):
    def wait(self, timeout=None):
        if self.returncode is not None:
            return self.returncode
        limit = jobs.CHECK_TIMEOUT if timeout is None else timeout
        jobs.wait_unreaped(self, limit)
        return 0

    def reap(self, timeout=None):
        return _Popen.wait(self, timeout)


@dataclass(frozen=True)
class CommandResult:
    returncode: int
    stdout: str = ""
    stderr: str = ""
    process_stopped: bool = False


def _text(value: str | bytes | None) -> str:
    value = value or ""
    return value.decode(errors="replace") if isinstance(value, bytes) else value


def stderr_tail(text: str) -> tuple[str, ...]:
    """Redact the whole text before the cut, so a secret the cut splits cannot survive."""
    lines = [line for line in redact(text).splitlines() if line.strip()]
    return tuple(sanitize_text(line)[:STDERR_LINE_CHARS] for line in lines[-STDERR_TAIL_LINES:])


def stderr_tail_log(tail: tuple[str, ...] | None) -> list[str]:
    if tail is None:
        return []
    if not tail:
        return ["stderr tail, empty"]
    return [f"stderr tail, last {len(tail)} lines", *(f"stderr| {line}" for line in tail)]


def group_members(group_id: int) -> list[str]:
    """Name each live member from one snapshot, so a refused group is diagnosable after its stop."""
    rows = subprocess.run(
        ["ps", "-ww", "-axo", "pid=,pgid=,stat=,command="],
        capture_output=True,
        text=True,
        check=True,
        timeout=jobs.PROCESS_INSPECT_TIMEOUT,
    ).stdout.splitlines()
    members = []
    for row in rows:
        pid, pgid, status, *command = row.split(None, 3)
        if int(pgid) == group_id and not status.startswith("Z"):
            members.append(redact(" ".join([pid, *command])))
    return members


def project_child_env(env: Mapping[str, str] | None = None) -> dict[str, str]:
    """Project only the seven process keys required by local reviewer CLIs."""
    parent = os.environ if env is None else env
    return {key: parent[key] for key in CHILD_ENV_KEYS if key in parent}


def claude_child_env(cwd: str | Path, env: Mapping[str, str] | None = None) -> dict[str, str]:
    """The projected keys plus the Claude account the resolver chooses for a start in `cwd`."""
    parent = os.environ if env is None else env
    try:
        account = paths.claude_env(Path(cwd), parent)
    except SlopmeisterError as error:
        raise CrossToolReviewError(
            str(error), category=ReviewErrorCategory.START_PRECONDITION
        ) from error
    child = project_child_env(parent)
    # The terminal's own store goes along, so a nested start after a switch to System default
    # restores it as the parent would.
    keys = (*paths.CLAUDE_ACCOUNT_KEYS, "ORCA_CLAUDE_USER_CONFIG_DIR")
    child.update({key: account[key] for key in keys if key in account})
    if user := child.get("ORCA_CLAUDE_USER_CONFIG_DIR"):
        # The same spelling as the store the resolver restores from it, so after a later switch a
        # start inside the child still sees that store as the terminal's own.
        child["ORCA_CLAUDE_USER_CONFIG_DIR"] = os.path.realpath(os.path.join(cwd, user))
    # The projection drops XDG_CONFIG_HOME and the override, so without this a start inside the
    # reviewer would read another selection file than the one that chose its account. The child
    # runs in another folder, so a relative override goes as an absolute path.
    pointer = paths.claude_pointer(parent).absolute()
    if pointer != paths.claude_pointer(child):
        child["ORCA_CLAUDE_PROFILE_POINTER"] = str(pointer)
    return child


def codex_child_env(env: Mapping[str, str] | None = None) -> dict[str, str]:
    """The projected keys plus the Codex store the parent chose, so a Codex child grades on it."""
    parent = os.environ if env is None else env
    child = project_child_env(parent)
    if parent.get("CODEX_HOME"):
        # The child runs in the review folder, so a relative store goes as an absolute path.
        child["CODEX_HOME"] = os.path.abspath(parent["CODEX_HOME"])
    return child


def subprocess_runner(argv: Sequence[str], **options) -> CommandResult:
    cwd, env, stdin_text = (options.get(name) for name in ("cwd", "env", "stdin_text"))
    stdin = {"input": stdin_text} if stdin_text is not None else {"stdin": subprocess.DEVNULL}
    try:
        completed = subprocess.run(
            list(argv),
            cwd=cwd,
            env=dict(env) if env is not None else None,
            check=False,
            capture_output=True,
            text=True,
            timeout=command_timeout_seconds(),
            **stdin,
        )
    except OSError as error:
        command = argv[0] if argv else "command"
        raise CrossToolReviewError(
            f"{command} could not start: {error}",
            category=ReviewErrorCategory.START_PRECONDITION,
        ) from error
    except subprocess.TimeoutExpired as error:
        command = argv[0] if argv else "command"
        raise CrossToolReviewError(
            f"{command} timed out after {command_timeout_seconds()}s",
            category=ReviewErrorCategory.TIMEOUT,
        ) from error
    return CommandResult(completed.returncode, completed.stdout, completed.stderr)
