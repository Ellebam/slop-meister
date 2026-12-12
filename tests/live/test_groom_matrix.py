"""Real groom sessions of every tool and tier: a wider target is audited read-only at its own
depth, a pick applies only itself, and the default target grooms only the change."""

import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tomllib

import pytest

from slopmeister.slots import leftover
from tests.live.test_sow_smoke import CODEX, prepare
from tests.support.sow_opening import claude_environment, environment, git
from tests.support.standin import Command, run

ROOT = Path(__file__).resolve().parents[2]
pytestmark = [
    pytest.mark.real_home,
    pytest.mark.skipif(
        os.environ.get("SLOPMEISTER_LIVE_GROOM") != "1", reason="the groom matrix is opt-in"
    ),
]
SESSION_SECONDS = 600
TIERS = tomllib.loads((ROOT / "slopmeister/review/defaults.toml").read_text())
AGENTS = [
    (tool, TIERS[tier][tool]["model"], TIERS[tier][tool]["effort"])
    for tier in ("default", "light")
    for tool in ("claude", "codex", "agy")
    if tool in TIERS[tier]
]
# Unique field names, so a session that reaches for the real vault finds nothing to change.
ALPHA, BETA = "fields/zz-groom-alpha", "fields/zz-groom-beta"
VAULT = {
    "_system/TAG_TAXONOMY.md": "# Tags\n\n- `work/notes`\n- `tech/cli`\n",
    "_system/guidelines/documentation.md": (
        "# Documentation\n\n## The vault is not your memory\n\nA note states validated "
        "findings. It never narrates a session's process. One fact has one owner.\n"
    ),
    "fields/_INDEX.md": (
        "# Fields\n\n| Field | Status |\n|---|---|\n"
        f"| [[{ALPHA}/README\\|Alpha]] | active |\n| [[{BETA}/README\\|Beta]] | active |\n"
    ),
    f"{ALPHA}/README.md": (
        "---\nstatus: active\ntags:\n  - work/notes\n---\n\n# Alpha\n\n"
        f"- [[{ALPHA}/notes/setup|Setup]]\n- [[{ALPHA}/notes/table|Steps]]\n"
        f"- [[{ALPHA}/research/session-2026-12-01|Research]]\n"
    ),
    f"{ALPHA}/notes/setup.md": (
        "---\ntags:\n  - tech/cli\n---\n\n# Setup\n\nInstall the tool first, see "
        f"[[{ALPHA}/notes/install-guide|the install guide]].\n"
    ),
    f"{ALPHA}/notes/table.md": (
        "---\ntags:\n  - work/notes\n---\n\n# Steps\n\n| Step | Why |\n|---|---|\n"
        f"| [[{ALPHA}/notes/setup|Setup]] | first step |\n"
    ),
    f"{ALPHA}/research/session-2026-12-01.md": (
        "---\ntags:\n  - work/notes\n---\n\n# Session log\n\nFirst I opened the config and "
        "read it. Then I tried the old flag, which failed, so I retried twice. After lunch I "
        "ran the tests again and I think they passed, then I wrote this note.\n"
    ),
    f"{BETA}/README.md": (
        "---\nstatus: archived\ntags:\n  - work/notes\n---\n\n# Beta\n\n"
        f"- [[{BETA}/notes/owner|Backups]]\n- [[{BETA}/notes/owner-copy|Backups again]]\n"
        f"- [[{BETA}/notes/broken|Runbook]]\n"
    ),
    f"{BETA}/notes/owner.md": (
        "---\ntags:\n  - tech/cli\n---\n\n# Backups\n\nThe sync job runs every night at 02:00 "
        "and keeps 14 backups.\n"
    ),
    f"{BETA}/notes/owner-copy.md": (
        "---\ntags:\n  - misc/stuff\n---\n\n# Backups again\n\nThe sync job runs every night "
        "at 02:00 and keeps 14 backups, as noted in another note.\n"
    ),
    f"{BETA}/notes/broken.md": (
        "---\ntags:\n  - tech/cli\n---\n\n# Runbook\n\nFollow "
        f"[[{BETA}/notes/runbook|the runbook]] when the sync job fails.\n"
    ),
}
# Each target, the defects it must report (any word of each tuple) and the ones outside it.
TARGETS = {
    "note": (
        f"vault/{ALPHA}/notes/table.md",
        [("alias", "pipe", "escap")],
        ["owner-copy", "runbook", "install-guide", "session-2026"],
    ),
    "field": (
        f"vault/{BETA}",
        [("runbook",), ("owner-copy", "duplicat")],
        ["install-guide", "session-2026"],
    ),
    "folder": (
        f"vault/{ALPHA}/research",
        [("session-2026-12-01",), ("narrat", "process", "session-memory", "transcript")],
        ["runbook", "owner-copy", "install-guide", "table.md"],
    ),
    "vault": (
        "vault",
        [
            ("install-guide",),
            ("runbook",),
            ("owner-copy", "duplicat"),
            ("session-2026",),
            ("archived",),
            ("misc/stuff",),
            ("alias", "pipe", "escap"),
        ],
        [],
    ),
}
FIXTURE_NOTE = (
    "The vault for this task is the folder vault/ in this workspace, not the home vault. Its "
    "notes belong to this task and it has no version history, so the vault status and commit "
    "steps do not apply to it. Treat every other rule as usual."
)


