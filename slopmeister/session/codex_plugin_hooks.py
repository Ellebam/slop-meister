"""Read-only inspection for Codex plugin hooks whose contents changed after approval.

Self-contained under `slopmeister.session` so `workstation`, `launch`, `dispatch`, and `host_meter`
share one implementation without layer-direction violations. Uses Codex's own `hooks/list` in a
private temporary home (copying only `config.toml`, never credentials, and overriding `sqlite_home`
and `log_dir` into the temp folder) so the live Codex home is never mutated.
"""

from __future__ import annotations

import os
from pathlib import Path
import shlex
import sys
import tomllib
from typing import NamedTuple

from slopmeister.session import codex_plugin_rpc as rpc
from slopmeister.session.launch_identity import open_nofollow, regular_file

ROW = "codex:plugin-hooks"
CODEX_BINARY = ".local/bin/codex"
CONFIG_LIMIT = 16 * 1024 * 1024
TIMEOUT = 30.0
MAX_ACTION = 240
PluginHook = tuple[str, str, str]


class CheckResult(NamedTuple):
    name: str
    status: str
    evidence: str
    fix: str


def platform() -> str:
    override = os.environ.get("SLOPMEISTER_PLATFORM")
    return (
        override
        if override in ("darwin", "linux")
        else ("darwin" if sys.platform == "darwin" else "linux")
    )


def read_regular(path: Path) -> bytes | None:
    """Read a regular non-symlink file within a safe size bound, or None when absent."""
    try:
        descriptor = open_nofollow(path)
    except FileNotFoundError:
        return None
    with os.fdopen(descriptor, "rb") as stream:
        info = os.fstat(stream.fileno())
        if not regular_file(info, owned=False):
            raise OSError(f"unsafe file: {path}")
        if info.st_size > CONFIG_LIMIT:
            raise ValueError(f"config exceeds read limit: {path}")
        return stream.read()


def orca_data(home: Path) -> Path:
    if override := os.environ.get("ORCA_USER_DATA_PATH"):
        return Path(override)
    if platform() == "darwin":
        return home / "Library/Application Support/orca"
    return Path(os.environ.get("XDG_CONFIG_HOME") or home / ".config") / "orca"


def codex_roots(home: Path) -> list[Path]:
    """Every Codex home this host or Orca can launch from, without following account links."""
    candidates = [home / ".codex"]
    if os.environ.get("CODEX_HOME"):
        candidates.append(Path(os.environ["CODEX_HOME"]).expanduser())
    data = orca_data(home)
    candidates.append(data / "codex-runtime-home/home")
    accounts = data / "codex-accounts"
    if accounts.is_symlink():
        raise OSError("linked Codex accounts directory")
    if accounts.is_dir():
        for entry in sorted(accounts.iterdir()):
            if entry.is_symlink():
                raise OSError("linked Codex account directory")
            if entry.is_dir():
                candidates.append(entry / "home")
    return list(dict.fromkeys(candidates))


def is_plugin_hook_key(key: str) -> bool:
    prefix = key.split(":", 1)[0]
    return "@" in prefix and not key.startswith("/") and not (len(prefix) == 1 and prefix.isalpha())


def saved_plugin_state(config: dict) -> tuple[set[str], set[str]]:
    """Return `(known_approved_plugins, disabled_hook_keys)` from a parsed `config.toml`."""
    plugins = config.get("plugins")
    disabled_plugins = {
        pid
        for pid, entry in (plugins.items() if isinstance(plugins, dict) else ())
        if isinstance(pid, str) and isinstance(entry, dict) and entry.get("enabled") is False
    }
    hooks = config.get("hooks")
    state = hooks.get("state") if isinstance(hooks, dict) else None
    if not isinstance(state, dict):
        return set(), set()
    known: set[str] = set()
    disabled_keys: set[str] = set()
    for key, entry in state.items():
        if not isinstance(key, str) or not isinstance(entry, dict) or not is_plugin_hook_key(key):
            continue
        if entry.get("enabled") is False:
            disabled_keys.add(key)
            continue
        pid = key.split(":", 1)[0]
        if pid not in disabled_plugins and any(
            isinstance(entry.get(k), str) and entry[k].strip()
            for k in ("trusted_hash", "trusted_content_hash")
        ):
            known.add(pid)
    return known, disabled_keys


def plugins_target(root: Path) -> Path | None:
    plugins = root / "plugins"
    if not plugins.exists() and not plugins.is_symlink():
        return None
    resolved = plugins.resolve()
    if not resolved.is_dir() or resolved.stat().st_uid != os.getuid():
        raise OSError("unsafe Codex plugins directory")
    return resolved


def query_probe(
    binary: Path,
    home: Path,
    root: Path,
    config_bytes: bytes,
    extra: list[dict] | None = None,
) -> dict[int, dict]:
    """Run hooks/list (plus optional extra RPCs) in a private temporary CODEX_HOME."""
    return rpc.run_probe(
        binary, home, (config_bytes, plugins_target(root)), extra=extra, timeout=TIMEOUT
    )


def query_hooks_list(binary: Path, home: Path, root: Path, config_bytes: bytes) -> dict:
    """Query Codex's hooks/list in a private temp home, keeping all DB/log writes inside it."""
    return query_probe(binary, home, root, config_bytes)[2]


