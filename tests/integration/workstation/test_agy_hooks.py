"""The home install adds the agy guard hook to agy's global hooks file and keeps Orca's hook."""

import json

import pytest

from tests.support.workstation import machine, workstation

NAME = ".gemini/config/hooks.json"
ORCA = {
    "PreToolUse": [{"matcher": "*", "hooks": [{"type": "command", "command": ": orca; true"}]}],
    "Stop": [{"type": "command", "command": ": orca; true"}],
}
GUARD = {
    "PreToolUse": [
        {
            "matcher": "run_command",
            "hooks": [
                {
                    "type": "command",
                    "command": "~/.local/bin/slopmeister-prompt agy-guard",
                    "timeout": 10,
                }
            ],
        }
    ]
}


def hooks_file(home, document):
    path = home / NAME
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(document if isinstance(document, str) else json.dumps(document))
    return path


def test_the_guard_joins_orca_and_a_repeat_changes_nothing(tmp_path):
    """Bug: the install dropped Orca's status hook or left agy without a deny check."""
    home, bin_dir = machine(tmp_path)
    path = hooks_file(home, {"orca-status": ORCA, "slopmeister-guard": {"enabled": False}})
    before = path.read_bytes()
    assert f"differs: {NAME} `slopmeister-guard`" in workstation(home, bin_dir, "diff").stdout
    assert workstation(home, bin_dir, "install", NAME).returncode == 0
    assert json.loads(path.read_text()) == {"orca-status": ORCA, "slopmeister-guard": GUARD}
    assert path.stat().st_mode & 0o777 == 0o600
    backups = list((home / ".slopmeister-backup").glob(f"*/{NAME}"))
    assert [saved.read_bytes() for saved in backups] == [before]
    installed = path.read_bytes()
    assert f"unchanged: {NAME}" in workstation(home, bin_dir, "diff").stdout
    assert workstation(home, bin_dir, "install", NAME).returncode == 0
    assert path.read_bytes() == installed


def test_a_missing_file_gets_only_the_guard(tmp_path):
    home, bin_dir = machine(tmp_path)
    assert workstation(home, bin_dir, "install", NAME).returncode == 0
    assert json.loads((home / NAME).read_text()) == {"slopmeister-guard": GUARD}


@pytest.mark.parametrize("broken", ["invalid", "shape", "group", "link"])
def test_an_unusable_hooks_file_stops_the_install_before_any_write(tmp_path, broken):
    """Bug: a bad agy hooks file was overwritten and lost Orca's hook."""
    home, bin_dir = machine(tmp_path)
    if broken == "link":
        target = hooks_file(tmp_path, {})
        (home / NAME).parent.mkdir(parents=True)
        (home / NAME).symlink_to(target)
    else:
        documents = {"invalid": "{ not json", "shape": "[]", "group": {"orca-status": []}}
        hooks_file(home, documents[broken])
    problem = "unsafe symlink" if broken == "link" else "unreadable"
    assert f"{problem}: {NAME}" in workstation(home, bin_dir, "diff").stdout
    result = workstation(home, bin_dir, "install", "--all")
    refusal = "unsafe symlink" if broken == "link" else "nothing written"
    assert result.returncode != 0 and refusal in result.stderr
    assert not (home / ".local/bin/slopmeister-prompt").exists()


def test_a_launcher_without_its_execute_bit_drifts_and_the_install_repairs_it(tmp_path):
    """Bug: agy let a call through a guard launcher that could not run, and a repeat kept it."""
    home, bin_dir = machine(tmp_path)
    launcher = ".local/bin/slopmeister-prompt"
    assert workstation(home, bin_dir, "install", launcher).returncode == 0
    (home / launcher).chmod(0o644)
    diff = workstation(home, bin_dir, "diff").stdout
    assert f"--- {launcher} ---\n  differs: the execute bit is missing" in diff
    assert workstation(home, bin_dir, "install", launcher).returncode == 0
    assert (home / launcher).stat().st_mode & 0o777 == 0o755
