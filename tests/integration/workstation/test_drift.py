"""The drift gate fails on installed or delivered drift and nothing else, nothing live touched."""

import json

import pytest

from slopmeister.errors import SlopmeisterError
from slopmeister.workstation import drift, manifest, orca, rules
from tests.integration.install.installer_helpers import prepared, state
from tests.integration.launch.helpers import snapshot
from tests.support.orca_runtime import profile
from tests.support.repos import git, scratch_repo
from tests.support.workstation import ORCA_STORE, machine, workstation

HELPER = ".claude/skills/deliver/scripts/deliver.py"
PREPARED_ENV = (
    "HOME",
    "XDG_STATE_HOME",
    "GIT_CONFIG_GLOBAL",
    "GIT_CONFIG_NOSYSTEM",
    "PLOT_DECLARATIONS",
)


def _installed_home(tmp_path, monkeypatch):
    # The install below runs the Mac branch, so the drift read in this process must too.
    monkeypatch.setenv("SLOPMEISTER_PLATFORM", "darwin")
    home, bin_dir = machine(tmp_path)
    (home / manifest.VAULT_REPOSITORY).mkdir(parents=True)
    assert workstation(home, bin_dir, "install", "--all").returncode == 0
    return home


def _prepared(tmp_path, monkeypatch):
    installed = prepared(tmp_path)
    for key in PREPARED_ENV:
        monkeypatch.setenv(key, installed.env[key])
    monkeypatch.setattr(drift, "ROOT", installed.workspace)
    monkeypatch.setattr(drift, "PLOT", "example-app")
    monkeypatch.setattr(drift.state, "items", lambda home: [])
    return installed


def test_main_checkout_with_review_results_and_no_state_passes(tmp_path, monkeypatch, capsys):
    """Escaping bug: review results in the shared config folder read as a broken launch."""
    home = _installed_home(tmp_path, monkeypatch)
    checkout = scratch_repo(tmp_path / "checkout")
    (checkout / ".git/slopmeister-config/reviews").mkdir(parents=True)
    monkeypatch.setattr(drift, "ROOT", checkout)
    assert drift.drift(home) == 0
    output = capsys.readouterr().out
    assert "invalid Slopmeister configuration state" not in output
    assert "Drifted or missing: 0" in output

    monkeypatch.setenv("GIT_DIR", "/dev/null")
    with pytest.raises(SlopmeisterError, match="git drift inspection failed"):
        drift.drift(home)
    assert "Drifted or missing:" not in capsys.readouterr().out


def test_drifted_home_file_fails_and_names_it(tmp_path, monkeypatch, capsys):
    """Escaping bug: the prune drops the one check the gate exists for."""
    home = _installed_home(tmp_path, monkeypatch)
    monkeypatch.setattr(drift, "ROOT", scratch_repo(tmp_path / "checkout"))
    (home / ".codex/AGENTS.md").write_text("stale line\n")
    assert drift.drift(home) == 1
    assert "drifted: ~/.codex/AGENTS.md" in capsys.readouterr().out


def test_linked_home_drift_is_a_notice_but_doctor_stays_strict(tmp_path, monkeypatch, capsys):
    from slopmeister.workstation import doctor

    home = _installed_home(tmp_path, monkeypatch)
    checkout = scratch_repo(tmp_path / "checkout")
    workspace = tmp_path / "workspace"
    git(checkout, "worktree", "add", "-q", "-b", "task", str(workspace))
    monkeypatch.setattr(drift, "ROOT", workspace)
    (home / ".codex/AGENTS.md").write_text("stale line\n")
    assert drift.drift(home) == 0
    output = capsys.readouterr().out
    assert "Notice:" in output and "~/.codex/AGENTS.md" in output
    assert doctor._home_install(home, doctor.host.home_setup(home)[2]).status == "problem"
    monkeypatch.setattr(drift, "ROOT", checkout)
    assert drift.drift(home) == 1
    assert doctor._home_install(home, doctor.host.home_setup(home)[2]).status == "problem"


def _agy_break(path, breakage):
    data = json.loads(path.read_text())
    if breakage == "rule_absent":
        data["permissions"]["deny"].remove("command(gh auth token)")
    else:
        data["toolPermission"] = "request-review"
        data["permissions"]["allow"].append("command(private-approval)")
    path.write_text(json.dumps(data))


def _break(path, name, breakage):
    if breakage == "missing":
        path.unlink()
    elif name == rules.CLAUDE_LIVE:
        data = json.loads(path.read_text())
        denied = data["permissions"]["deny"].pop()
        data["permissions"]["allow"] = (
            [denied, "Bash(private-approval *)"] if breakage == "decision_differs" else []
        )
        path.write_text(json.dumps(data))
    elif name == rules.AGY_LIVE:
        _agy_break(path, breakage)
    else:
        lines = path.read_text().splitlines(keepends=True)
        index = next(i for i, line in enumerate(lines) if 'decision="forbidden"' in line)
        lines[index] = (
            "" if breakage == "rule_absent" else lines[index].replace('"forbidden"', '"allow"')
        )
        path.write_text("".join(lines))


