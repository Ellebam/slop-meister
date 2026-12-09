"""A bot's option line names a task kind, and the launcher picks the model tier for it."""

import contextlib
import json
import os
from pathlib import Path
import tomllib

import pytest

from slopmeister import paths
from slopmeister.launch import arguments, command, target, tier
from slopmeister.launch.model import Launch, Stop

CLAUDE = {"default": "claude-opus-5-5", "light": "claude-sonnet-5-5"}
CODEX = {"default": "gpt-6.2-sol", "light": "gpt-6.1-terra"}


def _launch(monkeypatch, tmp_path, *options: str, allowed: bool = True) -> Launch:
    monkeypatch.setenv("PLOT_SESSION_STATE_DIR", str(tmp_path))
    launch = arguments.parse(["/r", "slopmeister", "slopmeister-1-x", *options])
    launch.light_allowed = allowed
    return launch


def _tail(launch: Launch) -> str:
    tier.apply(launch)
    command.select(launch)
    return command._tail(launch)


@pytest.mark.parametrize(
    ("kind", "wanted"),
    [
        ("planning", "default"),
        ("hard", "default"),
        ("review", "default"),
        ("testing", "default"),
        ("mechanical", "light"),
        ("routine", "light"),
        ("retrieval", "light"),
    ],
)
def test_kind_gives_its_default_tier_per_tool(monkeypatch, tmp_path, kind, wanted):
    """Bug: a routine launch runs on the default model, or hard work lands on the light one."""
    claude = _launch(monkeypatch, tmp_path, "--kind", kind)
    assert _tail(claude) == f" --model '{CLAUDE[wanted]}' '--effort' 'high'"
    assert claude.tier == wanted
    codex = _launch(monkeypatch, tmp_path, "--tool", "codex", "--kind", kind)
    assert _tail(codex) == f" --model '{CODEX[wanted]}' '-c' 'model_reasoning_effort=\"high\"'"


def test_launch_without_kind_or_tier_is_unchanged(monkeypatch, tmp_path):
    """Bug: the tier choice changes a launch that never asked for one."""
    launch = _launch(monkeypatch, tmp_path)
    assert _tail(launch) == " '--model' 'claude-opus-5-5' '--effort' 'high'"
    assert (launch.tier, launch.model_set) == ("", False)


def test_override_wins_over_the_kind_and_keeps_its_reason(monkeypatch, tmp_path):
    """Bug: the bot cannot move one launch off its default, or the reason is lost."""
    up = _launch(monkeypatch, tmp_path, "--kind", "routine", "--tier", "default", "needs judgment")
    assert _tail(up) == " --model 'claude-opus-5-5' '--effort' 'high'"
    assert (up.tier, up.tier_reason) == ("default", "needs judgment")
    down = _launch(monkeypatch, tmp_path, "--kind", "hard", "--tier", "light", "bulk rename")
    assert _tail(down) == " --model 'claude-sonnet-5-5' '--effort' 'high'"


@pytest.mark.parametrize(
    "options",
    [
        ["--kind", "gardening"],
        ["--tier", "medium", "why"],
        ["--tier", "cheapest", "a measurement group only"],
        ["--tier", "advanced", "only on the operator's order"],
        ["--tier", "default", " "],
        ["--tier", "default", "two\nlines"],
        ["--tier", "default", "--issue"],
        ["--tier", "default", "x" * 201],
        ["--kind", "routine", "--model", "claude-opus-5-5"],
        ["--kind", "routine", "--", "--model", "claude-opus-5-5"],
        ["--kind", "routine", "--", "--effort", "low"],
        ["--tool", "codex", "--kind", "routine", "--", "-c", 'model_reasoning_effort="low"'],
        ["--tool", "opencode", "--kind", "routine"],
        ["--kind", "review", "--tier", "light", "save tokens"],
        ["--kind", "testing", "--tier", "light", "save tokens"],
        ["--proof-for", "owner", "--tier", "light", "save tokens"],
        ["--weekly-update", "--tier", "light", "save tokens"],
        ["--redispatch", "--kind", "routine"],
        ["--redispatch", "--tier", "light", "save tokens"],
    ],
)
def test_refused_option_lines(monkeypatch, tmp_path, options):
    """Bug: a review, a test of a result, a proof session or a weekly session reaches the
    light tier, a second selector fights the tier, or a reason that a forwarder could eat or that
    spans lines is kept."""
    launch = _launch(monkeypatch, tmp_path, *options)
    with pytest.raises(Stop):
        tier.apply(launch)


def test_missing_tier_reason_is_refused(monkeypatch, tmp_path):
    """Bug: an override is accepted without the reason the weekly reader needs."""
    with pytest.raises(Stop):
        _launch(monkeypatch, tmp_path, "--tier", "default")


def test_empty_tier_is_refused(monkeypatch, tmp_path):
    """Bug: an empty tier silently takes the default of the kind and drops the reason."""
    with pytest.raises(Stop):
        _launch(monkeypatch, tmp_path, "--kind", "routine", "--tier", "", "choose a tier")


