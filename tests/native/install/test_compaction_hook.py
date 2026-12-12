"""Pin the order of the compaction hook and the log record that it counts, on both real clients."""

from dataclasses import replace
import json
from pathlib import Path
import shutil

import pytest

from slopmeister.workstation import codex_hooks
from tests.support.native_clients import client_command
from tests.support.standin import capture_server, put, run

ROOT = Path(__file__).resolve().parents[3]
HOOK = ROOT / "plots/home/claude/notes-after-compaction.sh"
STOP = "This session was compacted 3 times and the limit is 3."


def compact_claude(client):
    """Compacts three times, each followed by a turn that shows the model what the hook said."""
    argv = client.argv[:-2]
    first = run(replace(client, evidence=client.evidence.with_name("start")))
    session = json.loads(first.splitlines()[-1])["session_id"]
    for step, prompt in enumerate(["/compact", "Go."] * 3):
        resumed = [*argv, "--resume", session, "--", prompt]
        run(replace(client, argv=resumed, evidence=client.evidence.with_name(f"turn{step}")))


def compact_codex(client):
    """A tiny limit compacts before every turn after the first."""
    group = {"hooks": [{"type": "command", "command": codex_hooks.COMPACT_COMMAND}]}
    hooks = {"hooks": {"SessionStart": [{"matcher": "compact"} | group]}}
    put(Path(client.env["CODEX_HOME"]) / "hooks.json", json.dumps(hooks))
    config, model = client.argv.index("-c"), client.argv.index("-m")
    limit = ["--dangerously-bypass-hook-trust", "-c", "model_auto_compact_token_limit=50"]
    options = [*client.argv[config:model], *limit, *client.argv[model:]]
    run(replace(client, argv=[*client.argv[:config], *options]))
    resume = [client.argv[0], "exec", "resume", "--last", "--skip-git-repo-check", *options]
    for step in range(3):
        run(replace(client, argv=resume, evidence=client.evidence.with_name(f"turn{step}")))


@pytest.mark.xdist_group("native-standin")
@pytest.mark.parametrize("tool", ["claude", "codex"])
def test_the_hook_names_the_stop_at_exactly_the_third_compaction(tmp_path, tool):
    """Claude Code runs the hook before it records the compaction and Codex after it. A client that
    changes this order would move the limit by one, so it must show here."""
    server = capture_server(tmp_path / "requests", tool, [])
    client = client_command(tool, tmp_path, server.server_port)
    delivered = Path(client.env["HOME"]) / ".claude/notes-after-compaction.sh"
    delivered.parent.mkdir(exist_ok=True)
    shutil.copy(HOOK, delivered)
    # The hook prints nothing without notes below the limit, so notes show that it ran each time.
    put(client.cwd / "workspace-NOTES.md", "NOTES-HEAD\n")
    try:
        {"claude": compact_claude, "codex": compact_codex}[tool](client)
    finally:
        server.shutdown()
        server.server_close()
    sent = [json.dumps(body) for body in server.requests]
    shown = [STOP in body for body in sent if "NOTES-HEAD" in body]
    assert shown, "the hook text never reached the model"
    # The stop arrives once, after at least two compactions that did not name it.
    assert shown[-1] is True
    assert shown.index(True) >= 2
    assert not any("The compaction count is unknown" in body for body in sent)
