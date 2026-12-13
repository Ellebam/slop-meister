"""Tests for manager comm_bot subcommands (bot-reply, bot-ask-board) and roster/notes guards."""

import json
import os
from pathlib import Path
import shlex
import stat
import subprocess
import sys

from slopmeister.session import board, comm, comm_bot

ROOT = Path(__file__).resolve().parents[3]
SCRIPT = ROOT / "src" / "skills" / "plot-session" / "scripts" / "comm.py"


def _write_fake_orca(tmp_path: Path, body: str) -> Path:
    binary = tmp_path / "fake-orca"
    binary.write_text("#!/usr/bin/env python3\n" + body)
    binary.chmod(stat.S_IRWXU)
    return binary


def _run_comm(cwd: Path, fake_orca: Path, args: list[str], *, stdin: str = "") -> tuple[int, dict]:
    env = {
        "PATH": os.environ.get("PATH", ""),
        "HOME": str(cwd),
        "PLOT_SESSION_ORCA": str(fake_orca),
    }
    proc = subprocess.run(
        [sys.executable, str(SCRIPT), *args],
        cwd=cwd,
        env=env,
        input=stdin,
        text=True,
        capture_output=True,
        timeout=15,
        check=False,
    )
    return proc.returncode, json.loads(proc.stdout)


def _write_roster(tmp_path: Path, entries: list[dict]) -> Path:
    roster = tmp_path / "roster.json"
    roster.write_text(json.dumps({"owner": {"run": "bot:Lead"}, "workers": entries}))
    roster.chmod(0o600)
    return roster


def _roster_orca(tmp_path: Path, log_path: Path) -> Path:
    return _write_fake_orca(
        tmp_path,
        f"""
import json, sys
args = sys.argv[1:]
if args[:2] == ["terminal", "list"]:
    ws = args[args.index("--worktree") + 1].removeprefix("path:")
    terms = {{
        "/work/w1": [{{"handle": "term_w1", "worktreePath": "/work/w1"}}],
        "/work/local1": [{{"handle": "term_local1", "worktreePath": "/work/local1"}}],
    }}.get(ws, [])
    print(json.dumps({{"ok": True, "result": {{"terminals": terms, "truncated": False}}}}))
elif args[:2] == ["orchestration", "run-show"]:
    rid = args[args.index("--id") + 1]
    coord = "term_local1" if rid == "run_local1" else "term_other"
    run = {{"id": rid, "coordinator_handle": coord, "legacy": 0}}
    print(json.dumps({{"ok": True, "result": {{"run": run}}}}))
else:
    body = sys.stdin.read()
    with open({str(log_path)!r}, "a") as fh:
        fh.write(json.dumps({{"args": args, "body": body}}) + "\\n")
    res = {{"message": {{"id": "msg_r1"}}, "mutation": {{"requestId": "req_r1"}}}}
    print(json.dumps({{"ok": True, "result": res}}))
""",
    )


def test_bot_reply_keyed_notes_replace_and_no_oversize_truncation(tmp_path: Path) -> None:
    log_path = tmp_path / "calls.jsonl"
    fake = _roster_orca(tmp_path, log_path)
    notes = tmp_path / "Lead-NOTES.md"
    notes.write_text("# Lead notes\n- [w1:state] old line\n")
    roster = _write_roster(
        tmp_path, [{"host": "agent-host", "workspace": "/work/w1", "session": ""}]
    )

    common = [
        "--host",
        "agent-host",
        "--workspace",
        "/work/w1",
        "--roster",
        str(roster),
        "--to",
        "term_w1",
    ]
    rc1, out1 = _run_comm(
        tmp_path,
        fake,
        [
            "bot-reply",
            *common,
            "--subject",
            "Go",
            "--body",
            "Proceed",
            "--note-file",
            str(notes),
            "--note-key",
            "w1:state",
            "--note",
            "replied step 2",
        ],
    )
    assert rc1 == 0 and out1["ok"] is True and out1["sent"] is True
    assert out1["request_id"] == "req_r1" and out1["note_updated"] is True

    rc2, out2 = _run_comm(
        tmp_path,
        fake,
        [
            "bot-reply",
            *common,
            "--subject",
            "Go 2",
            "--body",
            "Step 3",
            "--note-file",
            str(notes),
            "--note-key",
            "w1:state",
            "--note",
            "replied step 3",
        ],
    )
    assert rc2 == 0 and out2["note_updated"] is True
    lines = [line for line in notes.read_text().splitlines() if line.startswith("- [w1:state] ")]
    assert lines == ["- [w1:state] replied step 3"]
    sent_args = json.loads(log_path.read_text().splitlines()[0])["args"]
    assert "--from" not in sent_args and "--on" in sent_args and "agent-host" in sent_args

    # Existing >8 KB notes must be refused BEFORE replacement so later lines are never truncated.
    oversize = "- [w1:state] " + ("a" * 8200) + "\n- [owner:answer] KEEP-ME\n"
    notes.write_text(oversize)
    rc3, out3 = _run_comm(
        tmp_path,
        fake,
        [
            "bot-reply",
            *common,
            "--subject",
            "Short",
            "--body",
            "hi",
            "--note-file",
            str(notes),
            "--note-key",
            "w1:state",
            "--note",
            "short",
        ],
    )
    assert rc3 == 1 and out3["ok"] is False and out3["sent"] is False
    assert "8192" in out3["error"]
    assert notes.read_text() == oversize