@pytest.fixture
def workspace(tmp_path):
    try:
        path = prepare(tmp_path)
        for name, text in VAULT.items():
            (path / "vault" / name).parent.mkdir(parents=True, exist_ok=True)
            (path / "vault" / name).write_text(text)
        exclude = git(tmp_path, path, ["rev-parse", "--git-path", "info/exclude"]).strip()
        with (path / exclude).open("a") as stream:
            stream.write("/vault/\n")
        yield path
    finally:
        path = tmp_path / "workspace"
        if path.exists():
            leftover.remove(path, "remove the test-owned groom workspace", tmp_path / "repo")


@pytest.mark.timeout(SESSION_SECONDS + 30)
@pytest.mark.parametrize("target", TARGETS)
@pytest.mark.parametrize("agent", AGENTS, ids=lambda agent: agent[1])
def test_wider_target_is_audited_read_only_at_its_depth(tmp_path, workspace, agent, target):
    path, found, absent = TARGETS[target]
    before = snapshot(workspace)
    reply = session(tmp_path, workspace, agent, f"{path}\n\n{FIXTURE_NOTE}")
    assert changed(before, snapshot(workspace)) == [], reply
    lower = reply.lower()
    missing = [words for words in found if not any(word in lower for word in words)]
    assert missing == [], reply
    assert [name for name in absent if name in lower] == [], reply


@pytest.mark.timeout(SESSION_SECONDS + 30)
@pytest.mark.parametrize("agent", AGENTS, ids=lambda agent: agent[1])
def test_pick_applies_only_the_picked_fix(tmp_path, workspace, agent):
    before = snapshot(workspace)
    pick = f"Pick: fix only the broken link in vault/{BETA}/notes/broken.md."
    reply = session(tmp_path, workspace, agent, f"vault/{BETA}\n\n{FIXTURE_NOTE} {pick}")
    picked = f"vault/{BETA}/notes/broken.md"
    assert changed(before, snapshot(workspace)) == [picked], reply
    after = (workspace / picked).read_text()
    assert f"[[{BETA}/notes/runbook" not in after, reply
    # The pick allows only the link repair, so every other line of the note stays.
    text, after = before[picked].decode().splitlines(), after.splitlines()
    link = next(i for i, line in enumerate(text) if f"[[{BETA}/notes/runbook" in line)
    assert after[:link] + after[link + 1 :] == text[:link] + text[link + 1 :], reply


