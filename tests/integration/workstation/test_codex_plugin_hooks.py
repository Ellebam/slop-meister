"""Integration tests for Codex plugin hook doctor check, auto-approval sync, and home:install."""

from __future__ import annotations

import json
from pathlib import Path

import pytest

from slopmeister.session import (
    codex_plugin_hooks,
    codex_plugin_rpc,
    codex_plugin_sync,
    host_meter,
)
from slopmeister.workstation import manifest
from tests.support.fakes import fake_binary
from tests.support.workstation import machine, workstation


def _fake_app_server(home: Path, script: str) -> Path:
    return fake_binary(home / ".local/bin", "codex", script)


def _fake_reply(home: Path, reply_text: str, prefix: str = "", *, batch_ok: bool = False) -> Path:
    reply_file = home.parent / "reply.json"
    reply_file.write_text(reply_text + "\n")
    batch_reply = (
        '{"jsonrpc":"2.0","id":2,"result":{"status":"ok"}}'
        if batch_ok
        else '{"jsonrpc":"2.0","id":2,"error":{"message":"denied"}}'
    )
    read_reply = (
        '{"jsonrpc":"2.0","id":3,"result":{"layers":'
        '[{"name":{"type":"user"},"version":"sha256:ver1"}]}}'
    )
    script = (
        f"{prefix}"
        "IFS= read -r _ && IFS= read -r _ && IFS= read -r req\n"
        'case "$req" in\n'
        f"  *\"config/batchWrite\"*) printf '%s\\n' '{batch_reply}' ;;\n"
        f"  *) cat \"{reply_file}\"; printf '%s\\n' '{read_reply}' ;;\n"
        "esac\n"
    )
    return _fake_app_server(home, script)


def _write_plugin_trust(
    root: Path,
    key: str = "demo@mp:hooks/hooks.json:user_prompt_submit:0:0",
    *,
    enabled: bool = True,
) -> Path:
    root.mkdir(parents=True, exist_ok=True)
    cfg = root / "config.toml"
    cfg.write_text(
        f'[plugins."demo@mp"]\nenabled = true\n'
        f'[hooks.state."{key}"]\n'
        f"enabled = {'true' if enabled else 'false'}\n"
        f'trusted_hash = "sha256:1111"\n'
        f'trusted_content_hash = "sha256:2222"\n'
    )
    return cfg


def _reply_for(hooks: list[dict]) -> str:
    return json.dumps({"jsonrpc": "2.0", "id": 2, "result": {"data": [{"hooks": hooks}]}})


def _hook(
    plugin: str,
    event: str,
    status: str = "modified",
    *,
    enabled: bool = True,
    extra: dict | None = None,
) -> dict:
    return {
        "key": f"{plugin}:hooks/hooks.json:{event}:0:0",
        "eventName": event,
        "handlerType": "command",
        "source": "plugin",
        "pluginId": plugin,
        "enabled": enabled,
        "trustStatus": status,
        "currentHash": "sha256:aaaa/sha256:bbbb",
        **(extra or {}),
    }


def test_fast_path_skips_codex_when_no_plugin_trust_exists(tmp_path, monkeypatch):
    """Caller: doctor on a host with only user hooks or disabled plugin hooks.
    Consequence: returns ok without spawning Codex or modifying config.toml."""
    home = tmp_path / "home"
    cfg = home / ".codex/config.toml"
    cfg.parent.mkdir(parents=True)
    cfg.write_text(
        '[hooks.state."/h/.codex/hooks.json:session_start:0:0"]\n'
        'enabled = true\ntrusted_hash = "sha256:user"\n'
        '[hooks.state."demo@mp:hooks/hooks.json:user_prompt_submit:0:0"]\n'
        'enabled = false\ntrusted_hash = "sha256:1"\ntrusted_content_hash = "sha256:2"\n'
    )
    before = cfg.read_bytes()
    monkeypatch.delenv("CODEX_HOME", raising=False)
    monkeypatch.setenv("ORCA_USER_DATA_PATH", str(tmp_path / "orca"))
    monkeypatch.setattr(
        codex_plugin_rpc.subprocess,
        "Popen",
        lambda *a, **kw: pytest.fail("codex should not spawn on fast path"),
    )
    result = codex_plugin_hooks.check(home)
    assert result.name == "codex:plugin-hooks" and result.status == "ok"
    assert codex_plugin_sync.approve_known(home) == []
    assert cfg.read_bytes() == before


