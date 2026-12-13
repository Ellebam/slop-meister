"""Real-Codex native guard tests: disabled-hook relocation and git-marketplace read-only probe."""

from __future__ import annotations

import json
import os
from pathlib import Path
import shutil
import subprocess
import time
import tomllib

import pytest

from slopmeister.session import codex_plugin_hooks, codex_plugin_rpc, codex_plugin_sync

CODEX = Path.home() / ".local/bin/codex"
pytestmark = [
    pytest.mark.native,
    pytest.mark.skipif(not (CODEX.is_file() and shutil.which("node")), reason="codex/node absent"),
]


def _git(repo: Path, *args: str) -> None:
    env = {
        "PATH": os.environ["PATH"],
        "GIT_AUTHOR_NAME": "test",
        "GIT_AUTHOR_EMAIL": "t@example.invalid",
        "GIT_COMMITTER_NAME": "test",
        "GIT_COMMITTER_EMAIL": "t@example.invalid",
    }
    subprocess.run(["git", *args], cwd=repo, env=env, check=True, capture_output=True)


def _write_marketplace(
    mp_root: Path,
    version: str,
    *,
    hooks_file: str = "hooks/claude-codex-hooks.json",
    subagent_scripts: tuple[str, ...] = ("ponytail-subagent.js",),
) -> None:
    (mp_root / ".agents/plugins").mkdir(parents=True, exist_ok=True)
    (mp_root / ".agents/plugins/marketplace.json").write_text(
        json.dumps(
            {
                "name": "ponytail",
                "interface": {"displayName": "Ponytail"},
                "plugins": [
                    {
                        "name": "ponytail",
                        "source": {"source": "local", "path": "./plugins/ponytail"},
                        "policy": {"installation": "AVAILABLE", "authentication": "ON_INSTALL"},
                        "category": "Workflow",
                    }
                ],
            }
        )
    )
    plugin_root = mp_root / "plugins/ponytail"
    if plugin_root.exists():
        shutil.rmtree(plugin_root)
    (plugin_root / ".codex-plugin").mkdir(parents=True)
    (plugin_root / "hooks").mkdir(parents=True)
    (plugin_root / ".codex-plugin/plugin.json").write_text(
        json.dumps(
            {
                "name": "ponytail",
                "version": version,
                "description": "Ponytail guard test",
                "hooks": f"./{hooks_file}",
            }
        )
    )
    for name in ("ponytail-mode-tracker.js", "ponytail-subagent.js", "ponytail-subagent-extra.js"):
        (plugin_root / "hooks" / name).write_text(f"console.log('{name}:{version}');\n")
    subagents = [
        {"matcher": "*", "hooks": [{"type": "command", "command": f"node hooks/{script}"}]}
        for script in subagent_scripts
    ]
    (plugin_root / hooks_file).write_text(
        json.dumps(
            {
                "hooks": {
                    "UserPromptSubmit": [
                        {
                            "hooks": [
                                {
                                    "type": "command",
                                    "command": "node hooks/ponytail-mode-tracker.js",
                                }
                            ]
                        }
                    ],
                    "SubagentStart": subagents,
                }
            }
        )
    )


def _codex_cli(home: Path, ws: Path, *args: str) -> None:
    env = {
        "PATH": os.environ["PATH"],
        "HOME": str(home),
        "CODEX_HOME": str(home / ".codex"),
        "TMPDIR": str(home.parent / "tmp"),
    }
    subprocess.run([str(CODEX), *args], cwd=ws, env=env, check=True, capture_output=True)


def _setup_home(tmp_path: Path, monkeypatch) -> tuple[Path, Path, Path]:
    home, ws, tmp = tmp_path / "home", tmp_path / "ws", tmp_path / "tmp"
    for folder in (home / ".codex", home / ".local/bin", ws, tmp):
        folder.mkdir(parents=True)
    (home / ".local/bin/codex").symlink_to(CODEX)
    monkeypatch.setenv("HOME", str(home))
    monkeypatch.delenv("CODEX_HOME", raising=False)
    monkeypatch.setenv("ORCA_USER_DATA_PATH", str(tmp_path / "orca"))
    return home, ws, tmp


def _approve_and_disable_subagent(home: Path, *, disable_only_second: bool = False) -> None:
    cfg = home / ".codex/config.toml"
    listed = codex_plugin_hooks.extract_hooks(
        codex_plugin_hooks.query_hooks_list(CODEX, home, home / ".codex", cfg.read_bytes())
    )
    lines = []
    for hook in listed:
        if hook.get("pluginId") != "ponytail@ponytail":
            continue
        th, tch = hook["currentHash"].split("/")
        disable = (
            hook["key"].endswith(":subagent_start:1:0")
            if disable_only_second
            else hook["eventName"] == "subagentStart"
        )
        enabled = "false" if disable else "true"
        lines.append(
            f'\n[hooks.state."{hook["key"]}"]\nenabled = {enabled}\n'
            f'trusted_hash = "{th}"\ntrusted_content_hash = "{tch}"'
        )
    cfg.write_text(cfg.read_text() + "\n".join(lines) + "\n")


