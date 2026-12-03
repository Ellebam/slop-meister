"""A permission notice reaches the manager only from the worker's own session."""

import io
import json
from types import SimpleNamespace

import pytest

from slopmeister.session import prompt_record


@pytest.mark.parametrize("routed", [True, False])
def test_notice_sends_nothing_without_a_route_or_from_another_session(
    monkeypatch, capsys, tmp_path, routed
):
    """Bug: a hook of another session, or a session with no manager, mails a pending request."""
    monkeypatch.setenv("CLAUDE_PROJECT_DIR", str(tmp_path))
    monkeypatch.setenv("ORCA_TERMINAL_HANDLE", "term_worker")
    monkeypatch.setenv("PLOT_SESSION_ORCA", "/bin/true")
    if routed:
        monkeypatch.setenv(prompt_record.ROUTE_VARIABLE, "bot:Lead")
    else:
        monkeypatch.delenv(prompt_record.ROUTE_VARIABLE, raising=False)
    monkeypatch.setattr(prompt_record.launch_identity, "read", lambda _: {"session_id": "worker"})
    payload = {"session_id": "other", "tool_input": "fixture-input"}
    stream = SimpleNamespace(buffer=io.BytesIO(json.dumps(payload).encode()))
    monkeypatch.setattr(prompt_record.sys, "stdin", stream)
    sent = []
    monkeypatch.setattr(prompt_record.subprocess, "run", lambda args, **_: sent.append(args))
    assert prompt_record.main(["notice"]) == 0
    assert capsys.readouterr() == ("", "")
    assert sent == []
