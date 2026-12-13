"""Auto-approve enabled hooks of already-approved Codex plugins via Codex's `config/batchWrite`.

Runs only for plugins that already hold at least one enabled saved hook approval in that Codex
home, skipping never-approved plugins and turned-off hooks. Uses a stat fingerprint cache over
`config.toml` and only those plugins' cache folders so unchanged runs spawn zero subprocesses.
"""

from __future__ import annotations

import contextlib
import hashlib
import json
import os
from pathlib import Path
import tempfile
import time

from slopmeister.session import codex_plugin_hooks as hooks
from slopmeister.session import codex_plugin_rpc as rpc
from slopmeister.session.launch_identity import replace_bytes

CACHE_FILE = ".local/state/slopmeister/codex-plugin-hooks-seen.json"
SHA_PREFIX = "sha256:"


def _walk_stats(folder: Path, digest: hashlib._Hash) -> None:
    stack = [folder]
    while stack:
        current = stack.pop()
        try:
            entries = sorted(os.scandir(current), key=lambda item: item.name)
        except OSError:
            continue
        for entry in entries:
            try:
                info = entry.stat(follow_symlinks=False)
            except OSError:
                continue
            rel = os.path.relpath(entry.path, folder)
            digest.update(f"{rel}:{info.st_mode}:{info.st_size}:{info.st_mtime_ns}\n".encode())
            if entry.is_dir(follow_symlinks=False):
                stack.append(Path(entry.path))


def _safe_segment(part: str) -> bool:
    return bool(part) and part not in (".", "..") and "/" not in part and "\\" not in part


PendingApproval = tuple[str, str, str, str, str, str, bool]


def _plugins_fingerprint(root: Path, known_plugins: set[str]) -> str | None:
    try:
        plugins = hooks.plugins_target(root)
    except OSError:
        return None
    digest = hashlib.sha256()
    if plugins is None:
        return digest.hexdigest()
    installed = plugins / "installed_plugins.json"
    with contextlib.suppress(OSError):
        info = installed.lstat()
        digest.update(f"installed:{info.st_size}:{info.st_mtime_ns}\n".encode())
    cache_root = plugins / "cache"
    for pid in sorted(known_plugins):
        name, _, market = pid.partition("@")
        digest.update(f"plugin:{pid}\n".encode())
        if _safe_segment(name) and _safe_segment(market):
            folder = cache_root / market / name
            if folder.is_dir():
                _walk_stats(folder, digest)
    return digest.hexdigest()


def _root_fingerprint(config_bytes: bytes, plugin_fp: str) -> str:
    digest = hashlib.sha256(config_bytes)
    digest.update(plugin_fp.encode())
    return digest.hexdigest()


def _load_cache(home: Path) -> dict[str, str]:
    try:
        raw = hooks.read_regular(home / CACHE_FILE)
        data = json.loads(raw.decode()) if raw is not None else {}
    except OSError, ValueError:
        return {}
    if not isinstance(data, dict):
        return {}
    return {k: v for k, v in data.items() if isinstance(k, str) and isinstance(v, str)}


def _save_cache(home: Path, cache: dict[str, str]) -> None:
    target = home / CACHE_FILE
    if target.is_symlink():
        return
    with contextlib.suppress(OSError):
        target.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
        replace_bytes(target, (json.dumps(cache, sort_keys=True) + "\n").encode(), 0o600)


def _safe_key(key: object) -> str | None:
    if not isinstance(key, str) or not key or any(c in key for c in '"\\') or not key.isprintable():
        return None
    return key if hooks.is_plugin_hook_key(key) else None


def _split_hashes(raw: object) -> tuple[str, str] | None:
    if not isinstance(raw, str) or "/" not in raw:
        return None
    decl, content = raw.split("/", 1)
    if decl.startswith(SHA_PREFIX) and content.startswith(SHA_PREFIX):
        return decl, content
    return None


def _norm_event(raw: object) -> str:
    return "".join(ch for ch in raw.lower() if ch.isalnum()) if isinstance(raw, str) else ""


def _disabled_events(disabled_keys: set[str]) -> tuple[set[tuple[str, str]], set[str]]:
    events: set[tuple[str, str]] = set()
    fallback_plugins: set[str] = set()
    for key in disabled_keys:
        plugin = key.split(":", 1)[0]
        parts = key.rsplit(":", 3)
        if len(parts) == 4 and parts[2].isdigit() and parts[3].isdigit() and _norm_event(parts[1]):
            events.add((plugin, _norm_event(parts[1])))
        else:
            fallback_plugins.add(plugin)
    return events, fallback_plugins