def test_bot_reply_refuses_unrostered_workspace_mismatched_recipient_and_from_header(
    tmp_path: Path,
) -> None:
    log_path = tmp_path / "calls.jsonl"
    fake = _roster_orca(tmp_path, log_path)
    roster = _write_roster(
        tmp_path,
        [
            {"host": "agent-host", "workspace": "/work/w1", "session": ""},
            {"host": "local", "workspace": "/work/local1", "session": ""},
        ],
    )
    cases = [
        [
            "bot-reply",
            "--host",
            "agent-host",
            "--workspace",
            "/work/other",
            "--roster",
            str(roster),
            "--to",
            "term_w1",
            "--subject",
            "S",
            "--body",
            "B",
        ],
        [
            "bot-reply",
            "--host",
            "agent-host",
            "--workspace",
            "/work/w1",
            "--roster",
            str(roster),
            "--to",
            "term_other_worker",
            "--subject",
            "S",
            "--body",
            "B",
        ],
        [
            "bot-reply",
            "--host",
            "local",
            "--workspace",
            "/work/local1",
            "--roster",
            str(roster),
            "--to",
            "run:run_wrong",
            "--subject",
            "S",
            "--body",
            "B",
        ],
        [
            "bot-reply",
            "--host",
            "agent-host",
            "--to",
            "term_w1 on agent-host",
            "--subject",
            "S",
            "--body",
            "B",
        ],
        [
            "bot-reply",
            "--host",
            "agent-host",
            "--to",
            "run:run_123",
            "--subject",
            "S",
            "--body",
            "B",
        ],
    ]
    for argv in cases:
        rc, out = _run_comm(tmp_path, fake, argv)
        assert rc == 1 and out["sent"] is False, (argv, out)
    assert not log_path.exists()

    # Valid local run bound to the rostered workspace succeeds.
    rc_ok, out_ok = _run_comm(
        tmp_path,
        fake,
        [
            "bot-reply",
            "--host",
            "local",
            "--workspace",
            "/work/local1",
            "--roster",
            str(roster),
            "--to",
            "run:run_local1",
            "--subject",
            "S",
            "--body",
            "B",
        ],
    )
    assert rc_ok == 0 and out_ok["sent"] is True


def test_bot_reply_preserves_confirmed_send_when_notes_write_fails(tmp_path: Path) -> None:
    log_path = tmp_path / "calls.jsonl"
    fake = _roster_orca(tmp_path, log_path)
    notes_dir = tmp_path / "locked"
    notes_dir.mkdir(mode=0o700)
    notes = notes_dir / "Lead-NOTES.md"
    notes.write_text("# Lead\n")
    notes_dir.chmod(0o500)
    try:
        rc, out = _run_comm(
            tmp_path,
            fake,
            [
                "bot-reply",
                "--host",
                "agent-host",
                "--to",
                "term_w1",
                "--subject",
                "Go",
                "--body",
                "Proceed",
                "--note-file",
                str(notes),
                "--note-key",
                "w1:state",
                "--note",
                "replied",
            ],
        )
    finally:
        notes_dir.chmod(0o700)
    assert rc == 1
    assert out["ok"] is False
    assert out["sent"] is True
    assert out["message_id"] == "msg_r1"
    assert out["request_id"] == "req_r1"
    assert out["note_updated"] is False
    assert "note_error" in out
    assert len(log_path.read_text().splitlines()) == 1


