"""Unit tests for Codex plugin hook auto-approval filtering, caching, and drift guards."""

from __future__ import annotations

from pathlib import Path

import pytest

from slopmeister.session import codex_plugin_hooks as hooks
from slopmeister.session import codex_plugin_sync as sync


def _make_codex_bin(home: Path) -> Path:
    binary = home / hooks.CODEX_BINARY
    binary.parent.mkdir(parents=True, exist_ok=True)
    binary.write_text("#!/bin/sh\n")
    binary.chmod(0o755)
    return binary


def _write_trust(root: Path, plugin: str = "demo@mp") -> Path:
    root.mkdir(parents=True, exist_ok=True)
    cfg = root / "config.toml"
    cfg.write_text(
        f'[plugins."{plugin}"]\nenabled = true\n'
        f'[hooks.state."{plugin}:hooks/h.json:user_prompt_submit:0:0"]\n'
        'enabled = true\ntrusted_hash = "sha256:11"\ntrusted_content_hash = "sha256:22"\n'
    )
    return cfg


def _hook_item(
    plugin: str = "demo@mp", event: str = "userPromptSubmit", status: str = "modified", **extra
) -> dict:
    return {
        "key": f"{plugin}:hooks/h.json:{event}:0:0",
        "eventName": event,
        "handlerType": "command",
        "source": "plugin",
        "pluginId": plugin,
        "enabled": True,
        "trustStatus": status,
        "currentHash": "sha256:aa/sha256:bb",
        **extra,
    }


def _setup_sync_roots(tmp_path) -> tuple[Path, Path, Path]:
    home, root_a, root_b = tmp_path / "home", tmp_path / "home/.codex", tmp_path / "other/.codex"
    _make_codex_bin(home)
    for root in (root_a, root_b):
        _write_trust(root)
        pdir = root / "plugins/cache/mp/demo/1.0"
        pdir.mkdir(parents=True)
        (pdir / "hook.js").write_text("v1\n")
    return home, root_a, root_b


def test_sync_validation_and_pending_filter():
    """Caller: sync approval filter for hooks/list entries.
    Consequence: blocks disabled events even across shifted indices and renamed hooks files."""
    assert sync._safe_segment("ponytail") and not sync._safe_segment("..")
    assert not sync._safe_segment("a/b") and not sync._safe_segment("")
    assert sync._safe_key("demo@mp:h:a:0:0") == "demo@mp:h:a:0:0"
    assert sync._safe_key('demo@mp:h:"a":0:0') is None
    assert sync._safe_key("demo@mp:h:\n:0:0") is None
    assert sync._safe_key("/abs/hooks.json:a:0:0") is None
    assert sync._split_hashes("sha256:1/sha256:2") == ("sha256:1", "sha256:2")
    assert sync._split_hashes("md5:1/sha256:2") is None and sync._split_hashes("no-slash") is None

    pending = sync._pending_approvals(
        [
            _hook_item("demo@mp", "userPromptSubmit", "modified", command="echo OK"),
            _hook_item("demo@mp", "stop", "untrusted", command="echo NEW"),
            _hook_item("demo@mp", "sessionStart", "modified", enabled=False, command="echo OFF"),
            _hook_item("demo@mp", "preToolUse", "modified", source="user", command="echo USER"),
            _hook_item(
                "demo@mp",
                "stop",
                "modified",
                key="other@mp:hooks/h.json:stop:0:0",
                command="echo SPOOF",
            ),
            _hook_item(
                "demo@mp",
                "subagentStart",
                "modified",
                key="demo@mp:hooks/h.json:subagent_start:0:0",
                command="echo SWAPPED_MODIFIED",
            ),
            _hook_item(
                "demo@mp",
                "subagentStart",
                "modified",
                key="demo@mp:hooks/h.json:subagent_start:1:0",
                command="echo DISABLED",
            ),
            _hook_item(
                "demo@mp",
                "subagentStart",
                "untrusted",
                key="demo@mp:hooks/h.json:subagent_start:2:0",
                command="echo SHIFTED",
            ),
            _hook_item(
                "demo@mp",
                "subagentStart",
                "untrusted",
                key="demo@mp:hooks/renamed.json:subagent_start:0:0",
                command="echo RENAMED",
            ),
            _hook_item("demo@mp", "postToolUse", "trusted", command="echo TRUSTED"),
            _hook_item("stranger@mp", "userPromptSubmit", "untrusted", command="echo S"),
        ],
        known={"demo@mp"},
        disabled_keys={"demo@mp:hooks/h.json:subagent_start:1:0"},
    )
    assert pending == [
        (
            "demo@mp:hooks/h.json:userPromptSubmit:0:0",
            "demo@mp",
            "UserPromptSubmit",
            "echo OK",
            "sha256:aa",
            "sha256:bb",
            False,
        ),
        (
            "demo@mp:hooks/h.json:stop:0:0",
            "demo@mp",
            "Stop",
            "echo NEW",
            "sha256:aa",
            "sha256:bb",
            True,
        ),
    ]


