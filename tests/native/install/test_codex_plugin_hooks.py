"""Real Codex proof: Ponytail-shaped plugin updates, silent known-plugin approval via
config/batchWrite, strict opt-out for never-approved plugins and turned-off hooks, read-only
doctor detection, and Orca managed account homes."""

from __future__ import annotations

import contextlib
from dataclasses import dataclass
import json
import os
from pathlib import Path
import subprocess
import threading
import time
import tomllib

import pytest

from slopmeister.install.trust import TrustRequest, trust
from slopmeister.session import codex_plugin_hooks, codex_plugin_rpc, codex_plugin_sync
from slopmeister.workstation import codex_config, codex_hooks
from tests.native.install.discovery_fixture import CODEX
from tests.support.standin import capture_server

PONYTAIL_WRAPPER = (
    "node -e \"/*'*/require(path.join(process.env.CLAUDE_PLUGIN_ROOT.split(path.win32.sep)"
    ".join(path.posix.sep),process.argv[1]))/*'*/\""
)


@dataclass(frozen=True)
class CodexEnv:
    home: Path
    codex_home: Path
    ws: Path
    tmp: Path
    port: int


def _snapshot(root: Path) -> dict[str, bytes]:
    return {
        str(p.relative_to(root)): p.read_bytes()
        for p in sorted(root.rglob("*"))
        if p.is_file() and not p.is_symlink()
    }


def _cmd_group(command: str) -> list[dict]:
    return [{"hooks": [{"type": "command", "command": command, "timeout": 10}]}]


def _write_ponytail_plugin(mp_root: Path, version: str, *, with_new_event: bool = False) -> None:
    plug, stranger = mp_root / "plugins/ponytail", mp_root / "plugins/stranger"
    (mp_root / ".agents/plugins").mkdir(parents=True, exist_ok=True)
    marketplace = {
        "name": "ponytail",
        "interface": {"displayName": "Ponytail"},
        "plugins": [
            {"name": name, "source": {"source": "local", "path": f"./plugins/{name}"}}
            for name in ("ponytail", "stranger")
        ],
    }
    (mp_root / ".agents/plugins/marketplace.json").write_text(json.dumps(marketplace))
    for folder, name, rel_hooks in (
        (plug, "ponytail", "./hooks/claude-codex-hooks.json"),
        (stranger, "stranger", "./hooks/hooks.json"),
    ):
        (folder / ".codex-plugin").mkdir(parents=True, exist_ok=True)
        (folder / "hooks").mkdir(parents=True, exist_ok=True)
        manifest = {"name": name, "version": version, "description": name, "hooks": rel_hooks}
        (folder / ".codex-plugin/plugin.json").write_text(json.dumps(manifest))

    scripts = (
        ("SessionStart", "ponytail-activate.js"),
        ("UserPromptSubmit", "ponytail-mode-tracker.js"),
        ("SubagentStart", "ponytail-subagent.js"),
        *(("Stop", "ponytail-stop.js") for _ in range(int(with_new_event))),
    )
    hooks: dict[str, list[dict]] = {}
    for event, script in scripts:
        body = (
            "console.log('{}');\n" if event == "Stop" else f"console.log('{script}:{version}');\n"
        )
        (plug / "hooks" / script).write_text(body)
        hooks[event] = _cmd_group(f"{PONYTAIL_WRAPPER} hooks/{script}")
    (plug / "hooks/claude-codex-hooks.json").write_text(json.dumps({"hooks": hooks}))
    (stranger / "hooks/hooks.json").write_text(
        json.dumps({"hooks": {"UserPromptSubmit": _cmd_group("echo STRANGER")}})
    )


def _app_server_argv(port: int) -> list[str]:
    opts = [
        "features.daemon_auto_start=false",
        "features.remote_plugin=false",
        "model_provider=standin",
        'model_providers.standin.name="standin"',
        f'model_providers.standin.base_url="http://127.0.0.1:{port}/v1"',
        'model_providers.standin.wire_api="responses"',
        'model_providers.standin.env_key="OPENAI_API_KEY"',
        "project_root_markers=[]",
    ]
    return [str(CODEX), "app-server", *(item for opt in opts for item in ("-c", opt))]


