import json
from pathlib import Path
import socket
import subprocess
import uuid

import pytest

from slopmeister.launch import account_resume, report
from slopmeister.launch.model import Delivery, Launch
from slopmeister.session import hosts, launch_identity
from slopmeister.threads import occupants


def _workspace(tmp_path, name, tool="claude"):
    workspace = tmp_path / name
    workspace.mkdir()
    launch_identity.write(workspace, (name, tool, str(uuid.uuid4())))
    return workspace.resolve()


def _census(monkeypatch, rows):
    """rows: (pid, kind, cwd, argv); every census process keeps its identity."""
    found = [
        occupants.Process(pid, kind, "?", f"sig{pid}", str(cwd), True, False)
        for pid, kind, cwd, _ in rows
    ]
    argv = {pid: text for pid, _, _, text in rows}
    monkeypatch.setattr(occupants, "processes", lambda root, name: found)
    monkeypatch.setattr(occupants, "process_text", lambda pid, fields: argv[pid])
    monkeypatch.setattr(occupants, "signature", lambda pid: f"sig{pid}")


def test_status_separates_full_launch_lines_from_plain_resumes_and_lists_codex_workers(
    tmp_path, monkeypatch, capsys
):
    full, plain = (_workspace(tmp_path, n) for n in ("full", "plain"))
    codex, resumed = (_workspace(tmp_path, n, "codex") for n in ("codex", "resumed"))
    alias = tmp_path / "parent alias"
    alias.symlink_to(tmp_path, target_is_directory=True)
    settings = alias / full.name / ".claude/access-settings.json"
    # A kickoff that names the settings flag must not make a plain resume look configured.
    forged = f"claude --resume x -- see --settings {plain}/.claude/access-settings.json now"
    _census(
        monkeypatch,
        [
            (
                1,
                "claude",
                full,
                f"claude -n full --settings {settings} --dangerously-skip-permissions -- hi",
            ),
            (2, "claude", plain, forged),
            (3, "codex", codex, "/opt/codex/codex --no-daemon -C x -- hi"),
            (4, "claude", tmp_path, "claude --resume y"),
            # A redispatch preflight runs beside the worker and is no second launch.
            (5, "codex", codex, "codex --dangerously-bypass-approvals-and-sandbox app-server"),
            # A review child of the other tool is no worker of its workspace.
            (6, "codex", full, "codex --no-daemon"),
            (7, "claude", codex, f"claude --settings {codex}/.claude/access-settings.json"),
            # The launch report prints this line to resume a Codex worker by hand.
            (8, "codex", resumed, f"/opt/codex/codex resume {uuid.uuid4()} --no-daemon -C x"),
            # A prompt that quotes a launch line is no launch line.
            (9, "codex", codex, "/opt/codex/codex exec Review /opt/bin/codex --no-daemon -C x"),
            (10, "codex", codex, "codex exec Review /opt/bin/codex --no-daemon -C x"),
        ],
    )
    # The census reads other sessions' identities, so the caller's own Codex thread is no check.
    monkeypatch.setenv("CODEX_THREAD_ID", str(uuid.uuid4()))
    assert account_resume.main(["status", "--json"]) == 0
    assert json.loads(capsys.readouterr().out) == {
        "sessions": [
            {"workspace": str(full), "launchConfiguration": "healthy"},
            {"workspace": str(plain), "launchConfiguration": "needs-redispatch"},
            {"workspace": str(codex), "launchConfiguration": "healthy"},
            {"workspace": str(resumed), "launchConfiguration": "healthy"},
        ]
    }


def test_account_resume_outside_workspace_status(tmp_path, monkeypatch, capsys):
    workspace = _workspace(tmp_path, "worker")
    session = launch_identity.read(workspace, "claude")["session_id"]
    outside = tmp_path / "home"
    _census(
        monkeypatch,
        [
            (1, "claude", outside, f"/opt/bin/claude --resume={session}"),
            (2, "claude", outside, f'claude -p "review --resume {session}"'),
            (3, "claude", outside, f"claude --resume {uuid.uuid4()}"),
        ],
    )
    assert account_resume.main(["status", "--json"]) == 0
    assert json.loads(capsys.readouterr().out) == {
        "sessions": [{"workspace": str(workspace), "launchConfiguration": account_resume.NEEDS}]
    }


def test_status_skips_a_reused_pid_and_fails_on_an_incomplete_census(tmp_path, monkeypatch, capsys):
    workspace = _workspace(tmp_path, "worker")
    _census(monkeypatch, [(5, "claude", workspace, "claude --resume z")])
    monkeypatch.setattr(occupants, "signature", lambda pid: "another process")
    assert account_resume.sessions() == []

    def broken(root, name):
        raise occupants.CensusError("cannot complete ps inspection")

    monkeypatch.setattr(occupants, "processes", broken)
    assert account_resume.main(["status", "--json"]) == 1
    assert capsys.readouterr().out == ""
    assert account_resume.main(["status"]) == 2


