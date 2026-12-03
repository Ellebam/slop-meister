"""Check which Claude records can change the signal and keep version skew fail-open."""

from datetime import datetime
import json
import os
import stat
import subprocess
import sys
import time
from uuid import uuid4

import pytest

from slopmeister.workstation import install, manifest
from tests.support.prompt_notice import ROOT, Worker, request

STATES = ".local/state/slopmeister/prompt-signals"
TURN = "turn"


class Claude:
    def __init__(self, root):
        self.home = root / "home"
        self.home.mkdir()
        for entry in manifest.COMMON:
            if entry.destination.startswith(manifest.OP_LIBRARY + "/"):
                install._write(entry, self.home, root / "backups")
        self.library = self.home / manifest.OP_LIBRARY
        self.session = str(uuid4())
        self.config = self.home / "profile"
        self.config.mkdir()
        project = self.home / ".claude/projects/project"
        project.mkdir(parents=True)
        (self.config / "projects").symlink_to(project.parent, target_is_directory=True)
        self.transcript = self.config / "projects/project" / f"{self.session}.jsonl"
        self.transcript.touch(mode=0o600)
        self.path = self.home / STATES / f"claude-{self.session}.json"
        self.command = ["-m", "slopmeister.session.prompt_signal"]

    def notify(self, kind="Notification", **extra):
        event = {
            "session_id": self.session,
            "hook_event_name": kind,
            "notification_type": "permission_prompt",
            "prompt_id": TURN,
            "transcript_path": str(self.transcript),
            "message": "private prompt content",
        } | extra
        env = {
            "HOME": str(self.home),
            "CLAUDE_CONFIG_DIR": str(self.config),
            "PYTHONPATH": str(self.library),
            "PYTHONPYCACHEPREFIX": os.environ.get("PYTHONPYCACHEPREFIX", ""),
        }
        done = subprocess.run(
            [sys.executable, "-P", "-s", *self.command],
            env=env, input=json.dumps(event), text=True, capture_output=True, check=False,
            timeout=3,
        )  # fmt: skip
        assert (done.returncode, done.stdout, done.stderr) == (0, "", "")

    def append(self, data):
        with self.transcript.open("ab") as stream:
            stream.write(data)

    def row(self, data):
        return json.dumps({"sessionId": self.session, "isSidechain": False} | data).encode() + b"\n"

    def call(self, source="current", tool="call"):
        self.append(
            self.row(
                {
                    "type": "assistant",
                    "uuid": source,
                    "message": {
                        "content": [
                            {"type": "tool_use", "id": tool, "input": {"command": "private action"}}
                        ]
                    },
                }
            )
        )

    def rejection(self, **overrides):
        return self.row(
            {
                "type": "user",
                "promptId": TURN,
                "sourceToolAssistantUUID": "current",
                "toolDenialKind": "user-rejected",
                "toolDenialBeforeRun": True,
                "message": {"content": [{"type": "tool_result", "tool_use_id": "call"}]},
            }
            | overrides
        )

    def signal(self, state):
        data = self.path.read_bytes()
        value = json.loads(data)
        assert 0 < len(data) < 1024
        assert stat.S_IMODE(self.path.stat().st_mode) == 0o600
        assert set(value) == {"session_id", "tool", "state", "since"}
        assert (value["session_id"], value["tool"], value["state"]) == (
            self.session, "claude", state,
        )  # fmt: skip
        assert datetime.fromisoformat(value["since"]).utcoffset().total_seconds() == 0
        return value


@pytest.fixture
def claude(tmp_path):
    client = Claude(tmp_path)
    yield client
    if client.path.exists():
        client.notify("SessionEnd")


def test_only_the_current_complete_main_rejection_clears_wait(claude):
    """An earlier denial in the same turn and another tool's denial cannot clear this prompt."""
    claude.call(source="earlier")
    claude.append(claude.rejection(sourceToolAssistantUUID="earlier"))
    claude.call()
    claude.notify()
    waiting = claude.signal("waiting")
    inode = claude.path.stat().st_ino
    claude.notify()
    claude.notify(notification_type="idle_prompt")
    claude.notify("PostToolBatch", agent_id="subagent")
    for row in (
        claude.rejection(sourceToolAssistantUUID="earlier"),
        claude.rejection(isSidechain=True),
        claude.rejection(sessionId=str(uuid4())),
        claude.rejection(promptId="another turn"),
        claude.rejection(message={"content": [{"type": "tool_result", "tool_use_id": "other"}]}),
        claude.rejection(type="assistant"),
    ):
        claude.append(row)
    claude.append(claude.rejection()[:-1])
    time.sleep(0.5)
    assert claude.signal("waiting") == waiting
    assert claude.path.stat().st_ino == inode
    claude.append(b"\n")
    deadline = time.monotonic() + 4
    while time.monotonic() < deadline:
        if json.loads(claude.path.read_bytes())["state"] == "clear":
            break
        time.sleep(0.05)
    cleared = claude.signal("clear")
    assert cleared["since"] > waiting["since"]
    assert claude.path.stat().st_ino != inode