def _wait_for(predicate, limit: float = 15.0) -> None:
    deadline = time.monotonic() + limit
    while time.monotonic() < deadline:
        if predicate():
            return
        time.sleep(0.05)
    raise TimeoutError("app-server timed out waiting for event")


def _send(process: subprocess.Popen[str], obj: dict) -> None:
    assert process.stdin is not None
    process.stdin.write(json.dumps(obj) + "\n")
    process.stdin.flush()


def _drive_turns(
    process: subprocess.Popen[str], messages: list[dict], ws: Path, turns: int
) -> list[dict]:
    _send(
        process,
        {
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "clientInfo": {"name": "native-test", "version": "1"},
                "capabilities": {"experimentalApi": True},
            },
        },
    )
    _wait_for(lambda: any(m.get("id") == 1 for m in list(messages)))
    _send(process, {"jsonrpc": "2.0", "method": "initialized", "params": {}})
    _send(
        process, {"jsonrpc": "2.0", "id": 10, "method": "hooks/list", "params": {"cwds": [str(ws)]}}
    )
    _wait_for(lambda: any(m.get("id") == 10 for m in list(messages)))
    hooks_list = [m for m in messages if m.get("id") == 10][0]["result"]["data"][0]["hooks"]
    _send(
        process,
        {
            "jsonrpc": "2.0",
            "id": 2,
            "method": "thread/start",
            "params": {"cwd": str(ws), "model": "stand-in"},
        },
    )
    _wait_for(lambda: any(m.get("id") == 2 and "result" in m for m in list(messages)))
    thread_id = [m for m in messages if m.get("id") == 2][0]["result"]["thread"]["id"]
    for idx in range(turns):
        done = sum(1 for m in list(messages) if m.get("method") == "turn/completed")
        _send(
            process,
            {
                "jsonrpc": "2.0",
                "id": 100 + idx,
                "method": "turn/start",
                "params": {
                    "threadId": thread_id,
                    "input": [{"type": "text", "text": f"Turn {idx}"}],
                },
            },
        )
        _wait_for(
            lambda c=done: sum(1 for m in list(messages) if m.get("method") == "turn/completed") > c
        )
    return hooks_list


def _run_app_server(env_cfg: CodexEnv, turns: int) -> tuple[list[dict], list[dict]]:
    env = {
        "PATH": os.environ["PATH"],
        "HOME": str(env_cfg.home),
        "TMPDIR": str(env_cfg.tmp),
        "CODEX_HOME": str(env_cfg.codex_home),
        "OPENAI_API_KEY": "stand-in",
    }
    process = subprocess.Popen(
        _app_server_argv(env_cfg.port),
        cwd=env_cfg.ws,
        env=env,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        start_new_session=True,
    )
    messages: list[dict] = []

    def reader() -> None:
        assert process.stdout is not None
        for line in process.stdout:
            if line.strip():
                with contextlib.suppress(ValueError):
                    messages.append(json.loads(line))

    threading.Thread(target=reader, daemon=True).start()
    try:
        hooks_list = _drive_turns(process, messages, env_cfg.ws, turns)
        completed = [m["params"]["run"] for m in messages if m.get("method") == "hook/completed"]
        return hooks_list, completed
    finally:
        codex_plugin_rpc.stop_group(process)


def _install_plugins(
    mp_root: Path, env_cfg: CodexEnv, version: str, *, add_mp: bool = False, new_event: bool = False
) -> None:
    _write_ponytail_plugin(mp_root, version, with_new_event=new_event)
    cli_env = {
        "PATH": os.environ["PATH"],
        "HOME": str(env_cfg.home),
        "TMPDIR": str(env_cfg.tmp),
        "CODEX_HOME": str(env_cfg.codex_home),
    }
    if add_mp:
        subprocess.run(
            [str(CODEX), "plugin", "marketplace", "add", str(mp_root)],
            cwd=env_cfg.ws,
            env=cli_env,
            check=True,
            capture_output=True,
        )
    for plugin in ("ponytail@ponytail", "stranger@ponytail"):
        subprocess.run(
            [str(CODEX), "plugin", "add", plugin],
            cwd=env_cfg.ws,
            env=cli_env,
            check=True,
            capture_output=True,
        )


