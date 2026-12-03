"""Noncanonical write invocations cannot reach the credential boundary."""

import json
import os
import sys

import pytest

from slopmeister.session.service_actions import supervisor
from slopmeister.session.service_actions.constants import PYTHON, PYTHON_FLAGS


@pytest.mark.parametrize("unsafe", ["mode", "owner", "symlink"])
def test_service_token_refuses_an_unsafe_file(tmp_path, monkeypatch, unsafe):
    path = tmp_path / "service.env"
    path.write_text("OP_SERVICE_ACCOUNT_TOKEN=ops_SYNTHETIC_CANARY\n")
    path.chmod(0o600)
    assert supervisor.service_token(str(path)) == "ops_SYNTHETIC_CANARY"
    if unsafe == "mode":
        path.chmod(0o644)
    elif unsafe == "owner":
        uid = os.getuid()
        monkeypatch.setattr(os, "getuid", lambda: uid + 1)
    else:
        source = path.rename(tmp_path / "original.env")
        path.symlink_to(source)
    with pytest.raises(ValueError, match="^LOCAL_CREDENTIAL_FILE_UNSAFE$"):
        supervisor.service_token(str(path))


@pytest.fixture
def writer(monkeypatch, tmp_path):
    monkeypatch.setattr(sys, "executable", str(PYTHON))
    monkeypatch.setattr(supervisor, "ROOT", tmp_path)
    monkeypatch.setattr(supervisor.runtime, "require", lambda **_kwargs: None)
    monkeypatch.setattr(supervisor, "operation", lambda *_args: {})
    (tmp_path / "config.json").write_text(json.dumps({"action": "jira-write", "native": False}))

    def credentials(_data):
        raise ValueError("REACHED_CREDENTIAL_BOUNDARY")

    monkeypatch.setattr(supervisor, "_environment", credentials)
    return tmp_path


@pytest.mark.parametrize("variant", ["omitted", "reordered", "combined", "other_entry"])
def test_noncanonical_write_refuses_before_credentials(monkeypatch, writer, variant):
    """Bug: omitting or regrouping flags bypasses native command approval and releases a PAT."""
    entry = "entry.py" if variant == "other_entry" else str(writer / "entry.py")
    flags = {
        "omitted": [],
        "reordered": ["-S", "-s", "-E"],
        "combined": ["-EsS"],
        "other_entry": list(PYTHON_FLAGS),
    }[variant]
    monkeypatch.setattr(sys, "orig_argv", [str(PYTHON), *flags, entry])
    with pytest.raises(ValueError, match="^ARGUMENTS_NOT_SUPPORTED$"):
        supervisor.fetch([])


def test_canonical_write_keeps_its_direct_path(monkeypatch, writer):
    """Bug: the invocation guard also blocks the approved entry."""
    monkeypatch.setattr(sys, "orig_argv", [str(PYTHON), *PYTHON_FLAGS, str(writer / "entry.py")])
    with pytest.raises(ValueError, match="^REACHED_CREDENTIAL_BOUNDARY$"):
        supervisor.fetch([])


def test_read_invocation_does_not_gain_the_write_guard(monkeypatch, writer):
    """Bug: a write-only hardening change silently alters existing read invocation behavior."""
    (writer / "config.json").write_text(json.dumps({"action": "jira-read"}))
    monkeypatch.setattr(sys, "orig_argv", [str(PYTHON), "entry.py"])
    with pytest.raises(ValueError, match="^REACHED_CREDENTIAL_BOUNDARY$"):
        supervisor.fetch([])


def test_interpreter_alias_cannot_escape_the_native_write_prefix(monkeypatch, writer):
    """Bug: a virtualenv or interpreter alias runs a write outside its fixed command gate."""
    monkeypatch.setattr(sys, "orig_argv", [str(PYTHON), *PYTHON_FLAGS, str(writer / "entry.py")])
    monkeypatch.setattr(sys, "executable", str(writer / "python"))
    with pytest.raises(ValueError, match="^ARGUMENTS_NOT_SUPPORTED$"):
        supervisor.fetch([])


@pytest.mark.parametrize("direct", [False, True])
def test_only_canonical_entry_reaches_write_credentials(monkeypatch, writer, direct):
    """Bug: the invocation guard also blocks the approved entry or local sandbox transport."""
    entry = [str(writer / "entry.py")] if direct else ["-m", "service_actions.supervisor"]
    monkeypatch.setattr(sys, "orig_argv", [str(PYTHON), *PYTHON_FLAGS, *entry])
    reason = "REACHED_CREDENTIAL_BOUNDARY" if direct else "ARGUMENTS_NOT_SUPPORTED"
    with pytest.raises(ValueError, match="^" + reason + "$"):
        supervisor.fetch([])