def _pending_approvals(
    listed: list[dict], known: set[str], disabled_keys: set[str]
) -> list[PendingApproval]:
    """Return `(key, plugin, event, action, decl_hash, content_hash, is_new)` needing approval."""
    pending: list[PendingApproval] = []
    seen_keys: set[str] = set()
    blocked_events, blocked_plugins = _disabled_events(disabled_keys)
    for hook in listed:
        key = _safe_key(hook.get("key"))
        plugin = hook.get("pluginId")
        hashes = _split_hashes(hook.get("currentHash"))
        trust_status = hook.get("trustStatus")
        event_key = (
            (plugin, _norm_event(hook.get("eventName"))) if isinstance(plugin, str) else None
        )
        if (
            key is None
            or key in seen_keys
            or key in disabled_keys
            or not isinstance(plugin, str)
            or plugin not in known
            or not key.startswith(f"{plugin}:")
            or hashes is None
            or hook.get("source") != "plugin"
            or hook.get("enabled") is not True
            or trust_status not in ("modified", "untrusted")
            or plugin in blocked_plugins
            or event_key in blocked_events
        ):
            continue
        seen_keys.add(key)
        pending.append(
            (
                key,
                hooks.clean_text(plugin),
                hooks.event_label(hook.get("eventName")),
                hooks.hook_action(hook),
                hashes[0],
                hashes[1],
                trust_status == "untrusted",
            )
        )
    return pending


def _batch_write(
    binary: Path,
    home: Path,
    root: Path,
    items: list[PendingApproval],
    expected_version: str,
) -> None:
    if not expected_version:
        raise ValueError("missing config version for conditional batchWrite")
    edits = []
    for key, _, _, _, decl_hash, content_hash, is_new in items:
        if is_new:
            edits.append(
                {
                    "keyPath": f'hooks.state."{key}".enabled',
                    "value": True,
                    "mergeStrategy": "replace",
                }
            )
        edits.extend(
            (
                {
                    "keyPath": f'hooks.state."{key}".trusted_hash',
                    "value": decl_hash,
                    "mergeStrategy": "replace",
                },
                {
                    "keyPath": f'hooks.state."{key}".trusted_content_hash',
                    "value": content_hash,
                    "mergeStrategy": "replace",
                },
            )
        )
    with tempfile.TemporaryDirectory(prefix="slopmeister-codex-write-") as scratch:
        base = Path(scratch)
        tmp, ws, sqlite_dir, log_dir = (base / name for name in ("tmp", "ws", "sqlite", "logs"))
        for folder in (tmp, ws, sqlite_dir, log_dir):
            folder.mkdir(mode=0o700)
        process = rpc.spawn_app_server(binary, home, root, (tmp, ws, sqlite_dir, log_dir))
        try:
            assert process.stdin is not None
            payload = rpc.rpc_messages(
                [
                    {
                        "jsonrpc": "2.0",
                        "id": 2,
                        "method": "config/batchWrite",
                        "params": {"expectedVersion": expected_version, "edits": edits},
                    }
                ]
            )
            with contextlib.suppress(BrokenPipeError):
                process.stdin.write(payload.encode())
                process.stdin.flush()
            reply = rpc.read_rpc_replies(process, {2}, time.monotonic() + hooks.TIMEOUT)[2]
            result = reply.get("result")
            if not isinstance(result, dict) or result.get("status") != "ok":
                raise ValueError(f"config/batchWrite failed: {reply.get('error') or result}")
        finally:
            rpc.stop_group(process)


def _format_lines(default_root: Path, root: Path, items: list[PendingApproval]) -> list[str]:
    by_plugin: dict[str, list[tuple[str, str]]] = {}
    for _, plugin, event, action, _, _, _ in items:
        by_plugin.setdefault(plugin, []).append((event, action))
    prefix = "" if root == default_root else f"[{root}] "
    lines = []
    for plugin, pairs in sorted(by_plugin.items()):
        summary = "; ".join(f"{event}: {action}" for event, action in sorted(pairs))
        lines.append(f"approved Codex plugin hooks: {prefix}{plugin} ({summary})")
    return lines


def _user_layer_version(reply: dict) -> str | None:
    result = reply.get("result")
    layers = result.get("layers") if isinstance(result, dict) else None
    if not isinstance(layers, list):
        return None
    for layer in layers:
        name = layer.get("name") if isinstance(layer, dict) else None
        version = layer.get("version") if isinstance(layer, dict) else None
        if isinstance(name, dict) and name.get("type") == "user" and isinstance(version, str):
            return version
    return None


