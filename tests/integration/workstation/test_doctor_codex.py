"""The login verdict belongs to the Codex executable the launcher actually runs."""

import json

import pytest

from tests.support.fakes import fake_binary
from tests.support.workstation import healthy, machine, results, workstation


@pytest.mark.parametrize("path_client", [True, False])
def test_codex_login_uses_the_fixed_client_even_when_path_differs(tmp_path, path_client):
    home, bin_dir = healthy(tmp_path)
    fake_binary(home / ".local/bin", "codex", "exit 1" if path_client else "exit 0")
    if not path_client:
        (bin_dir / "codex").unlink()
    found = results(home, bin_dir)
    assert found["tool:codex"]["status"] == "ok"
    assert found["login:codex"]["status"] == ("problem" if path_client else "ok")


def test_doctor_command_includes_codex_plugin_hooks_row(tmp_path, monkeypatch):
    """Caller: bin/slopmeister workstation doctor. Consequence: emits codex:plugin-hooks row."""
    home, bin_dir = machine(tmp_path)
    monkeypatch.delenv("CODEX_HOME", raising=False)
    monkeypatch.setenv("ORCA_USER_DATA_PATH", str(tmp_path / "orca"))
    out = workstation(home, bin_dir, "doctor")
    assert out.returncode == 0, out.stderr
    rows = {row["name"]: row for row in json.loads(out.stdout)}
    assert rows["codex:plugin-hooks"]["status"] == "ok"
