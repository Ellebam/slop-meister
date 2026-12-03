"""Installed Codex Git policy asks before agent writes, and shows no prompt in bypass."""

import json
import subprocess

import pytest

from tests.integration.install.installer_helpers import prepared
from tests.native.install.discovery_fixture import CODEX


def _decision(base, argv):
    result = subprocess.run([*base, *argv], capture_output=True, text=True, check=True, timeout=10)
    return json.loads(result.stdout)["decision"]


@pytest.mark.parametrize("unattended", [False, True])
def test_commit_deny_session_prompts_only_when_attended_and_allows_git_reads(tmp_path, unattended):
    """Bug: a broad home allow bypasses deny, a prompt rule shows a menu in bypass, or the project
    policy blocks Git reads. Under commit deny in bypass the agreement states the operator's order.
    """
    installed = prepared(tmp_path, "deny", unattended=unattended)
    saved = tmp_path / "saved.rules"
    saved.write_text('prefix_rule(pattern=["git"], decision="allow")\n')
    base = [
        str(CODEX),
        "execpolicy",
        "check",
        "--rules",
        str(installed.workspace / ".codex/rules/git-permission.rules"),
        "--rules",
        str(saved),
        "--",
    ]
    for command in ("commit", "merge", "rebase", "cherry-pick", "revert", "am", "pull", "push"):
        for argv in (
            ["git", command, "example"],
            ["git", "-C", str(installed.workspace), command, "example"],
        ):
            assert _decision(base, argv) == ("allow" if unattended else "prompt")
    rules = installed.workspace / ".codex/rules/git-permission.rules"
    assert ('decision="prompt"' in rules.read_text()) != unattended
    for command in ("status", "diff", "add"):
        assert _decision(base, ["git", command, "example"]) == "allow"
