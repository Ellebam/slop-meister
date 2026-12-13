"""Unit tests for Codex plugin hook inspection, auto-approval sync, and entry points."""

from __future__ import annotations

import json
from pathlib import Path

import pytest

from slopmeister.session import codex_plugin_hooks as hooks
from slopmeister.session import codex_plugin_rpc as rpc
from slopmeister.session import codex_plugin_sync as sync
from slopmeister.session import host_meter
from slopmeister.workstation import codex_hooks, install


def _make_codex_bin(home: Path) -> Path:
    binary = home / hooks.CODEX_BINARY
    binary.parent.mkdir(parents=True, exist_ok=True)
    binary.write_text("#!/bin/sh\n")
    binary.chmod(0o755)
    return binary


def _write_trust(root: Path, plugin: str = "demo@mp", *, enabled: bool = True) -> Path:
    root.mkdir(parents=True, exist_ok=True)
    cfg = root / "config.toml"
    cfg.write_text(
        f'[plugins."{plugin}"]\nenabled = true\n'
        f'[hooks.state."{plugin}:hooks/h.json:user_prompt_submit:0:0"]\n'
        f"enabled = {'true' if enabled else 'false'}\n"
        'trusted_hash = "sha256:11"\n'
        'trusted_content_hash = "sha256:22"\n'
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


def test_platform_orca_data_and_codex_roots(tmp_path, monkeypatch):
    """Caller: root discovery on macOS and Linux with custom env and Orca accounts.
    Consequence: returns deduplicated active roots and refuses symlinked account folders."""
    home = tmp_path / "home"
    monkeypatch.delenv("ORCA_USER_DATA_PATH", raising=False)
    monkeypatch.setenv("SLOPMEISTER_PLATFORM", "darwin")
    assert hooks.platform() == "darwin"
    assert hooks.orca_data(home) == home / "Library/Application Support/orca"

    monkeypatch.setenv("SLOPMEISTER_PLATFORM", "linux")
    monkeypatch.setenv("XDG_CONFIG_HOME", str(tmp_path / "xdg"))
    assert hooks.orca_data(home) == tmp_path / "xdg/orca"

    orca = tmp_path / "orca"
    (orca / "codex-accounts/a1/home").mkdir(parents=True)
    monkeypatch.setenv("ORCA_USER_DATA_PATH", str(orca))
    monkeypatch.setenv("CODEX_HOME", str(tmp_path / "custom"))
    assert hooks.codex_roots(home) == [
        home / ".codex",
        tmp_path / "custom",
        orca / "codex-runtime-home/home",
        orca / "codex-accounts/a1/home",
    ]

    (orca / "codex-accounts/bad").symlink_to(tmp_path)
    with pytest.raises(OSError, match="linked Codex account directory"):
        hooks.codex_roots(home)

    (orca / "codex-accounts/bad").unlink()
    linked = tmp_path / "orca-linked"
    linked.mkdir()
    (linked / "codex-accounts").symlink_to(orca / "codex-accounts")
    monkeypatch.setenv("ORCA_USER_DATA_PATH", str(linked))
    with pytest.raises(OSError, match="linked Codex accounts directory"):
        hooks.codex_roots(home)


def test_saved_plugin_state_and_formatting_helpers():
    """Caller: TOML parser and display formatters for hook actions and keys.
    Consequence: filters disabled/empty trust entries and keeps long trailing script names."""
    assert hooks.is_plugin_hook_key("ponytail@ponytail:hooks/h.json:stop:0:0")
    assert not hooks.is_plugin_hook_key("/home/u/.codex/hooks.json:stop:0:0")
    assert not hooks.is_plugin_hook_key("C:foo@bar:stop:0:0")
    assert not hooks.is_plugin_hook_key("plain:stop:0:0")

    known, disabled = hooks.saved_plugin_state(
        {
            "plugins": {"off@mp": {"enabled": False}, "ok@mp": {"enabled": True}},
            "hooks": {
                "state": {
                    "ok@mp:h:a:0:0": {"enabled": True, "trusted_hash": "sha256:1"},
                    "ok@mp:h:b:0:0": {"enabled": False, "trusted_hash": "sha256:2"},
                    "off@mp:h:a:0:0": {"enabled": True, "trusted_hash": "sha256:3"},
                    "empty@mp:h:a:0:0": {"enabled": True, "trusted_hash": "   "},
                    "/u/.codex/hooks.json:a:0:0": {"enabled": True, "trusted_hash": "sha256:4"},
                }
            },
        }
    )
    assert known == {"ok@mp"} and disabled == {"ok@mp:h:b:0:0"}
    assert hooks.saved_plugin_state({}) == (set(), set())

    long_cmd = "node -e '" + ("x" * 260) + "' hooks/ponytail-mode-tracker.js"
    cleaned = hooks.clean_text(long_cmd)
    assert len(cleaned) <= hooks.MAX_ACTION and " ... " in cleaned
    assert cleaned.endswith("hooks/ponytail-mode-tracker.js")
    assert hooks.clean_text("\x07\t", "none") == "none"
    assert hooks.hook_action({"command": "echo hi\x07"}) == "echo hi"
    assert hooks.hook_action({"server": "srv", "tool": "run"}) == "srv/run"
    assert hooks.hook_action({"handlerType": "command"}) == "command"
    assert hooks.event_label("userPromptSubmit") == "UserPromptSubmit"

    with pytest.raises(ValueError, match="unexpected hooks/list"):
        hooks.extract_hooks({"result": {"data": "bad"}})
    with pytest.raises(ValueError, match="unexpected hooks/list"):
        hooks.extract_hooks({"result": {"data": [{"hooks": "bad"}]}})


def test_plugins_target_and_rpc_helpers(tmp_path):
    """Caller: plugin directory validation and app-server command builders.
    Consequence: refuses dangling plugins links and injects sqlite_home/log_dir overrides."""
    root = tmp_path / ".codex"
    assert hooks.plugins_target(root) is None
    _write_trust(root)
    (root / "plugins").symlink_to(tmp_path / "missing")
    with pytest.raises(OSError, match="unsafe Codex plugins directory"):
        hooks.plugins_target(root)
    (root / "plugins").unlink()
    (root / "plugins").mkdir()
    assert hooks.plugins_target(root) == (root / "plugins").resolve()

    argv = rpc.app_server_argv(Path("/bin/codex"), tmp_path / "sq", tmp_path / "lg")
    assert f"sqlite_home={json.dumps(str(tmp_path / 'sq'))}" in argv
    assert f"log_dir={json.dumps(str(tmp_path / 'lg'))}" in argv
    assert '"method": "hooks/list"' in rpc.rpc_messages(
        [{"jsonrpc": "2.0", "id": 2, "method": "hooks/list", "params": {}}]
    )


def test_check_reports_problem_override_ok_and_unknown(tmp_path, monkeypatch):
    """Caller: read-only doctor check with mocked query_hooks_list, including CODEX_HOME override.
    Consequence: names CODEX_HOME when an override points elsewhere, and reports ok/unknown."""
    home, orca = tmp_path / "home", tmp_path / "orca"
    _write_trust(home / ".codex")
    monkeypatch.setenv("ORCA_USER_DATA_PATH", str(orca))
    monkeypatch.delenv("CODEX_HOME", raising=False)

    assert hooks.check(home).status == "unknown"  # binary missing
    _make_codex_bin(home)

    reply = {
        "result": {
            "data": [
                {
                    "hooks": [
                        _hook_item("demo@mp", "userPromptSubmit", command="echo RUN"),
                        _hook_item("demo@mp", "stop", enabled=False, command="echo NO"),
                    ]
                }
            ]
        }
    }
    monkeypatch.setattr(hooks, "query_hooks_list", lambda *a, **kw: reply)
    problem = hooks.check(home)
    assert (
        problem.status == "problem" and "demo@mp (UserPromptSubmit: echo RUN)" in problem.evidence
    )
    assert "echo NO" not in problem.evidence and "run codex, choose" in problem.fix

    # When CODEX_HOME points to another folder, ~/.codex recovery commands must name CODEX_HOME.
    monkeypatch.setenv("CODEX_HOME", str(tmp_path / "other"))
    overridden = hooks.check(home)
    assert f"CODEX_HOME={home / '.codex'} codex" in overridden.fix
    assert f"CODEX_HOME={home / '.codex'} codex plugin remove demo@mp" in overridden.fix

    monkeypatch.setattr(hooks, "query_hooks_list", lambda *a, **kw: {"result": {"data": []}})
    assert hooks.check(home).status == "ok"

    def _boom(*a, **kw):
        raise TimeoutError("timed out")

    monkeypatch.setattr(hooks, "query_hooks_list", _boom)
    assert "timed out" in hooks.check(home).evidence


def test_install_notice_entry_point(tmp_path, monkeypatch, capsys):
    """Caller: install._sync_codex_plugin_hooks for clean vs unresolved sync results.
    Consequence: skips redundant doctor check when sync_home reports clean, prints row when not."""
    home = tmp_path / "home"
    calls: list[Path] = []
    checked: list[Path] = []

    def _fake_check(arg_home: Path) -> hooks.CheckResult:
        checked.append(arg_home)
        return hooks.CheckResult(hooks.ROW, "problem", "still blocked", "fix it")

    monkeypatch.setattr(
        sync, "sync_home", lambda h: (calls.append(h) or ["approved demo@mp"], True)
    )
    monkeypatch.setattr(hooks, "check", _fake_check)
    install._sync_codex_plugin_hooks(home, {"unrelated"})
    assert capsys.readouterr().out == "" and calls == [] and checked == []

    install._sync_codex_plugin_hooks(home, {codex_hooks.NAME})
    assert capsys.readouterr().out.splitlines() == ["approved demo@mp"]
    assert calls == [home] and checked == []

    monkeypatch.setattr(sync, "sync_home", lambda h: ([], False))
    install._sync_codex_plugin_hooks(home, {install.CODEX_CONFIG})
    rows = [json.loads(line) for line in capsys.readouterr().out.splitlines()]
    assert len(rows) == 1 and rows[0]["status"] == "problem" and checked == [home]


def test_host_meter_entry_point(tmp_path, monkeypatch):
    """Caller: host_meter._sweep_locked in dry-run vs real mode.
    Consequence: dry-run skips approve_known; real mode passes home with use_cache=True."""
    home = tmp_path / "home"
    calls: list[tuple[Path, dict]] = []

    def _fake_approve(arg_home: Path, **kw: object) -> list[str]:
        calls.append((arg_home, kw))
        return ["approved demo@mp"]

    monkeypatch.setattr(sync, "approve_known", _fake_approve)
    monkeypatch.setattr(host_meter.context_redispatch, "_status", lambda env: {})
    monkeypatch.setattr(host_meter, "_candidate_workspaces", lambda status: [])
    monkeypatch.setattr(host_meter, "_load_handled", lambda: [])
    monkeypatch.setattr(host_meter.Path, "home", classmethod(lambda cls: home))
    assert "plugin_hooks_approved" not in host_meter._sweep_locked(dry_run=True) and calls == []
    real = host_meter._sweep_locked(dry_run=False)
    assert real["plugin_hooks_approved"] == ["approved demo@mp"]
    assert calls == [(home, {"use_cache": True})]
    monkeypatch.setattr(sync, "approve_known", lambda h, **kw: [])
    assert "plugin_hooks_approved" not in host_meter._sweep_locked(dry_run=False)