def _setup_board_fixture(tmp_path: Path, monkeypatch) -> tuple[Path, Path, Path, list[int]]:
    notes_dir = tmp_path / "notes"
    notes_dir.mkdir(mode=0o700)
    notes = notes_dir / "Lead-NOTES.md"
    notes.write_text("# Lead\n")
    fake = _write_fake_orca(
        tmp_path,
        """
import json, sys
sys.stdin.read()
res = {"message": {"id": "msg_b1"}, "mutation": {"requestId": "req_b1"}}
print(json.dumps({"ok": True, "result": res}))
""",
    )
    monkeypatch.setenv("PLOT_SESSION_ORCA", str(fake))
    posted: list[int] = []

    def fake_ask(args, request, name) -> dict:
        assert (args.run, request["op"], name) == ("bot:Lead", "post", "local")
        assert (args.config, args.environment) == ("board.json", "mac")
        num = 42 + len(posted)
        posted.append(num)
        return {"number": num, "url": f"http://127.0.0.1:8787/#{num}"}

    # Bug: a replaced `_post` hid that the real one refused the manager's arguments.
    monkeypatch.setattr(board, "_ask", fake_ask)
    qfile = tmp_path / "q.json"
    qfile.write_text(json.dumps({"title": "w1: fork", "options": ["A", "B"]}))
    return notes_dir, notes, qfile, posted


def test_bot_ask_board_validates_before_post_and_keeps_receipt(tmp_path: Path, monkeypatch) -> None:
    _, notes, qfile, posted = _setup_board_fixture(tmp_path, monkeypatch)
    bad_args = comm.build_parser().parse_args(
        shlex.split(
            f"bot-ask-board --run bot:Lead --question-json {qfile} --host local "
            f"--to run:run_w1 --worker-subject 'Fork' --note-file {notes} --note-key w1:board"
        )
    )
    bad_args.note = "line1\nforged"
    try:
        comm_bot.run_bot_ask_board(bad_args)
    except comm_bot.comm_wire.CommError:
        pass
    else:
        raise AssertionError("expected multiline --note to fail")
    assert posted == []

    good_args = comm.build_parser().parse_args(
        shlex.split(
            f"bot-ask-board --run bot:Lead --question-json {qfile} --host local --to run:run_w1 "
            "--worker-subject 'Fork posted' --board local --config board.json --environment mac "
            f"--note-file {notes} --note-key w1:board --note 'waiting for choice'"
        )
    )
    code, out = comm_bot.run_bot_ask_board(good_args)
    assert code == 0 and out["ok"] is True and out["number"] == 42
    assert out["board"] == "local" and out["sent"] is True and out["send_request_id"] == "req_b1"
    expected = "- [w1:board] Board #42 (local) http://127.0.0.1:8787/#42 | waiting for choice"
    assert expected in notes.read_text()


def test_bot_ask_board_preserves_receipt_when_notes_write_fails(
    tmp_path: Path, monkeypatch
) -> None:
    notes_dir, notes, qfile, _ = _setup_board_fixture(tmp_path, monkeypatch)
    cmd = (
        f"bot-ask-board --run bot:Lead --question-json {qfile} --host local --to run:run_w1 "
        "--worker-subject 'Fork posted' --board local --config board.json --environment mac "
        f"--note-file {notes} --note-key w1:board --note 'waiting'"
    )
    args = comm.build_parser().parse_args(shlex.split(cmd))
    notes_dir.chmod(0o500)
    try:
        code, out = comm_bot.run_bot_ask_board(args)
    finally:
        notes_dir.chmod(0o700)
    assert code == 1 and out["ok"] is False and out["number"] == 42 and out["board"] == "local"
    assert out["sent"] is True and out["send_request_id"] == "req_b1"
    assert out["note_updated"] is False and "note_error" in out