def test_plot_without_the_allowance_stays_default(monkeypatch, tmp_path, capsys):
    """Bug: a client plot's routine launch runs on the light model."""
    launch = _launch(monkeypatch, tmp_path, "--kind", "routine", allowed=False)
    assert _tail(launch) == " --model 'claude-opus-5-5' '--effort' 'high'"
    assert launch.tier == "default"
    assert "does not allow the light tier" in capsys.readouterr().out
    refused = _launch(monkeypatch, tmp_path, "--tier", "light", "save tokens", allowed=False)
    with pytest.raises(Stop):
        tier.apply(refused)


def test_proof_session_with_a_light_kind_stays_default(monkeypatch, tmp_path, capsys):
    """Bug: a proof session tests a result on the light model."""
    launch = _launch(monkeypatch, tmp_path, "--proof-for", "owner", "--kind", "routine")
    assert _tail(launch) == " --model 'claude-opus-5-5' '--effort' 'high'"
    assert "proof session" in capsys.readouterr().out


def test_redispatch_may_move_a_worker_up(monkeypatch, tmp_path):
    """Bug: a bot cannot move a stuck light worker to the default model."""
    launch = _launch(monkeypatch, tmp_path, "--redispatch", "--tier", "default", "light stalled")
    assert _tail(launch) == " --model 'claude-opus-5-5' '--effort' 'high'"


def test_reason_is_redacted_before_it_is_kept(monkeypatch, tmp_path):
    """Bug: a credential typed into a reason reaches the report and the saved record."""
    secret = "ghp_" + "a1B2" * 9
    launch = _launch(monkeypatch, tmp_path, "--tier", "default", f"token {secret} failed")
    tier.apply(launch)
    assert secret not in launch.tier_reason


def test_record_holds_the_tier_and_the_delivery_branches(monkeypatch, tmp_path, capsys):
    """Bug: the weekly reader cannot tie a delivery to its tier, a companion repository's
    delivery counts as default, a redispatch that moves a worker up forgets the kind and the
    branches the first launch recorded, or the report hides the override."""
    pushes = ["--push-branch", "/r", "feature/x", "--push-branch", "/c", "feature/c"]
    companions = ["--repository", "/c", "--repository", "/d"]
    first = _launch(monkeypatch, tmp_path, "--kind", "routine", *pushes, *companions)
    first.repo = Path("/r")
    tier.apply(first)
    tier.save(first)
    assert first.tier_file.stat().st_mode & 0o777 == 0o600
    assert json.loads(first.tier_file.read_text()) == {
        "tier": "light",
        "kind": "routine",
        "reason": "",
        "model": "claude-sonnet-5-5",
        "branches": ["feature/c", "feature/x", "slopmeister-1-x"],
    }
    again = _launch(monkeypatch, tmp_path, "--redispatch", "--tier", "default", "light stalled")
    tier.apply(again)
    tier.save(again)
    assert json.loads(again.tier_file.read_text()) == {
        "tier": "default",
        "kind": "routine",
        "reason": "light stalled",
        "model": "claude-opus-5-5",
        "branches": ["feature/c", "feature/x", "slopmeister-1-x"],
    }
    assert capsys.readouterr().out.splitlines()[-2:] == [
        "  tier: default (kind routine)",
        '  tier reason: "light stalled"',
    ]


@pytest.mark.parametrize("plant", [os.link, os.symlink])
def test_planted_link_never_reaches_another_file(monkeypatch, tmp_path, plant):
    """Bug: a link planted at the record path makes the launcher overwrite an unrelated file,
    or read a symlink's target into the record."""
    other = tmp_path / "other.json"
    other.write_text('{"kind": "planted"}')
    launch = _launch(monkeypatch, tmp_path, "--redispatch", "--tier", "default", "light stalled")
    plant(other, launch.tier_file)
    tier.apply(launch)
    tier.save(launch)
    assert other.read_text() == '{"kind": "planted"}'
    assert not launch.tier_file.is_symlink()
    assert launch.tier_file.stat().st_mode & 0o777 == 0o600
    kind = json.loads(launch.tier_file.read_text())["kind"]
    assert kind == ("" if plant is os.symlink else "planted")
    assert {path.name for path in tmp_path.iterdir()} == {"other.json", launch.tier_file.name}


def test_every_launchable_plot_allows_the_light_tier(monkeypatch, tmp_path):
    """Bug: a plot, client plots included, keeps a routine worker on the default model although the
    operator allowed the light tier in every plot."""
    denied = set()
    for path in sorted((paths.ROOT / "plots").glob("*/plot.toml")):
        launch = _launch(monkeypatch, tmp_path)
        launch.plot = path.parent.name
        with contextlib.suppress(Stop):
            target.policy(launch)
        if not launch.light_allowed and "target" in tomllib.loads(path.read_text()):
            denied.add(launch.plot)
    assert denied == set()


def test_launch_without_a_tier_writes_no_record(monkeypatch, tmp_path):
    """Bug: a bare redispatch overwrites the record of the first launch."""
    launch = _launch(monkeypatch, tmp_path)
    tier.apply(launch)
    tier.save(launch)
    assert not launch.tier_file.exists()
