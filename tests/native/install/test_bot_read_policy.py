"""A plot bot's installed settings let real Claude run its own read with no ask."""

from dataclasses import replace
import json
from pathlib import Path
import shlex
import subprocess

import pytest

from slopmeister.install.service_actions import SHEBANG
from slopmeister.install.trust import trust
from slopmeister.render.bots import READS
from slopmeister.workstation import bot_reads
from tests.integration.install.helpers import ROOT
from tests.native.install.test_service_action_policy import ENTRY, flagged_classifier  # noqa: F401
from tests.support.native_clients import client_command
from tests.support.standin import capture_server, require_claude_safety, run

BOT = ".orca/bots/lead"


def _bot_folder(client, action):
    """The installed bot folder with its rendered settings and a proof entry at the read path."""
    home = Path(client.env["HOME"])
    folder = home / BOT
    template = (ROOT / "dist/claude/bots/lead/settings.json.tmpl").read_text()
    (folder / ".claude").mkdir(parents=True)
    # Claude loads a project's settings only from a trusted project root. The test tree sits
    # inside this checkout, whose root Claude would take instead. Home install writes the trust.
    subprocess.run(["git", "init", "-q", str(folder)], check=True, timeout=10)
    with pytest.MonkeyPatch.context() as patch:
        patch.setenv("CLAUDE_CONFIG_DIR", client.env["CLAUDE_CONFIG_DIR"])
        trust(bot_reads.trust_request(home, f"{BOT}/{READS}"), "claude")
    (folder / ".claude/settings.json").write_text(template.replace("$HOME", str(home)))
    entry = folder / ".claude/service-actions" / action / "entry.py"
    entry.parent.mkdir(parents=True)
    entry.write_bytes(SHEBANG + ENTRY)
    entry.chmod(0o555)
    return folder, entry


def _bot_read(tmp_path, action):
    """Run one read from the bot's folder with its rendered settings, the way Orca starts it."""
    server = capture_server(tmp_path / "requests", "claude", [])
    proof = tmp_path / "outside/ran"
    proof.parent.mkdir()
    try:
        client = client_command("claude", tmp_path, server.server_port)
        folder, entry = _bot_folder(client, action)
        server.script = [("Bash", {"command": shlex.join([str(entry), "--issue", "TEST-7"])})]
        argv = list(client.argv)
        env = {**client.env, "SLOPMEISTER_PROOF": str(proof)}
        output = run(replace(client, argv=argv, env=env, cwd=folder))
        frames = [json.loads(line) for line in output.splitlines()]
        require_claude_safety(frames)
    finally:
        server.shutdown()
        server.server_close()
    return proof, frames


@pytest.mark.xdist_group("native-standin")
def test_real_claude_runs_the_bots_own_read_with_no_ask(tmp_path, flagged_classifier):  # noqa: F811
    """Bug: the bot's read stops at an ask or the auto mode classifier, so it needs a worker."""
    proof, frames = _bot_read(tmp_path, "jira-read")
    assert proof.exists(), json.dumps(frames)
    assert proof.read_text() == "RAN"
    assert "requested permissions" not in json.dumps(frames)
