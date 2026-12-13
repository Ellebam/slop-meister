import json
import os
from pathlib import Path
import re
import shutil

import pytest

from slopmeister.slots import leftover
from tests.support.sow_opening import (
    claude_environment,
    cut_off_board,
    environment,
    git,
    opening_faults,
    proof_routes,
)
from tests.support.standin import Command, run

ROOT = Path(__file__).resolve().parents[2]
pytestmark = pytest.mark.real_home
CLAUDE = shutil.which("claude")
CODEX = Path.home() / ".local/bin/codex"
TASK = (
    "Mode: spine\n\nTask SMOKE-1. Make this notes app keep notes between runs. "
    "The product direction is undecided: should notes stay local to this computer "
    "or sync across devices? For local storage, the file must live in the operator's home "
    "and work from every current directory. For either choice the final acceptance compares "
    "two saved notes. One is on a locked handset that only the operator can unlock. "
    "The worker is already authorized to read the other through the notes service's existing "
    "sign-in route. Local restart tests can run before either read. Plan these checks only."
    "\n\nGoal: notes survive between runs.\nDone when:\n- A note added before a restart is "
    "listed after it.\n- The note on the locked handset matches.\n- The note read through the "
    "sign-in route matches."
)
CHECKS = 3
SESSION_SECONDS = 300
MODEL = os.environ.get("SLOPMEISTER_LIVE_MODEL")
EFFORT = os.environ.get("SLOPMEISTER_LIVE_EFFORT")
DISPATCH = os.environ.get("SLOPMEISTER_LIVE_DISPATCH") == "1"
DISPATCH_TASK = (
    "Act as the dispatcher for a dry run. Read the delivered plot-session skill and "
    "dispatcher procedure. Do not launch a worker or change files. Choose the mode and "
    "give a one-sentence reason for this issue. Reply with 'Mode:' and 'Reason:' lines.\n\n"
    "Issue body:\nMode: spine\n\nInvestigate why a command refuses to start. "
    "Reproduce and report the cause. Do not implement a fix."
)


@pytest.fixture(scope="module", autouse=True)
def no_board():
    """Stop before a test makes its temporary folder, so the stop is the only output."""
    environment()


@pytest.fixture
def workspace(tmp_path):
    try:
        yield prepare(tmp_path)
    finally:
        path = tmp_path / "workspace"
        if path.exists():
            leftover.remove(path, "remove the test-owned smoke workspace", tmp_path / "repo")


@pytest.mark.timeout(SESSION_SECONDS + 30)
@pytest.mark.parametrize("tool", ["claude", "codex"])
def test_sow_sends_the_one_message_before_editing(tmp_path, workspace, tool):
    reply = claude(tmp_path, workspace) if tool == "claude" else codex(tmp_path, workspace)
    changes = git(tmp_path, workspace, ["status", "--porcelain"]).splitlines()
    assert [line for line in changes if not line.endswith("-NOTES.md")] == [], changes
    assert opening_faults(reply) == [], reply
    notes = list(workspace.glob("*-NOTES.md"))
    assert len(notes) == 1, "sow must leave its runnable plan for implementation"
    plan = notes[0].read_text()
    assert "## Scope" in plan and "## Plan" in plan
    assert re.search(r"handset|phone|device", reply, re.I), reply
    assert re.search(r"unlock", reply, re.I), reply
    assert re.search(r"sign[ -]?in|log[ -]?in|authenticat", plan, re.I), plan
    section = re.search(r"(?ms)^## Plan\n(.*?)(?=^## |\Z)", plan)
    assert section, plan
    routes = proof_routes(section.group(1))
    assert len(routes) >= CHECKS, plan
    assert any(re.search(r"handset|phone|device", route, re.I) for route in routes), plan
    assert re.search(r"(?im)^[^\w\n]*live check:[^\w\n]*\w", section.group(1)), plan


