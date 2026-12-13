"""Doctor answers that need no scratch home. Each names the bug that escapes without it."""

from pathlib import Path

import pytest

from slopmeister import paths
from slopmeister.workstation import doctor, host
from tests.support.fakes import fake_binary, path_with


@pytest.mark.parametrize("tool", ["gh", "glab"])
def test_hanging_probe_is_unknown_not_a_hang(tmp_path, monkeypatch, tool):
    """Bug: one stuck launchctl, gh or glab call stalls the whole report or reads as ok."""
    fake_binary(tmp_path, tool, "sleep 5")
    monkeypatch.setenv("PATH", path_with(tmp_path))
    monkeypatch.setattr(host, "TIMEOUT", 0.2)
    found = doctor.cli_login(tool)
    assert found.status == "unknown"
    assert "timed out" in found.evidence


@pytest.mark.parametrize("reply", ["not json", '{"other": true}'])
def test_unreadable_claude_login_is_unknown(tmp_path, monkeypatch, reply):
    """Bug: an unexpected auth reply reads as logged in, or as logged out when it is not."""
    fake_binary(tmp_path, "claude", f"printf '%s\\n' '{reply}'")
    monkeypatch.setenv("PATH", path_with(tmp_path))
    assert doctor.claude_login().status == "unknown"


@pytest.mark.parametrize(
    ("code", "logged_in", "expected"),
    [(1, "true", "unknown"), (1, "false", "problem"), (0, "true", "ok")],
)
def test_claude_login_needs_a_clean_exit_to_be_ok(tmp_path, monkeypatch, code, logged_in, expected):
    """Bug: a failed claude auth status that still printed loggedIn=true read as logged in."""
    fake_binary(tmp_path, "claude", f"printf '{{\"loggedIn\": {logged_in}}}\\n'; exit {code}")
    monkeypatch.setenv("PATH", path_with(tmp_path))
    assert doctor.claude_login().status == expected


def test_claude_login_checks_the_account_selected_in_orca(tmp_path, monkeypatch):
    """Bug: outside Orca the doctor checks and signs in the system login, not the selected one."""
    account = tmp_path / "account"
    account.mkdir()
    selection = paths.claude_selection(Path.home())
    selection.parent.mkdir(parents=True)
    selection.write_text(f"{account}\n")
    fake_binary(
        tmp_path, "claude", 'echo "{\\"loggedIn\\": $([ "$CLAUDE_CONFIG_DIR" ] && echo false)}"'
    )
    monkeypatch.setenv("PATH", path_with(tmp_path))
    found = doctor.claude_login()
    assert found.status == "problem" and "Claude sign-in Quick Command" in found.fix
    selection.write_text(f"{tmp_path / 'gone'}\n")
    found = doctor.claude_login()
    assert found.status == "problem" and "not an existing directory" in found.evidence


def test_missing_login_tool_is_unknown_not_a_second_problem(tmp_path, monkeypatch):
    """Bug: a missing gh or glab is blamed twice, once as a tool and once as a login."""
    monkeypatch.setenv("PATH", str(tmp_path))
    assert doctor.cli_login("gh").status == "unknown"
    assert doctor.cli_login("glab").status == "optional"
    assert doctor.claude_login().status == "unknown"


def test_glab_is_logged_in_when_one_host_is_despite_the_unused_default_host(tmp_path, monkeypatch):
    """Bug: glab fails the unused gitlab.com entry and exits 1, so a working login reads broken."""
    fake_binary(tmp_path, "glab", "echo 'x gitlab.com: 401'; echo 'Logged in to h as u'; exit 1")
    monkeypatch.setenv("PATH", path_with(tmp_path))
    found = doctor.cli_login("glab")
    assert found.status == "ok"
    assert found.evidence == "glab auth status exited 1, one host is logged in"
    fake_binary(tmp_path, "gh", "echo 'Logged in to h as u'; exit 1")
    assert doctor.cli_login("gh").status == "problem"


def test_agy_and_tailscale_login_probes_run_read_only_and_hide_output(tmp_path, monkeypatch):
    fake_binary(tmp_path, "agy", "echo 'secret-account@example.invalid'; exit 0")
    fake_binary(
        tmp_path,
        "tailscale",
        'printf \'{"BackendState":"Running","Self":{"DNSName":"secret.ts.net"}}\\n\'',
    )
    monkeypatch.setenv("PATH", path_with(tmp_path))
    agy_found = doctor.agy_login()
    assert agy_found.status == "ok" and "secret-account" not in agy_found.evidence
    ts_found = doctor.tailscale_login()
    assert ts_found.status == "ok" and ts_found.evidence == "BackendState=Running"
    assert "secret.ts.net" not in ts_found.evidence