def test_sync_explicit_roots_and_trusted_cache_hit(tmp_path, monkeypatch):
    """Caller: approve_known with explicit root selection and already-trusted hooks.
    Consequence: touches only selected roots and caches clean trusted runs."""
    home, root_a, root_b = _setup_sync_roots(tmp_path)
    monkeypatch.setenv("CODEX_HOME", str(root_b))
    monkeypatch.setenv("ORCA_USER_DATA_PATH", str(tmp_path / "orca"))
    inspected: list[Path] = []
    reply = {"result": {"data": [{"hooks": [_hook_item("demo@mp", status="trusted")]}]}}
    monkeypatch.setattr(
        sync, "_query_hooks_state", lambda b, h, r, raw: (inspected.append(r) or reply, "sha256:v1")
    )
    assert sync.approve_known(home, [root_a], use_cache=True) == []
    assert inspected == [root_a]
    assert sync.approve_known(home, [root_a], use_cache=True) == []
    assert inspected == [root_a]


def test_sync_mid_inspection_drift_not_cached_and_writes_exact_hashes(tmp_path, monkeypatch):
    """Caller: approve_known when a plugin updates mid-probe before cache save.
    Consequence: leaves entry uncached and approves exact keys/hashes on next run."""
    home, root_a, _ = _setup_sync_roots(tmp_path)
    writes: list[tuple[Path, list, str]] = []
    status_box = ["trusted"]
    mutate_box = [True]

    def _fake_probe(binary, h, root, raw):
        if mutate_box[0]:
            (root / "plugins/cache/mp/demo/1.0/hook.js").write_text("v-raced\n")
            mutate_box[0] = False
        item = _hook_item("demo@mp", status=status_box[0], command="echo V")
        return {"result": {"data": [{"hooks": [item]}]}}, "sha256:ver1"

    monkeypatch.setattr(sync, "_query_hooks_state", _fake_probe)
    monkeypatch.setattr(
        sync, "_batch_write", lambda b, h, r, items, ver: writes.append((r, items, ver))
    )
    assert sync.approve_known(home, [root_a], use_cache=True) == []
    status_box[0] = "modified"
    repaired = sync.approve_known(home, [root_a], use_cache=True)
    assert repaired == ["approved Codex plugin hooks: demo@mp (UserPromptSubmit: echo V)"]
    assert len(writes) == 1 and writes[0][2] == "sha256:ver1"
    assert writes[0][1][0][0] == "demo@mp:hooks/h.json:userPromptSubmit:0:0"
    assert writes[0][1][0][4:6] == ("sha256:aa", "sha256:bb")


def test_sync_home_returns_clean_only_when_every_root_is_clean(tmp_path, monkeypatch):
    """Caller: sync_home across multiple active Codex roots.
    Consequence: returns clean=True only when every root succeeds; one failing root flips clean."""
    home, root_a, root_b = _setup_sync_roots(tmp_path)
    monkeypatch.setenv("CODEX_HOME", str(root_b))
    monkeypatch.setenv("ORCA_USER_DATA_PATH", str(tmp_path / "orca"))
    reply = {"result": {"data": [{"hooks": [_hook_item("demo@mp", status="trusted")]}]}}
    monkeypatch.setattr(sync, "_query_hooks_state", lambda *a: (reply, "sha256:v1"))
    assert sync.sync_home(home) == ([], True)

    (root_b / "plugins/cache/mp/demo/1.0/hook.js").write_text("v-fail\n")

    def _fail_second(binary, h, root, raw):
        if root == root_b:
            raise TimeoutError("boom")
        return reply, "sha256:v1"

    monkeypatch.setattr(sync, "_query_hooks_state", _fail_second)
    assert sync.sync_home(home) == ([], False)


def test_sync_config_drift_and_missing_version_report_not_clean(tmp_path, monkeypatch):
    """Caller: sync_home when config.toml changes mid-probe or user layer version is absent.
    Consequence: neither caches nor reports clean, so install falls back to doctor check."""
    home, root, _ = _setup_sync_roots(tmp_path)
    monkeypatch.delenv("CODEX_HOME", raising=False)
    monkeypatch.setenv("ORCA_USER_DATA_PATH", str(tmp_path / "orca"))
    probes = 0

    def _mutate_cfg(binary, h, r, raw):
        nonlocal probes
        probes += 1
        (r / "config.toml").write_text((r / "config.toml").read_text() + "\n# edited\n")
        return {"result": {"data": [{"hooks": [_hook_item("demo@mp", status="trusted")]}]}}, "v1"

    monkeypatch.setattr(sync, "_query_hooks_state", _mutate_cfg)
    assert sync.sync_home(home) == ([], False)
    assert sync.sync_home(home) == ([], False) and probes == 2

    mod_reply = {"result": {"data": [{"hooks": [_hook_item("demo@mp", status="modified")]}]}}
    monkeypatch.setattr(sync, "_query_hooks_state", lambda *a: (mod_reply, None))
    monkeypatch.setattr(
        sync, "_batch_write", lambda *a: pytest.fail("must not write without config version")
    )
    assert sync.sync_home(home) == ([], False)