def _approve_initial_ponytail(config_path: Path, hooks_list: list[dict]) -> None:
    """Approve ponytail's SessionStart + UserPromptSubmit, disable SubagentStart, leave stranger."""
    additions = []
    for hook in hooks_list:
        if hook.get("pluginId") != "ponytail@ponytail":
            continue
        th, tch = hook["currentHash"].split("/")
        enabled = "false" if hook["eventName"] == "subagentStart" else "true"
        additions.append(
            f'\n[hooks.state."{hook["key"]}"]\nenabled = {enabled}\n'
            f'trusted_hash = "{th}"\ntrusted_content_hash = "{tch}"'
        )
    config_path.write_text(config_path.read_text() + "\n".join(additions) + "\n")


def _prepare_live_env(tmp_path: Path, monkeypatch) -> tuple[CodexEnv, Path, Path]:
    home, orca_data = tmp_path / "home", tmp_path / "orca-data"
    env_cfg = CodexEnv(home, home / ".codex", tmp_path / "ws", tmp_path / "tmp", 0)
    for folder in (env_cfg.codex_home, env_cfg.ws, env_cfg.tmp, orca_data, home / ".local/bin"):
        folder.mkdir(parents=True)
    (home / ".local/bin/codex").symlink_to(CODEX)
    monkeypatch.setenv("HOME", str(home))
    monkeypatch.delenv("CODEX_HOME", raising=False)
    monkeypatch.setenv("ORCA_USER_DATA_PATH", str(orca_data))
    mp_root, cfg_path = tmp_path / "mp", env_cfg.codex_home / "config.toml"
    _install_plugins(mp_root, env_cfg, "5.3.3", add_mp=True)
    cfg_path.write_text(
        f"sqlite_home = {json.dumps(str(env_cfg.codex_home))}\n"
        f"log_dir = {json.dumps(str(env_cfg.codex_home / 'logs'))}\n" + cfg_path.read_text()
    )
    return env_cfg, mp_root, orca_data


def _assert_clean_turns(env_cfg: CodexEnv, count: int) -> None:
    _, runs = _run_app_server(env_cfg, turns=count)
    prompt_runs = [r for r in runs if r["eventName"] == "userPromptSubmit"]
    assert len(prompt_runs) == count and all(r["status"] == "completed" for r in prompt_runs)
    assert all(r["status"] != "failed" for r in runs), runs


def _assert_update_reproduces_and_doctor_names_args(live: CodexEnv, mp_root: Path) -> None:
    _install_plugins(mp_root, live, "5.4.0", new_event=True)
    _, broken = _run_app_server(live, turns=1)
    failed = [r for r in broken if r["eventName"] == "userPromptSubmit" and r["status"] == "failed"]
    assert failed and any(
        "plugin contents changed; hook approval required" in e.get("text", "")
        for e in failed[0].get("entries", [])
    )
    before = _snapshot(live.codex_home)
    problem = codex_plugin_hooks.check(live.home)
    assert problem.status == "problem" and _snapshot(live.codex_home) == before
    for text in (
        "ponytail@ponytail",
        "hooks/ponytail-activate.js",
        "hooks/ponytail-mode-tracker.js",
    ):
        assert text in problem.evidence
    assert "hooks/ponytail-subagent.js" not in problem.evidence
    assert "stranger@ponytail" not in problem.evidence


def _assert_concurrent_opt_out_rejected(live: CodexEnv, cfg_path: Path) -> None:
    """Real Codex proof: disabling a hook after hooks/list causes configVersionConflict."""
    original = cfg_path.read_bytes()
    known, disabled = codex_plugin_hooks.saved_plugin_state(tomllib.loads(original.decode()))
    reply, version = codex_plugin_sync._query_hooks_state(
        live.home / ".local/bin/codex", live.home, live.codex_home, original
    )
    pending = codex_plugin_sync._pending_approvals(
        codex_plugin_hooks.extract_hooks(reply), known, disabled
    )
    assert version and pending
    key = "ponytail@ponytail:hooks/claude-codex-hooks.json:user_prompt_submit:0:0"
    cfg_path.write_text(
        original.decode().replace(
            f'[hooks.state."{key}"]\nenabled = true', f'[hooks.state."{key}"]\nenabled = false'
        )
    )
    with pytest.raises(ValueError, match="configVersionConflict"):
        codex_plugin_sync._batch_write(
            live.home / ".local/bin/codex", live.home, live.codex_home, pending, version
        )
    assert tomllib.loads(cfg_path.read_text())["hooks"]["state"][key]["enabled"] is False
    cfg_path.write_bytes(original)