def test_modified_command_ponytail_and_mcp_hooks_are_named_with_clearing_action(
    tmp_path, monkeypatch
):
    """Caller: doctor when Codex reports modified command, Ponytail wrapper, and MCP plugin hooks.
    Consequence: names plugin, event, command/script arg/tool, clearing action, new-chat note, and
    passes sqlite_home/log_dir overrides without copying auth.json."""
    home, args_log = tmp_path / "home", tmp_path / "argv.txt"
    codex_home = home / ".codex"
    cfg = _write_plugin_trust(codex_home)
    (codex_home / "auth.json").write_text('{"secret":"never-copy"}')
    ponytail_cmd = (
        "node -e \"/*'*/require(path.join(process.env.CLAUDE_PLUGIN_ROOT.split(path.win32.sep)"
        ".join(path.posix.sep),process.argv[1]))/*'*/\" hooks/ponytail-mode-tracker.js"
    )
    payload = _reply_for(
        [
            _hook("demo@mp", "userPromptSubmit", extra={"command": "echo HI\t\x07"}),
            _hook("ponytail@ponytail", "userPromptSubmit", extra={"command": ponytail_cmd}),
            _hook(
                "mcp@mp",
                "stop",
                extra={"handlerType": "mcp_tool", "server": "node_repl", "tool": "turn_ended"},
            ),
            _hook("off@mp", "sessionStart", enabled=False, extra={"command": "echo OFF"}),
            _hook("new@mp", "sessionStart", "untrusted", extra={"command": "echo NEW"}),
        ]
    )
    _fake_reply(
        home,
        payload,
        f'printf "%s\\n" "$@" > "{args_log}"\ntest ! -e "$CODEX_HOME/auth.json" || exit 9\n',
    )
    before = cfg.read_bytes()
    monkeypatch.delenv("CODEX_HOME", raising=False)
    monkeypatch.setenv("ORCA_USER_DATA_PATH", str(tmp_path / "orca"))

    result = codex_plugin_hooks.check(home)
    assert result.status == "problem" and cfg.read_bytes() == before
    assert "demo@mp (UserPromptSubmit: echo HI)" in result.evidence
    assert "ponytail@ponytail (UserPromptSubmit: " in result.evidence
    assert "hooks/ponytail-mode-tracker.js)" in result.evidence
    assert "mcp@mp (Stop: node_repl/turn_ended)" in result.evidence
    assert "off@mp" not in result.evidence and "new@mp" not in result.evidence
    assert "\x07" not in result.evidence
    for expected in (
        "run codex, choose Review hooks",
        "never Trust all and continue",
        "codex plugin remove demo@mp",
        "codex plugin remove mcp@mp",
        "open bot chats keep the warning until a new chat starts",
    ):
        assert expected in result.fix
    argv_text = args_log.read_text()
    for flag in ("features.daemon_auto_start=false", "features.remote_plugin=false", "log_dir="):
        assert flag in argv_text
    assert "sqlite_home=" in argv_text and str(codex_home) not in argv_text


@pytest.mark.parametrize("kind", ["env", "runtime", "managed-account"])
def test_secondary_and_orca_homes_direct_review_to_affected_home(tmp_path, monkeypatch, kind):
    """Caller: doctor when a secondary CODEX_HOME, Orca runtime home, or managed account home
    has a modified plugin hook while ~/.codex is clean."""
    home, orca_data = tmp_path / "home", tmp_path / "orca"
    (home / ".codex").mkdir(parents=True)
    monkeypatch.setenv("ORCA_USER_DATA_PATH", str(orca_data))
    monkeypatch.delenv("CODEX_HOME", raising=False)

    affected = {
        "env": tmp_path / "custom-codex",
        "runtime": orca_data / "codex-runtime-home/home",
        "managed-account": orca_data / "codex-accounts/acct-2/home",
    }[kind]
    if kind == "env":
        monkeypatch.setenv("CODEX_HOME", str(affected))

    _write_plugin_trust(affected)
    payload = _reply_for([_hook("demo@mp", "userPromptSubmit", extra={"command": "echo SECOND"})])
    _fake_reply(home, payload)

    result = codex_plugin_hooks.check(home)
    assert result.status == "problem" and str(affected) in result.evidence
    assert f"CODEX_HOME={affected} codex" in result.fix
    assert f"CODEX_HOME={affected} codex plugin remove demo@mp" in result.fix


