"""A file Claude Code writes at runtime blocks shipping, or a configuration change goes unnamed."""

import hashlib
import json

import pytest

from slopmeister.install import check, preflight
from slopmeister.session import verify
from tests.support.trees import write

LOCK = ".claude/scheduled_tasks.lock"


def test_shipping_and_installer_check_the_same_configuration():
    assert verify.VERSION == check.VERSION
    assert verify.ROOTS == preflight.ROOTS
    assert verify.DIRECTORIES == preflight.DIRECTORIES


def test_shipping_and_installer_report_the_same_symlink(tmp_path):
    link = tmp_path / "redirect"
    link.symlink_to(tmp_path, target_is_directory=True)
    with pytest.raises(ValueError, match="symlink") as installer:
        preflight.safe_path(link / "config")
    with pytest.raises(ValueError) as shipping:
        verify.safe_path(link / "config")
    assert str(link) in str(installer.value)
    assert str(shipping.value) == str(installer.value)


@pytest.fixture
def workspace(tmp_path, monkeypatch):
    """A directory workspace that matches its saved record, with the verifier bound to it."""
    repo = tmp_path / "workspace"
    write(repo, ".claude/settings.json", "{}\n")
    write(repo, ".claude/skills/deliver/SKILL.md", "procedure\n")
    for name in verify.DIRECTORIES:
        (repo / name).mkdir(parents=True, exist_ok=True)
    helper = write(tmp_path, "state/config-install.py", "")
    state = {
        "version": verify.VERSION,
        "worktree": str(repo),
        "commit": "allow",
        "grants": [],
        "roots": list(verify.ROOTS),
        "allocation": None,
        "files": verify.snapshot(repo, list(verify.ROOTS)),
        "helper_sha256": hashlib.sha256(b"").hexdigest(),
        "directory": True,
    }
    write(tmp_path, "state/state.json", json.dumps(state))
    monkeypatch.setattr(verify, "entry", lambda: helper)
    return repo


def test_scheduler_lock_alone_still_verifies(workspace, capsys):
    """Bug: a session that scheduled a task cannot ship until the lock file is deleted by hand."""
    write(workspace, LOCK, '{"sessionId": "s", "pid": 1}\n')
    assert verify.main(["--verify-shipping"]) == 0, capsys.readouterr().err


@pytest.mark.parametrize("version", [2, verify.VERSION + 1])
def test_unsupported_version_refuses_shipping(workspace, tmp_path, capsys, version):
    saved = tmp_path / "state/state.json"
    state = json.loads(saved.read_text())
    state["version"] = version
    saved.write_text(json.dumps(state))

    assert verify.main(["--verify-shipping"]) == 1
    output = capsys.readouterr()
    assert "saved configuration identity or permission disagrees" in output.err
    assert output.out == ""


@pytest.mark.parametrize(
    "changed",
    [
        ".claude/settings.json",
        ".claude/skills/deliver/extra.md",
        ".claude/scheduled_tasks.json",
        LOCK + "-extra",
    ],
)
def test_changed_or_added_configuration_refuses_and_names_the_path(workspace, capsys, changed):
    """Bug: the lock exemption lets a configuration change ship, or the refusal names no path."""
    write(workspace, LOCK, "{}\n")
    write(workspace, changed, "tampered\n")
    assert verify.main(["--verify-shipping"]) == 1
    assert f'has changed or is incomplete: "{changed}";' in capsys.readouterr().err


def test_missing_file_with_a_null_saved_record_still_refuses(workspace, tmp_path, capsys):
    """Bug: a saved null compares equal to a missing file, so a deleted skill passes as verified."""
    skill = ".claude/skills/deliver/SKILL.md"
    saved = tmp_path / "state/state.json"
    state = json.loads(saved.read_text())
    state["files"][skill] = None
    saved.write_text(json.dumps(state))
    (workspace / skill).unlink()
    assert verify.main(["--verify-shipping"]) == 1
    assert f'has changed or is incomplete: "{skill}";' in capsys.readouterr().err


def test_git_verification_timeout_refuses(workspace, tmp_path, monkeypatch, capsys):
    saved = tmp_path / "state/state.json"
    state = json.loads(saved.read_text()) | {"directory": False, "baseline": "a" * 40}
    saved.write_text(json.dumps(state))

    def stalled(command, *, timeout, **kwargs):
        assert 0 < timeout <= 60
        raise verify.subprocess.TimeoutExpired(command, timeout)

    monkeypatch.setattr(verify.subprocess, "run", stalled)
    assert verify.main(["--verify-shipping"]) == 1
    assert "timed out" in capsys.readouterr().err