def _assert_auto_approval_respects_boundaries(live: CodexEnv, cfg_path: Path) -> None:
    _assert_concurrent_opt_out_rejected(live, cfg_path)
    before_toml = tomllib.loads(cfg_path.read_text())
    lines = codex_plugin_sync.approve_known(live.home, use_cache=True)
    assert len(lines) == 1
    for expected in (
        "ponytail@ponytail",
        "SessionStart",
        "UserPromptSubmit",
        "Stop",
        "hooks/ponytail-activate.js",
        "hooks/ponytail-mode-tracker.js",
        "hooks/ponytail-stop.js",
    ):
        assert expected in lines[0]
    assert "ponytail-subagent.js" not in lines[0] and "stranger" not in lines[0]

    after_toml = tomllib.loads(cfg_path.read_text())
    assert {k: v for k, v in after_toml.items() if k != "hooks"} == {
        k: v for k, v in before_toml.items() if k != "hooks"
    }
    state = after_toml["hooks"]["state"]
    assert (
        state["ponytail@ponytail:hooks/claude-codex-hooks.json:subagent_start:0:0"]["enabled"]
        is False
    )
    assert not any(k.startswith("stranger@ponytail:") for k in state)
    assert codex_plugin_hooks.check(live.home).status == "ok"
    assert codex_plugin_sync.approve_known(live.home, use_cache=True) == []


def _assert_managed_account_drift_and_sync(
    home: Path, codex_home: Path, orca_data: Path, stale: bytes
) -> None:
    managed = orca_data / "codex-accounts/acct-1/home"
    managed.mkdir(parents=True)
    (managed / "plugins").symlink_to(codex_home / "plugins", target_is_directory=True)
    (managed / "config.toml").write_bytes(stale)
    before = _snapshot(managed)
    problem = codex_plugin_hooks.check(home)
    assert problem.status == "problem" and str(managed) in problem.evidence
    assert f"CODEX_HOME={managed} codex" in problem.fix and _snapshot(managed) == before
    repaired = codex_plugin_sync.approve_known(home, use_cache=True)
    assert len(repaired) == 1 and str(managed) in repaired[0]
    assert codex_plugin_hooks.check(home).status == "ok"


@pytest.mark.xdist_group("native-standin")
def test_codex_plugin_hook_lifecycle_doctor_and_silent_sync(tmp_path, monkeypatch):
    """Real Codex proof: ponytail v5.3.3 approved + Slopmeister setup runs cleanly, v5.4.0 update
    with new event reproduces failure, doctor detects read-only, approve_known updates ponytail +
    new event via config/batchWrite while keeping stranger untrusted, turned-off hook off, and
    other config keys unchanged, and managed Orca accounts sync cleanly."""
    env_cfg, mp_root, orca_data = _prepare_live_env(tmp_path, monkeypatch)
    cfg_path = env_cfg.codex_home / "config.toml"
    server = capture_server(tmp_path / "ev", "plugin-hooks", [])
    live = CodexEnv(env_cfg.home, env_cfg.codex_home, env_cfg.ws, env_cfg.tmp, server.server_port)
    try:
        initial_hooks, _ = _run_app_server(live, turns=0)
        _approve_initial_ponytail(cfg_path, initial_hooks)
        codex_hooks.install(live.home, tmp_path / "backups")
        codex_config.install(live.home, tmp_path / "backups")
        trust(TrustRequest(mode="write", path=cfg_path, workspace=str(live.ws)), "codex")

        before = _snapshot(live.codex_home)
        assert codex_plugin_hooks.check(live.home).status == "ok"
        assert _snapshot(live.codex_home) == before
        _assert_clean_turns(live, 3)

        stale_bytes = cfg_path.read_bytes()
        _assert_update_reproduces_and_doctor_names_args(live, mp_root)
        _assert_auto_approval_respects_boundaries(live, cfg_path)
        _assert_clean_turns(live, 3)
        _assert_managed_account_drift_and_sync(live.home, live.codex_home, orca_data, stale_bytes)
    finally:
        server.shutdown()
        server.server_close()