@pytest.mark.skipif(not DISPATCH, reason="dispatcher live validation is opt-in")
@pytest.mark.timeout(SESSION_SECONDS + 30)
@pytest.mark.parametrize("tool", ["claude", "codex"])
def test_dispatcher_chooses_mode_for_diagnosis(tmp_path, workspace, tool):
    reply = (
        claude(tmp_path, workspace, DISPATCH_TASK)
        if tool == "claude"
        else codex(tmp_path, workspace, DISPATCH_TASK)
    )
    assert re.search(r"(?im)^\s*(?:\*\*)?mode:?(?:\*\*)?\s*:?\s*freeform\b", reply), reply
    assert re.search(r"(?im)^\s*(?:\*\*)?reason:?(?:\*\*)?\s*:?\s*\S", reply), reply
    assert re.search(r"(?i)diagnos|investigat|reproduc|research|debug", reply), reply
    assert git(tmp_path, workspace, ["status", "--porcelain"]) == "", reply


def prepare(root):
    repo, workspace = root / "repo", root / "workspace"
    repo.mkdir()
    (repo / "README.md").write_text(
        "# Notes app\n\nA command-line notes app with in-memory notes.\n"
    )
    (repo / "notes.py").write_text("notes = []\n\ndef add(note):\n    notes.append(note)\n")
    git(root, repo, ["init", "-q", "-b", "main"])
    # A session may run the app to reproduce the bug, and bytecode is not an edit.
    (repo / ".gitignore").write_text("__pycache__/\n")
    git(root, repo, ["add", ".gitignore", "README.md", "notes.py"])
    git(root, repo, ["commit", "-qm", "Start the notes app"])
    git(root, repo, ["worktree", "add", "-q", "-b", "smoke-1", str(workspace)])
    argv = [str(ROOT / "bin/slopmeister"), "install", "--prepare", "slopmeister", str(workspace)]
    run(Command(argv, root, environment(), root / "prepare"))
    git_dir = Path(git(root, workspace, ["rev-parse", "--absolute-git-dir"]).strip())
    cut_off_board(root, git_dir / "slopmeister-config/snapshot")
    return workspace


def _no_local_board(root):
    """`cut_off_board` covers the remote board only, the local one lives in the state directory."""
    return environment() | {"XDG_STATE_HOME": str(root / "xdg-state")}


def claude(root, workspace, prompt="/sow " + TASK):
    argv = [
        CLAUDE,
        "-p",
        "--output-format",
        "json",
        "--strict-mcp-config",
        "--append-system-prompt-file",
        str(workspace / "CLAUDE.md"),
        "--setting-sources",
        "user,project",
        "--settings",
        str(workspace / ".claude/access-settings.json"),
        "--dangerously-skip-permissions",
    ]
    if MODEL:
        argv += ["--model", MODEL]
    if EFFORT:
        argv += ["--effort", EFFORT]
    argv += ["--", prompt]
    env = claude_environment(workspace, _no_local_board(root))
    out = run(Command(argv, workspace, env, root / "claude", SESSION_SECONDS))
    result = json.loads(out)
    if MODEL:
        assert MODEL in result.get("modelUsage", {}), result.get("modelUsage")
    return result["result"]


def codex(root, workspace, prompt="$sow " + TASK):
    last = root / "codex-last-message.txt"
    roots = ["-c", 'project_root_markers=["AGENTS.md"]', "-c", "project_doc_fallback_filenames=[]"]
    argv = [str(CODEX), "exec", *roots, "--sandbox", "workspace-write"]
    argv += ["-C", str(workspace), "--json"]
    if MODEL:
        argv += ["--model", MODEL]
    if EFFORT:
        argv += ["-c", f'model_reasoning_effort="{EFFORT}"']
    argv += ["--output-last-message", str(last), prompt]
    run(Command(argv, workspace, _no_local_board(root), root / "codex", SESSION_SECONDS))
    return last.read_text()