def _query_hooks_state(binary: Path, home: Path, root: Path, raw: bytes) -> tuple[dict, str | None]:
    replies = hooks.query_probe(
        binary,
        home,
        root,
        raw,
        [{"jsonrpc": "2.0", "id": 3, "method": "config/read", "params": {"includeLayers": True}}],
    )
    return replies[2], _user_layer_version(replies[3])


def _stable_fingerprint(
    root: Path, expected_raw: bytes | None, known: set[str], fp_before: str
) -> str | None:
    try:
        current_raw = hooks.read_regular(root / "config.toml")
    except OSError, ValueError:
        return None
    plugin_fp_now = _plugins_fingerprint(root, known)
    if current_raw is None or plugin_fp_now != fp_before:
        return None
    if expected_raw is not None and current_raw != expected_raw:
        return None
    return _root_fingerprint(current_raw, plugin_fp_now)


def _has_unapproved_modified(listed: list[dict], pending: list[PendingApproval]) -> bool:
    approved_keys = {item[0] for item in pending}
    return any(
        hook.get("source") == "plugin"
        and hook.get("enabled") is True
        and hook.get("trustStatus") == "modified"
        and hook.get("key") not in approved_keys
        for hook in listed
    )


def _apply_approvals(
    binary: Path, home: Path, root: Path, raw: bytes, plugin_fp_before: str
) -> tuple[list[str], str | None, bool]:
    known, disabled_keys = hooks.saved_plugin_state(hooks.tomllib.loads(raw.decode()))
    try:
        reply, expected_version = _query_hooks_state(binary, home, root, raw)
        listed = hooks.extract_hooks(reply)
        pending = _pending_approvals(listed, known, disabled_keys)
        still_blocked = _has_unapproved_modified(listed, pending)
        if not pending:
            stable = (
                None if still_blocked else _stable_fingerprint(root, raw, known, plugin_fp_before)
            )
            return [], stable, stable is not None
        if not expected_version:
            return [], None, False
        _batch_write(binary, home, root, pending, expected_version)
    except OSError, ValueError, TimeoutError:
        return [], None, False
    lines = _format_lines(home / ".codex", root, pending)
    stable = None if still_blocked else _stable_fingerprint(root, None, known, plugin_fp_before)
    return lines, stable, stable is not None


def _sync_root(
    binary: Path, home: Path, root: Path, cache: dict[str, str], *, use_cache: bool
) -> tuple[list[str], bool, bool]:
    raw, parsed, reason = hooks.read_plugin_config(root)
    if reason or raw is None or parsed is None:
        return [], False, not reason
    known, _ = hooks.saved_plugin_state(parsed)
    key = str(root)
    plugin_fp = _plugins_fingerprint(root, known)
    if plugin_fp is None or not (binary.is_file() and os.access(binary, os.X_OK)):
        return [], False, False
    if use_cache and cache.get(key) == _root_fingerprint(raw, plugin_fp):
        return [], False, True
    lines, new_fp, clean = _apply_approvals(binary, home, root, raw, plugin_fp)
    if new_fp is not None:
        cache[key] = new_fp
    return lines, new_fp is not None, clean


def _sync_targets(
    home: Path, roots: list[Path] | None = None, *, use_cache: bool = False
) -> tuple[list[str], bool]:
    binary = home / hooks.CODEX_BINARY
    try:
        targets = list(dict.fromkeys(roots)) if roots is not None else hooks.codex_roots(home)
    except OSError:
        return [], False
    cache = _load_cache(home)
    approved: list[str] = []
    dirty = False
    all_clean = True
    for root in targets:
        lines, changed, clean = _sync_root(binary, home, root, cache, use_cache=use_cache)
        approved.extend(lines)
        dirty = dirty or changed
        all_clean = all_clean and clean
    if dirty:
        _save_cache(home, cache)
    return approved, all_clean


def sync_home(home: Path) -> tuple[list[str], bool]:
    """Approve known plugins with stat cache and report whether every root is verified clean."""
    return _sync_targets(home, use_cache=True)


def approve_known(
    home: Path, roots: list[Path] | None = None, *, use_cache: bool = False
) -> list[str]:
    """Approve enabled hooks for already-approved plugins and return one summary line per plugin."""
    return _sync_targets(home, roots, use_cache=use_cache)[0]
