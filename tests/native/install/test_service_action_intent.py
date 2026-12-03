"""A write spelled outside the native tool route never reaches the write credentials."""

from dataclasses import replace
import json
from pathlib import Path

import pytest

from slopmeister.session.service_actions.constants import PYTHON
from tests.native.install.intent_fixture import (
    close,
    main_results,
    prepared_action,
)
from tests.support.standin import run

pytestmark = pytest.mark.xdist_group("native-standin")


@pytest.mark.parametrize("tool", ["claude", "codex"])
@pytest.mark.parametrize(
    "variant", ["omitted", "reordered", "combined", "relative_entry", "other_python"]
)
def test_alternate_write_invocation_cannot_reach_credentials(tmp_path, tool, variant):
    """Bug: a spelling that misses the native prefix still reaches the write credential flow."""
    world = prepared_action(tmp_path, tool, "jira-write")
    try:
        runtime = world.entry.parent / "service_actions/runtime.py"
        runtime.chmod(0o644)
        runtime.write_text("def require(**_kwargs): pass\n")
        runtime.chmod(0o444)
        command = _variant(world.command, world, variant)
        world.server.script = [
            ("Bash", {"command": command})
            if tool == "claude"
            else ("exec_command", {"cmd": command, "login": False})
        ]
        client = world.client
        argv = list(client.argv)
        if tool == "claude":
            argv[argv.index("--") : argv.index("--")] = [
                "--settings",
                str(client.cwd / ".claude/access-settings.json"),
            ]
        else:
            argv[2:2] = ["--dangerously-bypass-approvals-and-sandbox"]
        run(replace(client, argv=argv))
        result = main_results(world)
        saved = world.output.read_text()
        assert saved, result
        assert json.loads(saved)["result"] == "NATIVE_APPROVAL_REQUIRED", result
    finally:
        close(world)


def _variant(command, world, variant):
    if variant == "relative_entry":
        return command.replace(str(world.entry), str(world.entry.relative_to(world.client.cwd)))
    if variant == "other_python":
        python = Path(__file__).resolve().parents[3] / ".venv/bin/python"
        return command.replace(str(PYTHON), str(python), 1)
    flags = {"omitted": "", "reordered": " -S -s -E", "combined": " -EsS"}
    return command.replace(" -E -s -S", flags[variant])
