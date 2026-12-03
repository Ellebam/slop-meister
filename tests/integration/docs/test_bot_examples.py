"""The bot templates a new user copies into Orca parse and keep the shared rules."""

import json
from pathlib import Path
import re

from slopmeister.render.settings import helper_rules

ROOT = Path(__file__).resolve().parents[3]
BOTS = ROOT / "examples/bots"
PLACEHOLDERS = {"<orca>", "<slopmeister-checkout>"}


def test_bot_settings_parse_and_deny_what_the_home_settings_deny():
    """Bug: a copied bot settings file fails to load, or denies less than the home install."""
    example = json.loads((BOTS / "settings.example.json").read_text())
    home = json.loads((ROOT / "dist/claude/settings.json").read_text())
    assert example["permissions"]["deny"] == home["permissions"]["deny"]
    assert set(re.findall(r"<[^>]+>", json.dumps(example))) == PLACEHOLDERS


def test_bot_settings_ask_before_a_helper_force_or_abandon():
    """Bug: a copied bot allows the session helpers without the dispatcher's asks, so it confirms
    forced removal, teardown or abandonment of tracked work itself."""
    example = json.loads((BOTS / "settings.example.json").read_text())["permissions"]
    allow, ask = helper_rules("<slopmeister-checkout>")
    helpers = [rule for rule in example["allow"] if rule in allow]
    assert len(helpers) == 4
    expected = [form for form in ask if any(form.startswith(rule[:-2]) for rule in helpers)]
    assert example["ask"] == expected


def test_bot_settings_preapprove_no_1password_command():
    """Bug: a copied bot pre-approved `op run`, but an Orca bot lacks the launcher marker that
    selects the tiered 1Password route, so it used the plain CLI without tier-two approval."""
    allow = json.loads((BOTS / "settings.example.json").read_text())["permissions"]["allow"]
    assert not [rule for rule in allow if rule.startswith("Bash(op ")]


def test_dispatcher_template_keeps_the_fixed_relay_name():
    """Bug: a renamed dispatcher bot loses the relay trust that workers give `bot:Dispatcher`."""
    assert "This bot's address is `bot:Dispatcher`" in (BOTS / "dispatcher.md").read_text()
    assert "bot:Dispatcher" in (BOTS / "manager.md").read_text()