def test_normal_hooks_clear_and_a_resumed_session_can_wait_again(claude):
    claude.call()
    claude.notify()
    waiting = claude.signal("waiting")
    claude.notify("SessionStart")
    cleared = claude.signal("clear")
    assert cleared["since"] > waiting["since"]
    claude.notify("UserPromptSubmit")
    assert claude.signal("clear") == cleared
    claude.notify()
    assert claude.signal("waiting")["since"] > cleared["since"]
    claude.notify("PostToolBatch")
    claude.signal("clear")


def test_a_slow_signal_write_keeps_its_reader_alive(claude):
    claude.call()
    claude.command = [
        "-c",
        """
import time
from slopmeister.session import prompt_signal

replace = prompt_signal.replace_bytes
def slow_replace(*args):
    time.sleep(0.4)
    replace(*args)

prompt_signal.replace_bytes = slow_replace
prompt_signal.main()
""",
    ]
    claude.notify()
    claude.signal("waiting")
    claude.append(claude.rejection())
    deadline = time.monotonic() + 5
    while json.loads(claude.path.read_bytes())["state"] == "waiting":
        assert time.monotonic() < deadline, "slow publication lost the rejection reader"
        time.sleep(0.05)
    claude.signal("clear")


@pytest.mark.parametrize("unsafe", ["file-link", "project-link", "fifo", "outside", "writable"])
def test_reader_declines_unsafe_transcripts(claude, tmp_path, unsafe):
    claude.call()
    saved = claude.transcript.read_bytes()
    foreign = tmp_path / "alternate"
    foreign.mkdir()
    path = claude.transcript
    if unsafe == "project-link":
        path.parent.rename(foreign / "project")
        path.parent.symlink_to(foreign / "project")
    elif unsafe in {"file-link", "fifo"}:
        path.rename(foreign / path.name)
        if unsafe == "fifo":
            os.mkfifo(path)
        else:
            path.symlink_to(foreign / path.name)
    elif unsafe == "outside":
        path = path.rename(foreign / path.name)
    else:
        path.chmod(0o622)
    claude.notify("SessionStart")
    before = claude.signal("clear")
    claude.notify(transcript_path=str(path))
    assert claude.signal("clear") == before
    if unsafe != "fifo":
        assert path.read_bytes() == saved


def test_writer_preserves_untrusted_state_and_refuses_invalid_input(claude):
    claude.call()
    claude.notify()
    claude.signal("waiting")
    claude.notify("SessionEnd")
    record = claude.path.read_bytes()
    claude.path.chmod(0o644)
    claude.notify()
    assert claude.path.read_bytes() == record
    assert stat.S_IMODE(claude.path.stat().st_mode) == 0o644
    claude.path.chmod(0o600)
    claude.path.write_bytes(b"x" * 1024)
    claude.notify("SessionEnd")
    assert claude.path.read_bytes() == b"x" * 1024
    claude.path.unlink()
    claude.notify(session_id="../escape")
    claude.notify(message="x" * (1024 * 1024))
    assert list(claude.path.parent.iterdir()) == []
    assert not (claude.path.parent.parent / "escape.json").exists()


@pytest.mark.parametrize("tool", ["claude", "codex"])
def test_the_permission_notice_writes_no_wait_signal(tmp_path, tool):
    """The notice only mails the manager bot, Claude's own hooks report the wait."""
    worker = Worker(tmp_path, tool=tool)
    worker.notice(request(hook_event_name="PermissionRequest"))
    assert worker.sent.exists() and not (worker.home / STATES).exists()


@pytest.mark.parametrize("program", ["old", "missing"])
def test_clear_hooks_stay_quiet_and_fail_open_with_old_home_program(tmp_path, program):
    home = tmp_path / "home"
    home.mkdir()
    if program == "old":
        launcher = home / ".local/bin/slopmeister-prompt"
        launcher.parent.mkdir(parents=True)
        launcher.write_text("#!/bin/sh\nprintf output\nprintf error >&2\nexit 2\n")
        launcher.chmod(0o700)
    hooks = json.loads((ROOT / "dist/claude/settings.json").read_bytes())["hooks"]
    checked = set()
    for name, groups in hooks.items():
        commands = [row["command"] for group in groups for row in group["hooks"]]
        for command in (command for command in commands if "slopmeister-prompt state" in command):
            done = subprocess.run(
                ["/bin/sh", "-c", command], env={"HOME": str(home)}, input=b"{}",
                capture_output=True, timeout=3, check=False,
            )  # fmt: skip
            # macOS /bin/sh returns 126 for exec of a missing file, dash returns 127.
            statuses = ({2} if program == "old" else {126, 127}) if name == "Notification" else {0}
            assert done.returncode in statuses
            assert (done.stdout, done.stderr) == (b"", b"")
            checked.add(name)
    assert checked == {
        "Notification", "SessionStart", "SessionEnd", "UserPromptSubmit", "PostToolBatch",
        "Stop", "StopFailure",
    }  # fmt: skip
