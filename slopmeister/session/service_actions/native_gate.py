"""Bind a native write adapter and its consumer to the configured native client."""

import os
from pathlib import Path
import stat
import sys
import tomllib

from .constants import PYTHON, PYTHON_FLAGS
from .native_process import NATIVE_ERROR, require_untraced
from .native_process import (
    owned_pipe as _owned_pipe,
)
from .native_process import (
    owned_socket as _owned_socket,
)
from .native_process import (
    process as _process,
)

VERSIONS = "versions"


def diagnostic(error: Exception) -> str:
    message = str(error)
    if message in (f"{NATIVE_ERROR}: client", f"{NATIVE_ERROR}: ptrace"):
        return message
    return f"{NATIVE_ERROR}: local"


def _values(argv: list[str], name: str, short: str = "") -> list[str]:
    values = []
    for index, token in enumerate(argv):
        if token == "--":
            break
        if token in (name, short):
            values.extend(argv[index + 1 : index + 2] or [""])
            continue
        if token.startswith(name + "="):
            values.append(token[len(name) + 1 :])
            continue
        if short and token.startswith(short):
            values.append(token[len(short) :].removeprefix("="))
    return values


def _option(argv: list[str], name: str) -> str:
    values = _values(argv, name)
    if len(values) != 1:
        raise ValueError(NATIVE_ERROR)
    return values[0]


def _claude(binding: dict, argv: list[str], alias: str) -> None:
    workspace = Path(binding["workspace"])
    settings = workspace / ".claude/access-settings.json"
    config = workspace / ".claude/service-actions/mcp.json"
    skip = "--dangerously-skip-permissions" in argv[: argv.index("--") if "--" in argv else None]
    # An unattended plot's launch bypasses permission menus, every other launch asks first. The
    # operator's Home Assistant tap approves each write in both.
    modes = [[]] if skip else [["bypassPermissions"], ["auto"]]
    if (
        _values(argv, "--permission-mode") not in modes
        or _option(argv, "--settings") != str(settings)
        or _option(argv, "--mcp-config") != str(config)
    ):
        raise ValueError(NATIVE_ERROR)


def _codex(binding: dict, argv: list[str], alias: str) -> None:
    flags = {value.split("=", 1)[0] for value in argv[: argv.index("--") if "--" in argv else None]}
    if "--worktree" in flags or _values(argv, "--profile", "-p"):
        raise ValueError(NATIVE_ERROR)
    if _values(argv, "--ask-for-approval", "-a"):
        raise ValueError(NATIVE_ERROR)
    config = Path(binding["workspace"]) / ".codex/config.toml"
    servers = tomllib.loads(config.read_text()).get("mcp_servers", {})
    if alias not in servers:
        raise ValueError(NATIVE_ERROR)
    _codex_overrides(_values(argv, "--config", "-c"), alias, servers)


def _server_pin(raw: str) -> dict:
    """Parse a pinned server the way the client parses an override value, one TOML value."""
    try:
        document = tomllib.loads("pin=" + raw)
    except ValueError:
        raise ValueError(NATIVE_ERROR) from None
    if list(document) != ["pin"]:
        raise ValueError(NATIVE_ERROR)
    return document["pin"]


def _disables(override: str) -> bool:
    """The launcher accepts a setting that only disables one server, for an isolated test."""
    try:
        document = tomllib.loads(override)
    except ValueError:
        return False
    servers = document.get("mcp_servers")
    if list(document) != ["mcp_servers"] or not isinstance(servers, dict) or len(servers) != 1:
        return False
    entry = next(iter(servers.values()))
    return isinstance(entry, dict) and set(entry) == {"enabled"} and entry["enabled"] is False


def _codex_overrides(overrides: list[str], alias: str, servers: dict) -> None:
    pins = set()
    for override in overrides:
        if _disables(override):
            continue
        key, separator, raw = override.partition("=")
        key = key.strip()
        value = raw.strip().strip("\"'")
        # Parsed as the client parses it, so a quoted or spaced key cannot hide its table.
        root = next(iter(tomllib.loads(key + "=0")))
        if root == "mcp_servers":
            # The whole delivered server, since a lone approval key reads as a server
            # without a command when the client reloads settings without the project layer.
            parts = key.split(".")
            if (
                len(parts) != 2
                or parts[1] not in ("jira_write", "confluence_write")
                or _server_pin(raw) != servers.get(parts[1])
            ):
                raise ValueError(NATIVE_ERROR)
            pins.add(parts[1])
        if not separator or root in ("profiles", "projects", "auto_review"):
            raise ValueError(NATIVE_ERROR)
        if root in ("approval_policy", "approvals_reviewer"):
            expected = ("on-request",) if root == "approval_policy" else ("auto_review", "user")
            if value not in expected:
                raise ValueError(NATIVE_ERROR)
    if alias not in pins:
        raise ValueError(NATIVE_ERROR)


def _client(executable: Path, cli: str) -> bool:
    """Claude's installer keeps each version in one folder and moves its link at each update.

    A worker started before an update still runs the earlier file, which the installer may
    since have deleted, so any file in the folder the link points into counts as the client.
    """
    link = Path(cli)
    target = link.resolve()
    running = executable.resolve()
    if running == target:
        return True
    return link.is_symlink() and target.parent.name == VERSIONS and running.parent == target.parent


def _host(binding: dict, alias: str, pid: int) -> None:
    executable, argv, _ = _process(pid)
    if not binding.get("cli") or not _client(executable, binding["cli"]):
        raise ValueError(f"{NATIVE_ERROR}: client")

    if binding["tool"] == "claude":
        _claude(binding, argv, alias)
    elif binding["tool"] == "codex":
        _codex(binding, argv, alias)
    else:
        raise ValueError(NATIVE_ERROR)


def require_host(root: Path, binding: dict) -> None:
    try:
        kind = stat.S_IFIFO if binding["tool"] == "codex" else stat.S_IFSOCK
        if stat.S_IFMT(os.fstat(0).st_mode) != kind:
            raise ValueError(NATIVE_ERROR)
        owned = _owned_pipe if binding["tool"] == "codex" else _owned_socket
        if not owned(os.getppid()):
            raise ValueError(NATIVE_ERROR)
        _host(binding, root.name.replace("-", "_"), os.getppid())
        require_untraced()
    except (OSError, KeyError, TypeError, UnicodeError, ValueError) as error:
        raise ValueError(diagnostic(error)) from None


def require_consumer(root: Path, binding: dict | bool | None) -> None:
    if binding is False:
        return
    try:
        if not isinstance(binding, dict):
            raise ValueError(NATIVE_ERROR)
        executable, argv, parent = _process(os.getppid())
        current, _, _ = _process(os.getpid())
        wanted = [*PYTHON_FLAGS, str(root / "native_tool.py")]
        if (
            Path(sys.executable).resolve() != PYTHON.resolve()
            or executable != current
            or argv[1:] != wanted
        ):
            raise ValueError(NATIVE_ERROR)
        _host(binding, root.name.replace("-", "_"), parent)
    except OSError, KeyError, TypeError, UnicodeError, ValueError:
        raise ValueError(NATIVE_ERROR) from None
