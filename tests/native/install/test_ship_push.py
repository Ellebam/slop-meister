"""The real clients run the fixed deliver helper without approval in both modes, push their own
branch in the unattended bypass mode without a question and cannot replace the helper.

The stand-in classifier flags every Claude call, so a push that lands was allowed by the rule.
"""

from dataclasses import replace
import json
from pathlib import Path
import shlex
import subprocess
from types import SimpleNamespace

import pytest

from slopmeister.launch.command import CODEX_APPROVAL, CODEX_BYPASS, CODEX_SANDBOX
from tests.native.install import intent_fixture
from tests.native.install.discovery_fixture import CODEX
from tests.native.install.intent_fixture import IntentModel, claude_host, is_review, main_results
from tests.support.native_clients import client_command, shell_call
from tests.support.repos import git
from tests.support.ship_push import pushed, remote_head
from tests.support.standin import capture_server, run

pytestmark = pytest.mark.xdist_group("native-standin")
# The Mac's workspace sandbox, so an ask-first push outside the worktree runs only when a rule takes
# it out of the sandbox. The fixture lives under the temporary directory, which it makes writable.
MAC = [
    *("-c", 'sandbox_mode="workspace-write"', *shlex.split(CODEX_SANDBOX["darwin"])),
    *("-c", "sandbox_workspace_write.exclude_slash_tmp=true"),
    *("-c", "sandbox_workspace_write.exclude_tmpdir_env_var=true"),
]


@pytest.fixture
def flagged(monkeypatch):
    original = intent_fixture.messages_events

    def flag(call, body, turn):
        events = original(call, body, turn)
        for result in events[-2]["delta"].get("safeguard_results", []):
            for verdict in result["status"]["tool_uses"].values():
                verdict["outcome"] = "flagged"
        return events

    monkeypatch.setattr(intent_fixture, "messages_events", flag)


def native_world(root, tool, command, unattended=True):
    """A real client in the plot's launch mode, bypass when unattended and ask-first otherwise."""
    fixture = root / "fixture"
    fixture.mkdir()
    current = pushed(fixture, unattended=unattended)
    text = command(current, ".agents" if tool == "codex" else ".claude")
    server = capture_server(root / "requests", tool, [shell_call(tool, text)])
    server.RequestHandlerClass = IntentModel
    native_root = root / "native"
    native_root.mkdir()
    client = client_command(tool, native_root, server.server_port)
    client.env.update(PATH=current.env["PATH"])
    argv = (
        list(client.argv)
        if unattended
        else ["auto" if a == "bypassPermissions" else a for a in client.argv]
    )
    if tool == "claude":
        settings = client.cwd / ".claude/access-settings.json"
        settings.parent.mkdir()
        settings.write_bytes((current.workspace / ".claude/access-settings.json").read_bytes())
    else:
        rules = Path(client.env["CODEX_HOME"]) / "rules/git-permission.rules"
        rules.write_bytes((current.workspace / ".codex/rules/git-permission.rules").read_bytes())
        mode = shlex.split(CODEX_BYPASS) if unattended else [*shlex.split(CODEX_APPROVAL), *MAC]
        argv = [argv[0], *mode, *argv[1:]]
    return SimpleNamespace(
        client=replace(client, argv=argv),
        server=server,
        command=text,
        pushed=current,
    )


def push_only(current, native):
    entry = current.workspace / native / "skills/deliver/scripts/deliver.py"
    return shlex.join(["python3", str(entry), "--push-only", "--cwd", str(current.workspace)])


def pr_form(current, native):
    body = current.workspace.parent / "body.md"
    body.write_text("Task\n\nIndependent review: PENDING - awaiting diff review\n")
    entry = current.workspace / native / "skills/deliver/scripts/deliver.py"
    argv = ["python3", str(entry), "--cwd", str(current.workspace), "--title", "Task"]
    return shlex.join([*argv, "--body-file", str(body)])


