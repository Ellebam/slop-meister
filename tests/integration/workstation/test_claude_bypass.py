"""Home policy after a user opts in during bot setup."""

import json

import pytest

from tests.support.workstation import machine, workstation


@pytest.mark.parametrize("bypass", [True, False])
@pytest.mark.parametrize("skip", [True, False])
def test_install_respects_only_the_complete_permission_choice(tmp_path, bypass, skip):
    """Bug: reinstall undoes a deliberate opt-out or silently accepts a damaged policy."""
    home, bin_dir = machine(tmp_path)
    path = home / ".claude/settings.json"
    assert workstation(home, bin_dir, "install", "--all").returncode == 0
    data = json.loads(path.read_text())
    assert "defaultMode" not in data["permissions"]
    assert "skipDangerousModePermissionPrompt" not in data
    data["permissions"]["defaultMode"] = "bypassPermissions" if bypass else "auto"
    data["skipDangerousModePermissionPrompt"] = skip
    rules = data["autoMode"]["soft_deny"]
    rules.remove("$defaults")
    rules.append("personal rule")
    path.write_text(json.dumps(data))
    result = workstation(home, bin_dir, "doctor")
    report = next(row for row in json.loads(result.stdout) if row["name"] == "home-install")
    assert (".claude/settings.json" in report["evidence"]) is not (bypass and skip)
    result = workstation(home, bin_dir, "install", ".claude/settings.json")
    assert result.returncode == 0, result.stderr
    current = json.loads(path.read_text())
    if not (bypass and skip):
        current["autoMode"]["soft_deny"].remove("$defaults")
    assert current == data
