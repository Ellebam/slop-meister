"""Confirm a prepared launch whose session finished starting after the initial wait."""

from __future__ import annotations

import os
from pathlib import Path
import shlex
import uuid

from slopmeister.agy import native as agy_native
from slopmeister.launch import confirm, kickoff, target, workspace
from slopmeister.launch.model import Delivery, Launch, die
from slopmeister.opencode import native as opencode_native
from slopmeister.paths import session_root
from slopmeister.session import launch_identity

SESSION_FLAGS = ("--session-id", "--resume")


def _private_bytes(path: Path, label: str) -> tuple[bytes, os.stat_result]:
    try:
        with os.fdopen(launch_identity.open_nofollow(path), "rb") as stream:
            info = os.fstat(stream.fileno())
            if not launch_identity.regular_file(info, owned=True) or info.st_mode & 0o077:
                raise die(f"--confirm refused: unsafe {label}: {path}")
            return stream.read(), info
    except FileNotFoundError:
        raise die(f"--confirm refused: missing {label}: {path}") from None
    except OSError as error:
        raise die(f"--confirm refused: unreadable {label} ({error})") from None


def _exec_tokens(command_text: str) -> list[str]:
    for raw in command_text.splitlines():
        if " && exec " in raw:
            try:
                return shlex.split(raw.split(" && exec ", 1)[1])
            except ValueError:
                raise die("--confirm refused: saved command is malformed") from None
    return []


def _claude_from_command(command_text: str) -> tuple[str, Path | None]:
    tokens = _exec_tokens(command_text)
    session_id, claude_root = "", None
    for index, token in enumerate(tokens):
        if token in SESSION_FLAGS and index + 1 < len(tokens):
            session_id = tokens[index + 1]
        elif token.startswith("CLAUDE_CONFIG_DIR="):
            claude_root = Path(token.split("=", 1)[1])
    try:
        if not session_id or str(uuid.UUID(session_id)) != session_id:
            raise ValueError
    except ValueError:
        raise die("--confirm refused: saved command holds no valid Claude session id") from None
    return session_id, claude_root


def _codex_home_from_command(command_text: str) -> Path | None:
    for token in _exec_tokens(command_text):
        if token.startswith("CODEX_HOME="):
            value = token.split("=", 1)[1]
            return Path(value) if value else None
    return None


def _locate(launch: Launch) -> None:
    if launch.directory:
        root: Path | None = session_root()
    else:
        root = launch.repo / ".worktrees" if launch.repo else None
    if root is None:
        raise die(
            f"target '{launch.plot}' is declared {launch.delivery} and needs a repository path"
        )
    launch.wt = root / launch.name
    if root.is_symlink() or launch.wt.is_symlink():
        raise die(f"--confirm refuses a symlinked workspace or root: {launch.wt}")
    if not launch.wt.is_dir():
        raise die(f"--confirm refused: existing workspace not found: {launch.wt}")
    launch.claude_wt = launch.wt.resolve()
    if not launch.directory:
        workspace._registered(launch)


def _prepared_tool(launch: Launch) -> str | None:
    """Return the prepared tool, or None when the identity is already confirmed."""
    id_path = launch_identity.path(launch.wt)
    try:
        saved = launch_identity.private_json(id_path, "launcher identity file")
    except (OSError, ValueError) as error:
        raise die(f"--confirm cannot read launcher identity: {error}") from None
    valid = (
        saved.get("version") == 1
        and saved.get("workspace") == str(launch.claude_wt)
        and saved.get("task") == launch.name
        and saved.get("tool") in launch_identity.TOOLS
    )
    if not valid:
        raise die("--confirm refused: launcher identity does not match this workspace and task")
    if saved.get("state") == "confirmed":
        try:
            launch_identity.read(launch.wt, saved["tool"], own=False)
        except (OSError, ValueError) as error:
            raise die(f"--confirm refused: invalid confirmed identity: {error}") from None
        print(f"plot-session: launcher identity already confirmed ({id_path})")
        return None
    if saved.get("state") != "prepared":
        raise die("--confirm refused: launcher identity is not in prepared state")
    return str(saved["tool"])


def _tool_setup(launch: Launch, command_bytes: bytes) -> None:
    if launch.tool == "claude":
        command_text = command_bytes.decode(*kickoff.ENCODING)
        launch.session_id, launch.claude_root = _claude_from_command(command_text)
        target.binaries(launch)
        return
    if launch.tool == "codex":
        command_text = command_bytes.decode(*kickoff.ENCODING)
        launch.codex_root = _codex_home_from_command(command_text)
        return
    if launch.tool == "opencode":
        try:
            launch.opencode_bin = opencode_native.binary()
        except opencode_native.Blocked as blocked:
            raise die(str(blocked)) from blocked
        return
    if launch.tool == "agy":
        try:
            launch.agy_bin = agy_native.binary()
        except agy_native.Blocked as blocked:
            raise die(str(blocked)) from blocked


def _load_saved(launch: Launch) -> float:
    if os.path.commonpath([str(launch.claude_wt), os.path.realpath(launch.state_dir)]) == str(
        launch.claude_wt
    ):
        raise die(f"--confirm refused: state directory lies inside workspace: {launch.state_dir}")
    kickoff_bytes, _ = _private_bytes(launch.kickoff_file, "saved kickoff")
    launch.kickoff = kickoff._text(kickoff_bytes)
    if not launch.kickoff:
        raise die("--confirm refused: saved kickoff is empty")
    command_bytes, command_info = _private_bytes(launch.command_file, "saved command")
    saved_wt = kickoff._workspace(launch.command_file)
    if saved_wt is None or os.path.realpath(saved_wt) != str(launch.claude_wt):
        raise die("--confirm refused: saved command belongs to another workspace")
    _tool_setup(launch, command_bytes)
    return command_info.st_mtime


def late(launch: Launch) -> Delivery | None:
    """Confirm a prepared launch without opening a second terminal or relaunching."""
    _locate(launch)
    tool = _prepared_tool(launch)
    if tool is None:
        return None
    launch.tool = tool
    delivery = confirm.deliver(launch, _load_saved(launch))
    if _prepared_tool(launch) != tool:
        raise die("--confirm refused: launcher identity changed during confirmation")
    return delivery


def receipt(launch: Launch, delivery: Delivery) -> None:
    """Print the late-confirmation receipt without synthesizing a resume command."""
    id_label = "thread id" if launch.tool == "codex" else "session id"
    lines = [
        "plot-session: delivered",
        f"  tool: {launch.tool}",
        f"  name: {launch.name}",
        f"  pid: {delivery.pid}",
        f"  directory: {launch.wt}",
        f"  {id_label}: {delivery.session}",
        f"  kickoff: {kickoff.receipt(launch)}",
        f"  evidence: {delivery.evidence}",
    ]
    print("\n".join(lines))