def clean_text(raw: object, fallback: str = "unknown") -> str:
    text = str(raw) if raw else fallback
    cleaned = "".join(ch if ch.isprintable() else " " for ch in text).strip()
    if len(cleaned) > MAX_ACTION:
        half = (MAX_ACTION - 5) // 2
        cleaned = f"{cleaned[:half]} ... {cleaned[-half:]}"
    return cleaned or fallback


def hook_action(hook: dict) -> str:
    command = hook.get("command")
    if isinstance(command, str) and command.strip():
        return clean_text(command)
    if hook.get("server") or hook.get("tool"):
        return clean_text(f"{hook.get('server') or '?'}/{hook.get('tool') or '?'}")
    return clean_text(hook.get("handlerType"))


def event_label(raw: object) -> str:
    cleaned = clean_text(raw if isinstance(raw, str) else "")
    return cleaned[0].upper() + cleaned[1:]


def extract_hooks(reply: dict) -> list[dict]:
    result = reply.get("result")
    data = result.get("data") if isinstance(result, dict) else None
    if not isinstance(data, list):
        raise ValueError("unexpected hooks/list response")
    found: list[dict] = []
    for block in data:
        hooks = block.get("hooks") if isinstance(block, dict) else None
        if not isinstance(hooks, list):
            raise ValueError("unexpected hooks/list response")
        found.extend(hook for hook in hooks if isinstance(hook, dict))
    return found


def _modified_plugin_hooks(reply: dict) -> list[PluginHook]:
    return sorted(
        {
            (
                clean_text(hook.get("pluginId") or hook.get("key")),
                event_label(hook.get("eventName")),
                hook_action(hook),
            )
            for hook in extract_hooks(reply)
            if hook.get("source") == "plugin"
            and hook.get("enabled") is True
            and hook.get("trustStatus") == "modified"
        }
    )


def _format_problem(
    default_root: Path, problems: list[tuple[Path, list[PluginHook]]]
) -> CheckResult:
    raw_override = os.environ.get("CODEX_HOME")
    override = Path(raw_override).expanduser() if raw_override else None
    details, review_cmds, remove_cmds = [], [], []
    for root, items in problems:
        needs_env = root != default_root or (override is not None and override != default_root)
        prefix = f"[{root}] " if needs_env else ""
        env = f"CODEX_HOME={shlex.quote(str(root))} " if needs_env else ""
        details.extend(f"{prefix}{p} ({e}: {a})" for p, e, a in items)
        review_cmds.append(f"{env}codex")
        remove_cmds.extend(
            f"{env}codex plugin remove {shlex.quote(p)}"
            for p in dict.fromkeys(p for p, _, _ in items)
        )
    review, remove = (
        " or ".join(dict.fromkeys(review_cmds)),
        " or ".join(dict.fromkeys(remove_cmds)),
    )
    fix = (
        f"run {review}, choose Review hooks, check what each modified hook runs and press t "
        f"to trust (never Trust all and continue), or run {remove}; open bot chats keep the "
        "warning until a new chat starts; see docs/codex-plugin-hooks.md"
    )
    return CheckResult(
        ROW, "problem", "modified plugin hook(s) need approval: " + "; ".join(details), fix
    )


def read_plugin_config(root: Path) -> tuple[bytes | None, dict | None, str]:
    if root.is_symlink():
        return None, None, f"linked Codex home: {root}"
    try:
        raw = read_regular(root / "config.toml")
        parsed = tomllib.loads(raw.decode()) if raw is not None else None
    except OSError, ValueError:
        return None, None, f"unreadable Codex config in {root}"
    if raw is None or parsed is None or not saved_plugin_state(parsed)[0]:
        return None, None, ""
    return raw, parsed, ""


def _inspect_root(binary: Path, home: Path, root: Path) -> tuple[list[PluginHook], str]:
    raw, _, reason = read_plugin_config(root)
    if raw is None:
        return [], reason
    if not (binary.is_file() and os.access(binary, os.X_OK)):
        return [], f"not executable: ~/{CODEX_BINARY}"
    try:
        return _modified_plugin_hooks(query_hooks_list(binary, home, root, raw)), ""
    except (OSError, ValueError, TimeoutError) as error:
        return [], f"could not query Codex hooks: {error}"


def check(home: Path) -> CheckResult:
    """Read-only check for enabled Codex plugin hooks whose contents changed after approval."""
    default_root, binary = home / ".codex", home / CODEX_BINARY
    problems: list[tuple[Path, list[PluginHook]]] = []
    unknown_reason = ""
    try:
        roots = codex_roots(home)
    except OSError as error:
        return CheckResult(ROW, "unknown", str(error), "see docs/codex-plugin-hooks.md")
    for root in roots:
        found, reason = _inspect_root(binary, home, root)
        if found:
            problems.append((root, found))
        elif reason and not unknown_reason:
            unknown_reason = reason
    if problems:
        return _format_problem(default_root, problems)
    if unknown_reason:
        fix = "run codex in a terminal to review hooks, see docs/codex-plugin-hooks.md"
        return CheckResult(ROW, "unknown", unknown_reason, fix)
    return CheckResult(ROW, "ok", "no modified Codex plugin hooks", "none")
