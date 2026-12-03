"""OpenCode native evidence: the one session that is ours, and nothing that only looks like it."""

import os
from pathlib import Path

import pytest

from slopmeister.launch.model import INBOX_NOTICE
from slopmeister.opencode import native
from tests.support import opencode_fake

PROMPT = "Create hello.txt, then stop."


def _world(tmp_path: Path, sessions: list[dict], exports: dict) -> tuple[str, dict]:
    fake = tmp_path / "bin"
    env = opencode_fake.install(fake, {"sessions": sessions, "exports": exports})
    env = {**os.environ, **env}
    return str(fake / "opencode"), env


def _session(workspace: Path, session: str, created: int) -> dict:
    return {"id": session, "directory": os.path.realpath(workspace), "created": created}


def test_finds_the_single_session_with_the_exact_kickoff(tmp_path):
    workspace = tmp_path / "wt"
    workspace.mkdir()
    real = os.path.realpath(workspace)
    exports = {"ses_a": opencode_fake.exported("ses_a", real, PROMPT)}
    binary, env = _world(tmp_path, [_session(workspace, "ses_a", 2000)], exports)
    _, found = native.find(native.Store(binary, workspace, env), PROMPT, 1000)
    assert found["session"] == "ses_a"
    assert found["directory"] == real
    assert found["models"] == ["prov/model-a"]
    assert found["finish"] == "stop"


def test_quote_wrapped_kickoff_is_not_delivery(tmp_path):
    """Escaping bug: `opencode run` stores argument prompts wrapped in quotes."""
    workspace = tmp_path / "wt"
    workspace.mkdir()
    real = os.path.realpath(workspace)
    exports = {"ses_a": opencode_fake.exported("ses_a", real, f'"{PROMPT}"')}
    binary, env = _world(tmp_path, [_session(workspace, "ses_a", 2000)], exports)
    with pytest.raises(native.Blocked, match="no native evidence: 0 sessions"):
        native.find(native.Store(binary, workspace, env), PROMPT, 1000)


@pytest.mark.parametrize(
    ("created", "count"),
    [((2000, 3000), "2 sessions"), ((500, 500), "0 sessions")],
    ids=["two-matching-sessions", "sessions-before-launch"],
)
def test_ambiguous_or_stale_sessions_refuse(tmp_path, created, count):
    """Escaping bug: a manual OpenCode session in the worktree is attributed as ours."""
    workspace = tmp_path / "wt"
    workspace.mkdir()
    real = os.path.realpath(workspace)
    ids = ("ses_a", "ses_b")
    rows = [_session(workspace, sid, when) for sid, when in zip(ids, created, strict=True)]
    exports = {sid: opencode_fake.exported(sid, real, PROMPT) for sid in ids}
    binary, env = _world(tmp_path, rows, exports)
    with pytest.raises(native.Blocked, match=count):
        native.find(native.Store(binary, workspace, env), PROMPT, 1000)


def test_other_directories_are_ignored(tmp_path):
    workspace = tmp_path / "wt"
    workspace.mkdir()
    other = tmp_path / "other"
    exports = {"ses_o": opencode_fake.exported("ses_o", str(other), PROMPT)}
    rows = [{"id": "ses_o", "directory": str(other), "created": 2000}]
    binary, env = _world(tmp_path, rows, exports)
    with pytest.raises(native.Blocked, match="0 sessions"):
        native.find(native.Store(binary, workspace, env), PROMPT, 1000)


def test_provider_names_come_from_the_config_and_never_values(tmp_path):
    config = tmp_path / "opencode.json"
    config.write_text('{"provider":{"p":{"options":{"apiKey":"{env:FAKE_KEY}"}}}}')
    env = {"OPENCODE_CONFIG": str(config)}
    assert native.provider_names(env) == ["FAKE_KEY"]
    with pytest.raises(native.Blocked, match="provider variable FAKE_KEY unset"):
        native.require_provider(env)
    assert native.require_provider({**env, "FAKE_KEY": "value"}) == ["FAKE_KEY"]


def test_a_commented_out_provider_selects_no_key(tmp_path):
    """Bug: a provider commented out of opencode.jsonc still had its key fetched."""
    config = tmp_path / "opencode.jsonc"
    config.write_text(
        '{"provider": {"p": {"options": {"apiKey": "{env:LIVE_KEY}", "url": "http://x//y"}},\n'
        '  // "q": {"options": {"apiKey": "{env:LINE_KEY}"}},\n'
        '  /* "r": {"options": {"apiKey": "{env:BLOCK_KEY}"}}, */\n'
        '  "s": {"options": {"apiKey": "{env:AFTER_KEY}"}}}}\n'
        "/* unclosed {env:TAIL_KEY}"
    )
    assert native.provider_names({"OPENCODE_CONFIG": str(config)}) == ["AFTER_KEY", "LIVE_KEY"]


def test_empty_session_list_means_no_sessions(tmp_path):
    """Bug: OpenCode prints nothing for a project without sessions and the launcher crashes."""
    workspace = tmp_path / "wt"
    workspace.mkdir()
    fake = tmp_path / "bin"
    opencode_fake.install(fake, {"list_raw": ""})
    store = native.Store(str(fake / "opencode"), workspace, dict(os.environ))
    assert native.sessions(store) == []
    with pytest.raises(native.Blocked, match="0 sessions"):
        native.find(store, PROMPT, 0)


def test_incomplete_export_is_named_not_a_decode_crash(tmp_path):
    """Bug: a cut-short export surfaces as a raw JSON error with no reason or fix."""
    workspace = tmp_path / "wt"
    workspace.mkdir()
    real = os.path.realpath(workspace)
    fake = tmp_path / "bin"
    exports = {"ses_a": opencode_fake.exported("ses_a", real, PROMPT)}
    opencode_fake.install(fake, {"exports": exports, "export_cut": 40})
    store = native.Store(str(fake / "opencode"), workspace, dict(os.environ))
    with pytest.raises(native.Blocked, match="opencode export ses_a returned incomplete JSON"):
        native.export(store, "ses_a")


@pytest.mark.parametrize(
    ("suffix", "found"), [(INBOX_NOTICE, True), (INBOX_NOTICE + " ", False), ("\n\nx", False)]
)
def test_only_the_launcher_inbox_notice_extends_the_kickoff(tmp_path, suffix, found):
    """Bug: a failed inbox setup leaves a live worker unconfirmed, or any suffix passes."""
    workspace = tmp_path / "wt"
    workspace.mkdir()
    real = os.path.realpath(workspace)
    exports = {"ses_a": opencode_fake.exported("ses_a", real, PROMPT + suffix)}
    binary, env = _world(tmp_path, [_session(workspace, "ses_a", 2000)], exports)
    store = native.Store(binary, workspace, env)
    if found:
        assert native.find(store, PROMPT, 1000)[1]["session"] == "ses_a"
    else:
        with pytest.raises(native.Blocked, match="0 sessions"):
            native.find(store, PROMPT, 1000)