@pytest.mark.xdist_group("native-standin")
def test_disabled_hook_not_reapproved_after_index_shift_or_hooks_file_rename(tmp_path, monkeypatch):
    """Real Codex proof: turning off SubagentStart stays respected if an update shifts its index,
    renames the plugin hooks file, or swaps an approved 0:0 hook with a turned-off 1:0 hook."""
    home, ws, _ = _setup_home(tmp_path, monkeypatch)
    mp = tmp_path / "mp"
    _write_marketplace(
        mp, "5.3.3", subagent_scripts=("ponytail-subagent-extra.js", "ponytail-subagent.js")
    )
    _codex_cli(home, ws, "plugin", "marketplace", "add", str(mp))
    _codex_cli(home, ws, "plugin", "add", "ponytail@ponytail")
    _approve_and_disable_subagent(home, disable_only_second=True)

    # Swap 0:0 and 1:0 so the turned-off script now sits at 0:0 as "modified", then also test
    # index shift and hooks-file rename.
    for version, hooks_file, scripts in (
        (
            "5.4.0",
            "hooks/claude-codex-hooks.json",
            ("ponytail-subagent.js", "ponytail-subagent-extra.js"),
        ),
        (
            "5.4.1",
            "hooks/claude-codex-hooks.json",
            ("ponytail-subagent-extra.js", "ponytail-subagent-extra.js", "ponytail-subagent.js"),
        ),
        ("5.4.2", "hooks/codex.json", ("ponytail-subagent.js",)),
    ):
        _write_marketplace(mp, version, hooks_file=hooks_file, subagent_scripts=scripts)
        _codex_cli(home, ws, "plugin", "add", "ponytail@ponytail")
        lines = codex_plugin_sync.approve_known(home)
        assert len(lines) == 1 and "UserPromptSubmit" in lines[0]
        assert "SubagentStart" not in lines[0] and "ponytail-subagent.js" not in lines[0]
        state = tomllib.loads((home / ".codex/config.toml").read_text())["hooks"]["state"]
        assert (
            state["ponytail@ponytail:hooks/claude-codex-hooks.json:subagent_start:1:0"]["enabled"]
            is False
        )
        assert not any(
            ":subagent_start:2:0" in k or "codex.json:subagent_start:" in k for k in state
        )


@pytest.mark.xdist_group("native-standin")
def test_readonly_probe_blocks_git_marketplace_upgrade_in_live_cache(tmp_path, monkeypatch):
    """Real Codex proof: read-only doctor check never upgrades a git marketplace into live cache."""
    home, ws, _ = _setup_home(tmp_path, monkeypatch)
    repo = tmp_path / "git-mp"
    repo.mkdir()
    _git(repo, "init", "-b", "main")
    _write_marketplace(repo, "5.3.3")
    _git(repo, "add", ".")
    _git(repo, "commit", "-m", "v5.3.3")

    _codex_cli(home, ws, "plugin", "marketplace", "add", str(repo))
    _codex_cli(home, ws, "plugin", "add", "ponytail@ponytail")
    _approve_and_disable_subagent(home)
    cfg = home / ".codex/config.toml"
    cfg.write_text(
        cfg.read_text()
        .replace('source_type = "local"', 'source_type = "git"')
        .replace(f'source = "{repo}"', f'source = "file://{repo}"\nref = "main"')
    )

    _write_marketplace(repo, "5.4.0")
    _git(repo, "add", ".")
    _git(repo, "commit", "-m", "v5.4.0")

    cache_dir = home / ".codex/plugins/cache/ponytail/ponytail"
    assert sorted(p.name for p in cache_dir.iterdir()) == ["5.3.3"]

    # Delay probe teardown so background git marketplace refresh would run if unblocked.
    real_read = codex_plugin_rpc.read_rpc_replies

    def _delayed_read(*args, **kwargs):
        result = real_read(*args, **kwargs)
        time.sleep(2.0)
        return result

    monkeypatch.setattr(codex_plugin_rpc, "read_rpc_replies", _delayed_read)
    assert codex_plugin_hooks.check(home).status == "ok"
    assert sorted(p.name for p in cache_dir.iterdir()) == ["5.3.3"]
