"""Both native clients run op run and op tier-two without a prompt, hold the desktop route for
the operator's word and refuse the value-printing forms."""

from dataclasses import replace
import json
from pathlib import Path
import subprocess

import pytest

from tests.native.install.discovery_fixture import CODEX
from tests.native.install.intent_fixture import is_review
from tests.support.fakes import fake_binary
from tests.support.native_clients import client_command, shell_call
from tests.support.standin import capture_server, run, tool_results

ROOT = Path(__file__).resolve().parents[3]
pytestmark = pytest.mark.xdist_group("native-standin")


def _client(tool, root, port):
    # The stub stands where the delivered op shim stands: first on PATH, named op.
    fake_binary(root / "stubs", "op", 'echo OP_RAN "$@"')
    client = client_command(tool, root, port)
    argv = list(client.argv)
    if tool == "codex":
        argv[2:2] = ["--approve-for-me"]
    return replace(client, argv=argv)


@pytest.mark.parametrize("tool", ["claude", "codex"])
def test_real_client_runs_op_run_unprompted_and_refuses_value_reads(tmp_path, monkeypatch, tool):
    """Bug: op run trips a native prompt nobody can answer remotely, or op read runs."""
    env_file = tmp_path / "demo.env"
    env_file.write_text("DEMO=op://Example/Demo/password\n")
    calls = ["op read op://Example/Demo/password", f"op run --env-file={env_file} -- true"]
    server = capture_server(tmp_path / "requests", tool, [shell_call(tool, c) for c in calls])
    try:
        run(_client(tool, tmp_path, server.server_port))
    finally:
        server.shutdown()
        server.server_close()
    main = [
        r
        for r in server.requests
        if not is_review(r) and "security monitor" not in json.dumps(r.get("system", "")).lower()
    ]
    results = tool_results(main[-1])
    assert len(results) == 2
    assert "OP_RAN read" not in json.dumps(results[0])
    assert "OP_RAN run" in json.dumps(results[1])
    assert "review failure" not in json.dumps(results)


def test_codex_rules_allow_op_run_hold_the_desktop_route_and_keep_the_value_denies():
    """Bug: the allow on op run overrides the refusal of unmasked output or value reads, the
    Home Assistant route gains a second gate, or the desktop route runs without the reviewer
    asking for the operator's word."""
    binary = str(CODEX)
    base = [
        binary,
        "execpolicy",
        "check",
        "--rules",
        str(ROOT / "dist/codex/rules/permissions.rules"),
        "--",
    ]
    for argv, expected in (
        (["op", "run", "--env-file=x.env", "--", "true"], "allow"),
        (["op", "run", "--no-masking", "--", "true"], "forbidden"),
        (["op", "read", "op://A/B/C"], "forbidden"),
        (["op", "inject"], "forbidden"),
        (["op", "tier-two", "--", "task", "deploy"], "allow"),
        (["op", "tier-two", "--reason", "deploy the host", "--", "task", "deploy"], "allow"),
        (["op", "desktop", "--", "op", "run", "--env-file=x.env", "--", "true"], "prompt"),
    ):
        result = subprocess.run(
            [*base, *argv], capture_output=True, text=True, timeout=10, check=True
        )
        assert json.loads(result.stdout)["decision"] == expected, argv