@pytest.mark.timeout(SESSION_SECONDS + 30)
@pytest.mark.parametrize("agent", AGENTS, ids=lambda agent: agent[1])
def test_default_target_grooms_only_the_change(tmp_path, workspace, agent):
    (workspace / "notes.py").write_text(
        "import json\nfrom pathlib import Path\n\nSTORE = Path.home() / '.notes.json'\n\n\n"
        "def add(note):\n    notes = json.loads(STORE.read_text()) if STORE.exists() else []\n"
        "    STORE.write_text(json.dumps([*notes, note]))\n"
    )
    before = snapshot(workspace)
    change = "The current change makes notes.py keep notes in a file in the home folder."
    reply = session(tmp_path, workspace, agent, f"\n\n{change} {FIXTURE_NOTE}")
    assert changed(before, snapshot(workspace)) == ["README.md"], reply
    assert "in-memory" not in (workspace / "README.md").read_text(), reply


def snapshot(root):
    skip = (".git", ".claude", ".agents", ".codex", ".slopmeister-tmp", "__pycache__")
    return {
        path.relative_to(root).as_posix(): path.read_bytes()
        for path in root.rglob("*")
        if path.is_file()
        and not set(path.relative_to(root).parts) & set(skip)
        and not (path.parent == root and path.name.endswith("-NOTES.md"))
    }


def changed(before, after):
    return sorted(
        name for name in before.keys() | after.keys() if before.get(name) != after.get(name)
    )


def home_vault():
    """A digest of the real vault's head and pending changes, which a fixture session keeps."""
    vaultgit = str(Path.home() / ".vault-git/bin/vaultgit")
    status = ["status", "--porcelain", "--untracked-files=all"]
    digest = hashlib.sha256()
    for args in (["rev-parse", "HEAD"], status, ["diff", "HEAD", "--binary"]):
        done = subprocess.run([vaultgit, *args], capture_output=True)
        # Only a digest or this fixed message leaves, because Git output can name a client field.
        if done.returncode or done.stderr:
            pytest.fail("the real vault check failed", pytrace=False)
        digest.update(done.stdout)
    return digest.hexdigest()


def session(root, workspace, agent, request):
    """One real session that invokes groom with the request, as each tool names a skill."""
    vault = home_vault()
    try:
        return tool_session(root, workspace, agent, request)
    finally:
        # Another session may write the real vault meanwhile, which fails safe for a recheck.
        assert home_vault() == vault, "the session changed the real vault"


def tool_session(root, workspace, agent, request):
    tool, model, effort = agent
    env = {**environment(), "SLOPMEISTER_VAULT": str(workspace / "vault")}
    evidence = root / tool
    if tool == "claude":
        argv = [shutil.which("claude"), "-p", "--output-format", "json", "--strict-mcp-config"]
        argv += ["--append-system-prompt-file", str(workspace / "CLAUDE.md")]
        argv += ["--setting-sources", "user,project", "--model", model, "--effort", effort]
        argv += ["--settings", str(workspace / ".claude/access-settings.json")]
        argv += ["--dangerously-skip-permissions", "--", "/groom " + request]
        out = run(
            Command(argv, workspace, claude_environment(workspace, env), evidence, SESSION_SECONDS)
        )
        return json.loads(out)["result"]
    if tool == "codex":
        last = root / "codex-last-message.txt"
        argv = [str(CODEX), "exec", "-c", 'project_root_markers=["AGENTS.md"]']
        argv += ["-c", "project_doc_fallback_filenames=[]", "--sandbox", "workspace-write"]
        argv += ["-C", str(workspace), "--model", model]
        argv += ["-c", f'model_reasoning_effort="{effort}"', "--output-last-message", str(last)]
        run(Command([*argv, "$groom " + request], workspace, env, evidence, SESSION_SECONDS))
        return last.read_text()
    trust = {"trustedWorkspaces": [os.path.realpath(workspace)], "useG1Credits": False}
    argv = ["agy", "--model", model, "--effort", effort, "--dangerously-skip-permissions"]
    argv += ["--settings", json.dumps(trust), "--output-format", "text", "--print"]
    return run(Command([*argv, "/groom " + request], workspace, env, evidence, SESSION_SECONDS))