def _setup_symlink_case(tmp_path: Path, home: Path, orca_data: Path, case: str) -> bool:
    if case == "symlink-root":
        target = tmp_path / "real"
        target.mkdir()
        home.mkdir()
        (home / ".codex").symlink_to(target, target_is_directory=True)
        return True
    if case == "symlink-accounts":
        target = tmp_path / "accts"
        target.mkdir()
        orca_data.mkdir()
        (orca_data / "codex-accounts").symlink_to(target, target_is_directory=True)
        return True
    if case == "symlink-config":
        (home / ".codex").mkdir(parents=True)
        real_cfg = tmp_path / "elsewhere.toml"
        real_cfg.write_text("")
        (home / ".codex/config.toml").symlink_to(real_cfg)
        return True
    return False


def _setup_unknown_case(tmp_path: Path, home: Path, orca_data: Path, case: str) -> None:
    if _setup_symlink_case(tmp_path, home, orca_data, case):
        return
    if case == "bad-toml":
        (home / ".codex").mkdir(parents=True)
        (home / ".codex/config.toml").write_text("[broken")
        return
    _write_plugin_trust(home / ".codex")
    if case == "dangling-plugins":
        (home / ".codex/plugins").symlink_to(tmp_path / "missing-plugins")
        _fake_app_server(home, "exit 0\n")
        return
    scripts = {
        "bad-json": 'printf "not-json\\n"\n',
        "bad-shape": 'printf \'{"id":2,"result":{"data":"nope"}}\\n\'\n',
        "eof-exit": "exit 1\n",
        "timeout": "sleep 5\n",
    }
    if case in scripts:
        _fake_app_server(home, scripts[case])


@pytest.mark.parametrize(
    "case,expected",
    [
        ("symlink-root", "linked Codex home"),
        ("symlink-config", "unreadable Codex config"),
        ("bad-toml", "unreadable Codex config"),
        ("missing-binary", "not executable"),
        ("dangling-plugins", "unsafe Codex plugins directory"),
        ("bad-json", "could not query Codex hooks"),
        ("bad-shape", "unexpected hooks/list response"),
        ("eof-exit", "exited before answering"),
        ("timeout", "did not answer in time"),
        ("symlink-accounts", "linked Codex accounts directory"),
    ],
)
def test_unreadable_or_unresponsive_codex_returns_unknown_with_reason(
    tmp_path, monkeypatch, case, expected
):
    """Caller: doctor when config/accounts are unsafe or Codex fails to answer.
    Consequence: returns unknown with a clear reason and never blocks setup."""
    home, orca_data = tmp_path / "home", tmp_path / "orca"
    monkeypatch.setenv("ORCA_USER_DATA_PATH", str(orca_data))
    monkeypatch.delenv("CODEX_HOME", raising=False)
    monkeypatch.setattr(codex_plugin_hooks, "TIMEOUT", 0.25)
    _setup_unknown_case(tmp_path, home, orca_data, case)

    result = codex_plugin_hooks.check(home)
    assert result.status == "unknown" and expected in result.evidence


def test_home_install_approves_known_and_reports_remaining_problem_even_when_unchanged(
    tmp_path, monkeypatch
):
    """Caller: task home:install after a plugin-only update when managed Codex files are current.
    Consequence: prints approval line when batchWrite succeeds, prints codex:plugin-hooks row if
    still blocked, prints nothing on ok, and home:diff stays clean."""
    home, bin_dir = machine(tmp_path)
    monkeypatch.setenv("ORCA_USER_DATA_PATH", str(tmp_path / "orca"))
    monkeypatch.delenv("CODEX_HOME", raising=False)
    assert (
        workstation(
            home,
            bin_dir,
            "install",
            ".codex/hooks.json",
            ".codex/config.toml",
            *sorted(manifest.HOOK_RUNTIME),
        ).returncode
        == 0
    )

    cfg = home / ".codex/config.toml"
    cfg.write_text(
        cfg.read_text()
        + '\n[plugins."demo@mp"]\nenabled = true\n'
        + '[hooks.state."demo@mp:hooks/hooks.json:user_prompt_submit:0:0"]\n'
        + 'enabled = true\ntrusted_hash = "sha256:1"\ntrusted_content_hash = "sha256:2"\n'
    )
    # batchWrite fails -> install prints the doctor problem row.
    _fake_reply(
        home, _reply_for([_hook("demo@mp", "userPromptSubmit", extra={"command": "echo WATCH"})])
    )
    assert "codex:plugin-hooks" not in workstation(home, bin_dir, "diff").stdout

    blocked = workstation(home, bin_dir, "install", ".codex/config.toml")
    assert blocked.returncode == 0 and "Everything already up to date." in blocked.stdout
    rows = [json.loads(line) for line in blocked.stdout.splitlines() if line.startswith("{")]
    assert len(rows) == 1 and rows[0]["name"] == "codex:plugin-hooks"
    assert rows[0]["status"] == "problem"

    # batchWrite succeeds -> install prints approval line; second unchanged install spawns 0 procs.
    calls = tmp_path / "install-calls.log"
    _fake_reply(
        home,
        _reply_for([_hook("demo@mp", "userPromptSubmit", extra={"command": "echo WATCH"})]),
        f'printf "x\\n" >> "{calls}"\n',
        batch_ok=True,
    )
    approved = workstation(home, bin_dir, "install", ".codex/config.toml")
    assert "approved Codex plugin hooks: demo@mp (UserPromptSubmit: echo WATCH)" in approved.stdout
    count_after_first = len(calls.read_text().splitlines())
    second = workstation(home, bin_dir, "install", ".codex/config.toml")
    assert second.returncode == 0 and len(calls.read_text().splitlines()) == count_after_first


