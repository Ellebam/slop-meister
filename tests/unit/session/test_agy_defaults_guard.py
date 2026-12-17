"""The agy guard refuses host-side macOS global defaults writes while allowing simctl and reads."""

import json

import pytest

from slopmeister.paths import ROOT
from slopmeister.session import agy_guard

RENDERED = json.loads((ROOT / "dist/agy/settings.json").read_bytes())


def event(line: str) -> dict:
    return {"toolCall": {"name": "run_command", "args": {"CommandLine": line}}, "stepIdx": 1}


@pytest.fixture
def home(tmp_path):
    settings = tmp_path / agy_guard.SETTINGS
    settings.parent.mkdir(parents=True)
    settings.write_text(json.dumps(RENDERED))
    return tmp_path


@pytest.mark.parametrize(
    "line",
    [
        "defaults write -g AppleLanguages -array de",
        "defaults write -globalDomain AppleLanguages -array de",
        "defaults write NSGlobalDomain AppleLanguages -array de",
        'defaults write "/sim/Preferences/.GlobalPreferences" AppleLanguages -array de',
        "defaults write /sim/.GlobalPreferences.plist AppleLanguages -array de",
        "defaults delete -g AppleLanguages",
        "defaults delete /sim/.GlobalPreferences.plist AppleLanguages",
        "defaults -currentHost write -g AppleLanguages -array de",
        "/usr/bin/defaults write -g AppleLanguages -array de",
        "sh -c 'defaults write -g AppleLanguages -array de'",
    ],
)
def test_host_global_defaults_writes_are_refused_with_simctl_hint(home, line):
    """Bug: agy allowed or gave no simctl replacement for host-side global defaults writes."""
    answer = agy_guard.decision(event(line), str(home))
    assert answer["decision"] == "deny"
    assert "xcrun simctl spawn <udid> defaults write -g" in answer["reason"]


@pytest.mark.parametrize(
    "line",
    [
        "xcrun simctl spawn 1234 defaults write -g AppleLanguages -array de",
        "xcrun simctl spawn booted defaults delete -g AppleLanguages",
        "defaults read -g AppleLanguages",
        "defaults read /sim/.GlobalPreferences AppleLanguages",
        "defaults write com.example.app Locale de",
    ],
)
def test_simctl_defaults_and_reads_stay_allowed(home, line):
    assert agy_guard.decision(event(line), str(home)) == {"decision": "allow"}


def test_non_defaults_deny_rule_still_reports_matched_rule(home):
    answer = agy_guard.decision(event("gh auth token"), str(home))
    assert answer["decision"] == "deny" and "command(gh auth token)" in answer["reason"]


def test_opencode_defaults_guarded_covers_direct_absolute_and_shell_forms():
    from slopmeister.opencode.launch import _defaults_guarded

    assert _defaults_guarded({}) == {}
    assert _defaults_guarded({"defaults write": "ask", "gh auth": "deny"}) == {}
    rules = _defaults_guarded({"defaults write -g": "deny"})
    assert len(rules) == 126
    assert all(value == "deny" for value in rules.values())
    for key in (
        "defaults *write -g",
        "defaults *write -g *",
        "defaults *write ?-g?",
        "defaults *write ?-g? *",
        "defaults *write -globalDomain*",
        "defaults *write ?-globalDomain?*",
        "defaults *write NSGlobalDomain*",
        "defaults *write ?NSGlobalDomain?*",
        "defaults *write *.GlobalPreferences*",
        "defaults *delete -g",
        "/usr/bin/defaults *write -g *",
        "env *defaults *write -g *",
        "*=* *defaults *write -g *",
        "/usr/bin/defaults *delete *.GlobalPreferences*",
        "*sh -c ?defaults *write -g?",
        "*sh -c ?defaults *write -g *",
        "*sh -c ?env *defaults *write -g *",
        "*sh -c ?/usr/bin/defaults *delete *.GlobalPreferences*",
    ):
        assert rules[key] == "deny", key