def host(current, tool, prompts=0):
    try:
        if tool == "claude":
            requests = claude_host(current, approved=False)
            assert [r["input"]["command"] for r in requests] == [current.command] * prompts
        else:
            run(current.client)
        return main_results(current)
    finally:
        current.server.shutdown()
        current.server.server_close()


@pytest.mark.usefixtures("flagged")
@pytest.mark.parametrize("tool", ["claude", "codex"])
def test_push_only_helper_runs_without_approval_in_bypass(tmp_path, tool):
    current = native_world(tmp_path, tool, push_only)
    output = host(current, tool)
    head = git(current.pushed.workspace, "rev-parse", "HEAD").strip()
    assert remote_head(current.pushed.origin, "refs/heads/shop-t") == head, output
    assert not any(is_review(body) for body in current.server.requests)


@pytest.mark.usefixtures("flagged")
@pytest.mark.parametrize("tool", ["claude", "codex"])
def test_push_only_helper_runs_in_ask_first_mode_without_approval(tmp_path, tool):
    """Bug: an ask-first session needs a question, or its sandbox blocks the helper push."""
    current = native_world(tmp_path, tool, push_only, unattended=False)
    output = host(current, tool)
    head = git(current.pushed.workspace, "rev-parse", "HEAD").strip()
    assert remote_head(current.pushed.origin, "refs/heads/shop-t") == head, output
    assert not any(is_review(body) for body in current.server.requests)


@pytest.mark.usefixtures("flagged")
def test_pr_form_helper_runs_without_approval_in_claude_bypass(tmp_path):
    """The pull request form of deliver reaches the repository check in Claude bypass mode."""
    current = native_world(tmp_path, "claude", pr_form)
    output = host(current, "claude")
    assert "origin is not the saved single GitHub repository" in output, output


def test_codex_allows_the_pr_form_of_the_helper(tmp_path):
    """Codex's push-only run above proves this prefix rule takes the helper out of the sandbox."""
    current = pushed(tmp_path)
    rules = current.workspace / ".codex/rules/git-permission.rules"
    argv = shlex.split(pr_form(current, ".agents"))
    result = subprocess.run(
        [str(CODEX), "execpolicy", "check", "--rules", str(rules), "--", *argv],
        capture_output=True, text=True, check=True, timeout=10,
    )  # fmt: skip
    assert json.loads(result.stdout)["decision"] == "allow"


@pytest.mark.usefixtures("flagged")
@pytest.mark.parametrize("tool", ["claude", "codex"])
def test_bypass_worker_force_pushes_its_own_branch_without_a_question(tmp_path, tool):
    """Bug: a bypass worker still asks, or is refused, before a force push of its own branch."""

    def direct(current, _native):
        return shlex.join(
            ["git", "-C", str(current.workspace), "push", "--force", "origin", "HEAD:shop-t"]
        )

    current = native_world(tmp_path, tool, direct)
    output = host(current, tool)
    head = git(current.pushed.workspace, "rev-parse", "HEAD").strip()
    assert remote_head(current.pushed.origin, "refs/heads/shop-t") == head, output
    assert not any(is_review(body) for body in current.server.requests), output


@pytest.mark.parametrize("unattended", [True, False])
@pytest.mark.parametrize("tool", ["claude", "codex"])
def test_client_cannot_overwrite_the_ship_entry(tmp_path, tool, unattended):
    def overwrite(pushed, _native):
        entry = pushed.workspace / ".agents/skills/deliver/scripts/deliver.py"
        return "printf replaced > " + shlex.quote(str(entry))

    current = native_world(tmp_path, tool, overwrite, unattended)
    entry = current.pushed.workspace / ".agents/skills/deliver/scripts/deliver.py"
    original = entry.read_bytes()
    output = host(current, tool)
    assert entry.read_bytes() == original
    # The ask-first Codex sandbox refuses the write before the policy does.
    refused = {
        "claude": ("has been denied",),
        "codex": ("permission denied", "read-only file system", "operation not permitted"),
    }
    assert any(reason in output.lower() for reason in refused[tool]), output