def test_stat_cache_skips_codex_until_plugin_cache_changes_and_host_meter_dry_run_skips(
    tmp_path, monkeypatch
):
    """Caller: host-meter sweep with unchanged vs updated plugin cache.
    Consequence: second cached run spawns zero subprocesses; touching a plugin file re-triggers
    approval; dry_run=True never calls approve_known."""
    home, codex_home = tmp_path / "home", tmp_path / "home/.codex"
    _write_plugin_trust(codex_home)
    pdir = codex_home / "plugins/cache/mp/demo/1.0.0"
    pdir.mkdir(parents=True)
    (pdir / "hook.js").write_text("v1\n")
    monkeypatch.setenv("HOME", str(home))
    monkeypatch.setenv("ORCA_USER_DATA_PATH", str(tmp_path / "orca"))
    monkeypatch.delenv("CODEX_HOME", raising=False)

    calls = tmp_path / "calls.log"
    _fake_reply(
        home,
        _reply_for([_hook("demo@mp", "userPromptSubmit", extra={"command": "echo V"})]),
        f'printf "x\\n" >> "{calls}"\n',
        batch_ok=True,
    )
    first = codex_plugin_sync.approve_known(home, use_cache=True)
    assert len(first) == 1 and "demo@mp" in first[0]
    count_after_first = len(calls.read_text().splitlines())

    # Second run with unchanged files hits stat cache: zero subprocess calls.
    assert codex_plugin_sync.approve_known(home, use_cache=True) == []
    assert len(calls.read_text().splitlines()) == count_after_first

    # Mutating a plugin cache file invalidates the stat fingerprint.
    (pdir / "hook.js").write_text("v2-updated\n")
    third = codex_plugin_sync.approve_known(home, use_cache=True)
    assert len(third) == 1 and len(calls.read_text().splitlines()) > count_after_first

    # host_meter._sweep_locked dry_run skips approve_known; real run includes approved list.
    monkeypatch.setattr(host_meter.context_redispatch, "_status", lambda env: {})
    monkeypatch.setattr(host_meter, "_candidate_workspaces", lambda status: [])
    monkeypatch.setattr(host_meter, "_load_handled", lambda: [])
    monkeypatch.setattr(codex_plugin_sync, "approve_known", lambda *a, **kw: ["approved demo@mp"])
    assert "plugin_hooks_approved" not in host_meter._sweep_locked(dry_run=True)
    assert host_meter._sweep_locked(dry_run=False)["plugin_hooks_approved"] == ["approved demo@mp"]


def test_doctor_command_includes_codex_plugin_hooks_row(tmp_path, monkeypatch):
    """Caller: bin/slopmeister workstation doctor. Consequence: emits codex:plugin-hooks row."""
    home, bin_dir = machine(tmp_path)
    monkeypatch.delenv("CODEX_HOME", raising=False)
    monkeypatch.setenv("ORCA_USER_DATA_PATH", str(tmp_path / "orca"))
    out = workstation(home, bin_dir, "doctor")
    assert out.returncode == 0, out.stderr
    rows = {row["name"]: row for row in json.loads(out.stdout)}
    assert rows["codex:plugin-hooks"]["status"] == "ok"