STRIPPED = 100


def _hook(monkeypatch, workspace, process=None):
    """A hook whose parent, PID 100, is a stripped Claude restart unless `process` changes its
    argv, comm or cwd. Returns the session, the signals and the mails."""
    session = launch_identity.read(workspace, "claude")["session_id"]
    process = {"args=": f"claude --effort medium --resume {session}", "comm=": "claude"} | (
        process or {}
    )
    monkeypatch.setenv("CLAUDE_PROJECT_DIR", str(workspace))
    monkeypatch.setenv("ORCA_TERMINAL_HANDLE", "term_hook")
    monkeypatch.delenv("SLOPMEISTER_SESSION_WORKSPACE", raising=False)
    monkeypatch.setattr(account_resume.os, "getppid", lambda: STRIPPED)
    monkeypatch.setattr(occupants, "parents", lambda: {STRIPPED: 1})
    monkeypatch.setattr(occupants, "process_text", lambda pid, fields: process[fields])
    monkeypatch.setattr(occupants, "cwd", lambda pid: process.get("cwd", str(workspace)))
    monkeypatch.setattr(occupants, "signature", lambda pid: "sig")
    monkeypatch.setattr(account_resume, "_manager_run", lambda workspace: None)
    monkeypatch.setattr(occupants, "gone", lambda pid: False)
    monkeypatch.setattr(account_resume.time, "sleep", lambda seconds: None)
    clock = iter(range(0, 1000, 3))
    monkeypatch.setattr(account_resume.time, "monotonic", lambda: next(clock))
    sent = {"kills": [], "mails": []}
    monkeypatch.setattr(account_resume.os, "kill", lambda pid, number: sent["kills"].append(number))
    monkeypatch.setattr(account_resume.signal, "signal", lambda number, handler: None)

    def orca(*args, stdin="", env=None):
        sent["mails"].append((args, stdin))
        sent["env"] = env
        return {"messageId": "msg_1"}

    monkeypatch.setattr(account_resume.prompt_remote, "_orca", orca)
    return session, sent


def _event(session, source="resume", event="SessionStart"):
    return json.dumps({"hook_event_name": event, "source": source, "session_id": session}).encode()


@pytest.mark.parametrize("alias", ["worker-alias", None])
def test_stop_ends_a_stripped_resume_records_it_and_mails_the_owner(
    tmp_path, monkeypatch, capsys, alias
):
    workspace = _workspace(tmp_path, "worker")
    # Bug: the mail named the device hostname, which peer mail must never carry.
    if alias:
        label = Path.home() / hosts.HOST_ALIAS
        label.parent.mkdir(parents=True, exist_ok=True)
        label.write_text(alias + "\n")
        label.chmod(0o600)
    # Criterion 5: the stop never needs the account's credentials.
    credentials = tmp_path / "home-claude/.credentials.json"
    credentials.parent.mkdir()
    credentials.write_text("{}")
    credentials.chmod(0)
    session, sent = _hook(monkeypatch, workspace)
    # An inherited paired-host selector must not carry the local owner's mail to another host.
    monkeypatch.setenv("ORCA_ENVIRONMENT", "paired")
    assert account_resume.stop(_event(session)) == 0
    assert "ORCA_ENVIRONMENT" not in sent["env"] and "ORCA_TERMINAL_HANDLE" in sent["env"]
    assert sent["kills"] == [account_resume.signal.SIGTERM, account_resume.signal.SIGKILL]
    ((args, body),) = sent["mails"]
    assert args[args.index("--to") + 1] == "bot:Dispatcher" and "--on" not in args
    assert args[args.index("--subject") + 1] == "Account resume stopped"
    assert f"Session: {session}" in body and str(workspace) in body and "grants nothing" in body
    assert ("Host: worker-alias\n" in body) if alias else ("Host:" not in body)
    assert socket.gethostname() not in body
    record = account_resume.stopped_path(workspace)
    assert oct(record.stat().st_mode & 0o777) == "0o600"
    assert json.loads(record.read_text())["session_id"] == session
    assert capsys.readouterr().out == ""


def test_the_orca_call_runs_with_the_environment_it_is_given(monkeypatch):
    """Bug: the recovery mail's local environment never reached the Orca process."""
    seen = {}

    def run(argv, **kwargs):
        seen.update(kwargs)
        return subprocess.CompletedProcess(argv, 0, b'{"ok": true, "result": {}}', b"")

    monkeypatch.setattr(account_resume.prompt_remote, "orca", lambda: "/bin/orca")
    monkeypatch.setattr(account_resume.prompt_remote.subprocess, "run", run)
    assert account_resume.prompt_remote._orca("status", env={"PATH": "/bin"}) == {}
    assert seen["env"] == {"PATH": "/bin"}