@pytest.mark.parametrize("name", rules.NAMES)
@pytest.mark.parametrize("breakage", ["missing", "rule_absent", "decision_differs"])
def test_template_rules_fail_in_main_and_notice_in_linked(
    tmp_path, monkeypatch, capsys, name, breakage
):
    home = _installed_home(tmp_path, monkeypatch)
    checkout = scratch_repo(tmp_path / "checkout")
    workspace = tmp_path / "workspace"
    git(checkout, "worktree", "add", "-q", "-b", "task", str(workspace))
    _break(home / name, name, breakage)
    monkeypatch.setattr(drift, "ROOT", workspace)
    assert drift.drift(home) == 0
    linked = capsys.readouterr().out
    assert "Notice:" in linked and f"~/{name}" in linked
    monkeypatch.setattr(drift, "ROOT", checkout)
    assert drift.drift(home) == 1
    main = capsys.readouterr().out
    assert f"~/{name}" in main and "private-approval" not in linked + main


def test_saved_codex_approval_does_not_drift_central_policy(tmp_path, monkeypatch, capsys):
    home = _installed_home(tmp_path, monkeypatch)
    monkeypatch.setattr(drift, "ROOT", scratch_repo(tmp_path / "checkout"))
    saved = home / ".codex/rules/default.rules"
    saved.write_text('prefix_rule(pattern=["private-approval"], decision="allow")\n')
    assert drift.drift(home) == 0
    assert "private-approval" not in capsys.readouterr().out


def test_orca_ui_edit_of_managed_key_fails_drift_without_printing_app_state(
    tmp_path, monkeypatch, capsys
):
    """Bug: changing a managed setting in Orca's UI passed the workstation gate."""
    home = _installed_home(tmp_path, monkeypatch)
    monkeypatch.setattr(drift, "ROOT", scratch_repo(tmp_path / "checkout"))
    profile(home, {**orca._wanted(), "telemetry": {"optedIn": True}, "private": "do-not-print"})
    assert drift.drift(home) == 1
    output = capsys.readouterr().out
    assert f"drifted: ~/{ORCA_STORE}" in output
    assert "do-not-print" not in output


def test_prepared_worktree_with_changed_delivery_fails(tmp_path, monkeypatch, capsys):
    """Escaping bug: detection by the state file skips a real launcher worktree."""
    installed = _prepared(tmp_path, monkeypatch)
    assert drift.drift(tmp_path) == 0
    monkeypatch.setattr(
        drift.state,
        "items",
        lambda home: [type("Difference", (), {"status": "differs", "name": ".codex/AGENTS.md"})()],
    )
    helper = installed.workspace / HELPER
    # The deliver entry is delivered read-only, the drift check must still see an owner's change.
    helper.parent.chmod(0o755)
    helper.chmod(0o644)
    helper.write_bytes(helper.read_bytes() + b"\nchanged helper\n")
    # A delivered-root file name can carry a terminal escape that would forge the report.
    (helper.parent / "forged\x1b[2Kname").write_text("")
    assert drift.drift(tmp_path) == 1
    error = capsys.readouterr().err
    assert "saved session configuration" in error
    assert HELPER in error
    assert "forged\\u001b[2Kname" in error and "\x1b" not in error


def test_prepared_worktree_with_unreadable_state_fails(tmp_path, monkeypatch, capsys):
    """Escaping bug: a corrupt saved state passes the gate instead of failing it."""
    installed = _prepared(tmp_path, monkeypatch)
    path, _ = state(installed.workspace)
    path.write_text(json.dumps({"no": "grants"}))
    assert drift.drift(tmp_path) == 1
    assert "invalid Slopmeister configuration state" in capsys.readouterr().out


def test_prepared_worktree_with_a_directory_for_state_fails(tmp_path, monkeypatch, capsys):
    """Escaping bug: something other than a file at the saved state path skips the replay."""
    installed = _prepared(tmp_path, monkeypatch)
    path, _ = state(installed.workspace)
    path.unlink()
    path.mkdir()
    assert drift.drift(tmp_path) == 1
    assert "invalid Slopmeister configuration state" in capsys.readouterr().out


def test_prepared_worktree_with_a_git_written_link_fails_and_stays_unrepaired(
    tmp_path, monkeypatch, capsys
):
    """Bug: the read-only drift report put the delivered copy back over a Git-written link."""
    installed = _prepared(tmp_path, monkeypatch)
    relative = ".agents/skills/sow/SKILL.md"
    (installed.repo / "shared").mkdir()
    (installed.repo / "shared/sow.md").write_text("repository sow\n")
    (installed.repo / relative).parent.mkdir(parents=True)
    (installed.repo / relative).symlink_to("../../../shared/sow.md")
    git(installed.repo, "add", "-f", ".")
    git(installed.repo, "commit", "-qm", "Track a skill link")
    git(
        installed.workspace,
        "merge",
        "-q",
        "--no-edit",
        git(installed.repo, "branch", "--show-current").strip(),
    )
    assert (installed.workspace / relative).is_symlink()
    before = snapshot(tmp_path), git(installed.workspace, "ls-files", "-v", "--", relative)
    assert drift.drift(tmp_path) == 1
    assert "symlinked configuration path" in capsys.readouterr().err
    assert (
        snapshot(tmp_path),
        git(installed.workspace, "ls-files", "-v", "--", relative),
    ) == before
