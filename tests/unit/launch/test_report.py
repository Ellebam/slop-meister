"""The reported resume command must recover the same standalone Codex session."""

import json
from pathlib import Path
import shlex
import subprocess
import tomllib

import pytest

from slopmeister.launch import report, workspace
from slopmeister.launch.model import Delivery, Launch, shq
from slopmeister.opencode import launch as opencode


@pytest.mark.parametrize("service_actions", [False, True])
def test_resume_pins_home_and_auto_review(monkeypatch, tmp_path, capsys, service_actions):
    """Bug: resume loses the launcher's reviewer or selected native writer approvals."""
    monkeypatch.setenv("HOME", str(tmp_path / "home"))
    monkeypatch.setenv("CODEX_HOME", str(tmp_path / "codex"))
    monkeypatch.setattr(report.kickoff, "receipt", lambda _: "receipt")
    monkeypatch.setattr(report, "_thread_name", lambda *_: "recorded")
    launch = Launch("example-client", "example-client-worker", "repo", tool="codex")
    launch.wt = tmp_path / "worker"
    if service_actions:
        config = launch.wt / ".codex/config.toml"
        config.parent.mkdir(parents=True)
        config.write_text(
            '[mcp_servers.jira_write.tools.run]\napproval_mode="prompt"\n'
            '[mcp_servers.confluence_write.tools.run]\napproval_mode="prompt"\n'
        )
    thread = "11111111-1111-4111-8111-111111111111"
    report.delivered(launch, Delivery(42, session=thread))
    resume = next(line for line in capsys.readouterr().out.splitlines() if "  resume: " in line)
    assert (
        f"resume: cd '{launch.wt}' && env " in resume
        and f" CODEX_HOME='{tmp_path / 'codex'}' '{launch.codex_bin}' resume" in resume
    )
    assert f"'{Path.home() / '.local/bin/codex'}' resume '{thread}' --no-daemon" in resume
    assert 'approval_policy="on-request"' in resume
    assert 'approvals_reviewer="auto_review"' in resume
    assert 'approvals_reviewer="user"' not in resume
    assert "project_root_markers=" in resume
    assert "--remote" not in resume
    pins = [word for word in shlex.split(resume) if word.startswith("mcp_servers.")]
    assert len(pins) == (2 if service_actions else 0)
    for pin in pins:
        server = next(iter(tomllib.loads(pin)["mcp_servers"].values()))
        assert server["tools"]["run"]["approval_mode"] == "prompt"


def test_manual_reviewer_resume_keeps_manual_choice(monkeypatch, tmp_path, capsys):
    """Bug: resuming a human-review worker silently restores automatic approval."""
    monkeypatch.setenv("HOME", str(tmp_path / "home"))
    monkeypatch.setattr(report.kickoff, "receipt", lambda _: "receipt")
    monkeypatch.setattr(report, "_thread_name", lambda *_: "recorded")
    launch = Launch("example-client", "example-client-worker", "repo", tool="codex")
    launch.wt = tmp_path / "worker"
    launch.extra = ["-c", 'approvals_reviewer="user"']

    report.delivered(launch, Delivery(42, session="11111111-1111-4111-8111-111111111111"))

    resume = next(line for line in capsys.readouterr().out.splitlines() if "  resume: " in line)
    assert resume.index('approvals_reviewer="auto_review"') < resume.index(
        'approvals_reviewer="user"'
    )


@pytest.mark.parametrize("tool", ["codex", "opencode"])
@pytest.mark.parametrize("granted", [True, False])
def test_resume_keeps_the_vault_this_launch_granted(monkeypatch, tmp_path, capsys, granted, tool):
    """Bug: a resumed worker takes its vault or OpenCode settings from the resuming shell, follows
    a switched link, or cannot enter a workspace path with a space."""
    monkeypatch.setenv("HOME", str(tmp_path / "home"))
    monkeypatch.delenv("CODEX_HOME", raising=False)
    selected = tmp_path / "selected"
    selected.mkdir()
    link = tmp_path / "link"
    link.symlink_to(selected)
    if granted:
        monkeypatch.setenv("SLOPMEISTER_VAULT", str(link))
    else:
        monkeypatch.delenv("SLOPMEISTER_VAULT", raising=False)
    launch = Launch("example-client", "example-client-worker", "repo", tool=tool)
    launch.wt = tmp_path / "work space"
    launch.wt.mkdir()
    workspace.grants(launch)
    link.unlink()
    link.symlink_to(tmp_path)
    found = _resumed_environment(monkeypatch, capsys, launch, tmp_path / "other")
    assert found.get("SLOPMEISTER_VAULT") == (str(selected.resolve()) if granted else None)
    if tool == "opencode":
        config = json.loads(found["OPENCODE_CONFIG_CONTENT"])
        assert config["permission"]["bash"]["op read *"] == "deny"
        grants = config["permission"]["external_directory"]
        assert (f"{selected.resolve()}/*" in grants) == granted
        assert config["instructions"] == [str(tmp_path / "home/.codex/AGENTS.md")]


def _resumed_environment(monkeypatch, capsys, launch: Launch, other: Path) -> dict[str, str]:
    """Run the printed resume line with `env` in place of the client, from a shell with another
    vault."""
    line = _resume(monkeypatch, capsys, launch)
    client = (
        f"'{launch.codex_bin}' resume"
        if launch.tool == "codex"
        else f"{shq(launch.opencode_bin)} -s"
    )
    probe = line.replace(client, "env #")
    assert probe != line
    shell = {"PATH": "/usr/bin:/bin", "SLOPMEISTER_VAULT": str(other)}
    result = subprocess.run(["sh", "-c", probe], capture_output=True, text=True, env=shell)
    assert result.returncode == 0, result.stderr
    return dict(row.split("=", 1) for row in result.stdout.splitlines() if "=" in row)


def _resume(monkeypatch, capsys, launch: Launch) -> str:
    monkeypatch.setattr(report.kickoff, "receipt", lambda _: "receipt")
    monkeypatch.setattr(report, "_thread_name", lambda *_: "recorded")
    report.delivered(launch, Delivery(42, session="11111111-1111-4111-8111-111111111111"))
    printed = capsys.readouterr().out.splitlines()
    return next(line for line in printed if "  resume: " in line).split("resume: ", 1)[1]


@pytest.mark.parametrize("codex_home", ["store", "absolute"])
def test_opencode_resume_names_the_installed_global_rules(monkeypatch, tmp_path, codex_home):
    """Bug: a relative or relocated CODEX_HOME points OpenCode at missing or stale global rules,
    which home install never updates."""
    monkeypatch.setenv("HOME", str(tmp_path / "home"))
    monkeypatch.chdir(tmp_path)
    store = tmp_path / "store"
    store.mkdir()
    (store / "AGENTS.md").write_text("stale rules\n")
    monkeypatch.setenv("CODEX_HOME", "store" if codex_home == "store" else str(store))
    launch = Launch("example-client", "example-client-worker", "repo", tool="opencode")
    launch.wt = tmp_path / "worker"
    config = next(
        w for w in shlex.split(opencode.resume(launch, "ses_x")) if w.startswith("OPENCODE_CONFIG")
    )
    expected = tmp_path / "home/.codex/AGENTS.md"
    assert json.loads(config.split("=", 1)[1])["instructions"] == [str(expected)]