SETTINGS = "--settings {workspace}/.claude/access-settings.json"
# Each case: the hook event fields, the environment and the parent process it changes.
NO_STOP = {
    "startup": ({"source": "startup"}, {}, {}),
    "compact": ({"source": "compact"}, {}, {}),
    "another event": ({"hook_event_name": "UserPromptSubmit"}, {}, {}),
    "marker": ({}, {"SLOPMEISTER_SESSION_WORKSPACE": "{workspace}"}, {}),
    "unlaunched": ({}, {"CLAUDE_PROJECT_DIR": "{tmp}"}, {}),
    "codex": ({}, {"CLAUDE_PROJECT_DIR": "{codex}"}, {}),
    "another session": ({"session_id": "{other}"}, {}, {}),
    "configured": ({}, {}, {"args=": "claude --resume {session} " + SETTINGS}),
    "in-session resume": ({}, {}, {"args=": "claude --effort medium"}),
    "kickoff names resume": ({}, {}, {"args=": "claude -- please --resume {session}"}),
    "another cwd": ({}, {}, {"cwd": "{tmp}"}),
    "not claude": ({}, {}, {"comm=": "bash"}),
}


@pytest.mark.parametrize("case", NO_STOP)
def test_stop_leaves_every_other_start_alone(tmp_path, monkeypatch, capsys, case):
    workspace = _workspace(tmp_path, "worker")
    codex = _workspace(tmp_path, "codex", "codex")
    session = launch_identity.read(workspace, "claude")["session_id"]
    names = {"workspace": workspace, "tmp": tmp_path, "codex": codex, "session": session}
    names["other"] = uuid.uuid4()
    event, env, process = (
        {key: value.format(**names) for key, value in part.items()} for part in NO_STOP[case]
    )
    _, sent = _hook(monkeypatch, workspace, process)
    for key, value in env.items():
        monkeypatch.setenv(key, value)
    payload = {"hook_event_name": "SessionStart", "source": "resume", "session_id": session}
    assert account_resume.stop(json.dumps(payload | event).encode()) == 0
    assert sent["kills"] == sent["mails"] == []
    assert not account_resume.stopped_path(workspace).exists()
    assert capsys.readouterr() == ("", "")


@pytest.mark.parametrize("raw", [b"{", b"[]", _event("x") + b" " * account_resume.HOOK_INPUT_LIMIT])
def test_stop_ignores_unreadable_hook_input(tmp_path, monkeypatch, raw):
    _, sent = _hook(monkeypatch, _workspace(tmp_path, "worker"))
    assert account_resume.stop(raw) == 0 and sent["kills"] == []


def test_failed_bookkeeping_still_stops_the_process(tmp_path, monkeypatch, capsys):
    session, sent = _hook(monkeypatch, workspace := _workspace(tmp_path, "worker"))

    def broken(*args, **kwargs):
        raise OSError("disk full")

    monkeypatch.setattr(launch_identity, "replace_bytes", broken)
    account_resume.stop(_event(session))
    assert sent["kills"][0] == account_resume.signal.SIGTERM and sent["mails"] == []
    assert not account_resume.stopped_path(workspace).exists()
    assert "bookkeeping failed: disk full" in capsys.readouterr().err


def test_an_unmailed_stop_still_stops_and_a_reused_pid_gets_no_signal(
    tmp_path, monkeypatch, capsys
):
    session, sent = _hook(monkeypatch, _workspace(tmp_path, "worker"))
    monkeypatch.setattr(account_resume.prompt_remote, "_orca", lambda *a, **k: None)
    # The parent is inspected twice, then a new process holds its PID before the signal.
    signatures = iter(["sig", "sig", "reused"])
    monkeypatch.setattr(occupants, "signature", lambda pid: next(signatures))
    account_resume.stop(_event(session))
    assert sent["kills"] == []
    assert "was not mailed" in capsys.readouterr().err


def test_a_pid_reused_during_the_wait_gets_no_sigkill(tmp_path, monkeypatch):
    session, sent = _hook(monkeypatch, _workspace(tmp_path, "worker"))
    signatures = iter(["sig", "sig", "sig", "reused"])
    monkeypatch.setattr(occupants, "signature", lambda pid: next(signatures))
    account_resume.stop(_event(session))
    assert sent["kills"] == [account_resume.signal.SIGTERM]


def test_a_confirmed_start_ends_the_stop(tmp_path, capsys):
    workspace = _workspace(tmp_path, "worker")
    identity = launch_identity.read(workspace, "claude")
    account_resume.write_stop(workspace, identity)
    launch = Launch("example-client", "worker", "", tool="claude")
    launch.wt = workspace
    report.confirm_identity(launch, Delivery(1, "evidence", identity["session_id"]))
    assert not account_resume.stopped_path(workspace).exists()
    assert "launcher identity: confirmed" in capsys.readouterr().out
