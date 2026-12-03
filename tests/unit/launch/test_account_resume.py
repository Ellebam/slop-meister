import json
from pathlib import Path
import socket
import subprocess
import uuid

import pytest

from slopmeister.launch import account_resume, cli, report
from slopmeister.launch.model import Delivery, Launch, Stop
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


def test_status_separates_full_launch_lines_from_plain_resumes(tmp_path, monkeypatch, capsys):
    full, plain = (_workspace(tmp_path, n) for n in ("full", "plain"))
    codex = _workspace(tmp_path, "codex", "codex")
    settings = full / ".claude/access-settings.json"
    # A kickoff that names the settings flag must not make a plain resume look configured.
    forged = f"claude --resume x -- see --settings {plain}/.claude/access-settings.json now"
    launched = f"claude -n full --settings {settings} --dangerously-skip-permissions -- hi"
    rows = [(1, "claude", full, launched), (2, "claude", plain, forged)]
    rows += [(3, "codex", codex, "codex --no-daemon"), (4, "claude", tmp_path, "claude --resume y")]
    _census(monkeypatch, rows)
    assert account_resume.main(["status", "--json"]) == 0
    assert json.loads(capsys.readouterr().out) == {
        "sessions": [
            {"workspace": str(full), "launchConfiguration": "healthy"},
            {"workspace": str(plain), "launchConfiguration": "needs-redispatch"},
        ]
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


def _recovery(workspace):
    launch = Launch("example-client", "worker", "", tool="claude")
    launch.wt = launch.claude_wt = workspace
    launch.resume = launch_identity.read(workspace, "claude")["session_id"]
    return launch


def test_recovery_spares_every_agent_but_the_stopped_conversation(tmp_path, monkeypatch):
    workspace = _workspace(tmp_path, "worker")
    launch = _recovery(workspace)
    others = [
        (7, "claude", workspace, "claude --effort medium"),
        (7, "claude", workspace / "sub", f"claude --effort medium --resume {uuid.uuid4()}"),
        (7, "codex", workspace, f"codex --resume {launch.resume}"),
    ]
    for other in others:
        _census(monkeypatch, [other])
        with pytest.raises(Stop) as refused:
            cli._spared(launch)
        assert "another agent runs" in refused.value.text
    for admitted in ([], [(7, "claude", workspace, f"claude --resume {launch.resume}")]):
        _census(monkeypatch, admitted)
        cli._spared(launch)


def test_recovery_checks_the_workspace_after_the_preflight(tmp_path, monkeypatch):
    workspace = _workspace(tmp_path, "worker")
    launch = _recovery(workspace)
    closed = []
    monkeypatch.delenv("PLOT_SESSION_NO_LAUNCH", raising=False)
    stubs = ((cli.workspace, "adopt"), (cli.target, "saved_roles"), (cli, "_stopped"))
    for module, name in stubs:
        monkeypatch.setattr(module, name, lambda launch, **_: None)
    monkeypatch.setattr(cli.closure, "close", closed.append)
    # The operator opens a conversation while the native check runs.
    started = [(7, "claude", workspace, "claude")]
    monkeypatch.setattr(cli.native_check, "check", lambda launch: _census(monkeypatch, started))
    _census(monkeypatch, [])
    with pytest.raises(Stop) as refused:
        cli._redispatch(launch)
    assert "another agent runs" in refused.value.text
    assert closed == []


def test_recovery_records_its_own_stop_over_any_earlier_one(tmp_path, monkeypatch):
    workspace = _workspace(tmp_path, "worker")
    identity = launch_identity.read(workspace, "claude")
    launch = _recovery(workspace)
    # A stop left from an earlier session, or none from a worker prepared before the hook.
    account_resume.write_stop(workspace, {**identity, "session_id": str(uuid.uuid4())})
    _census(monkeypatch, [(7, "claude", workspace, f"claude --resume {launch.resume}")])
    cli._stopped(launch)
    record = json.loads(account_resume.stopped_path(workspace).read_text())
    assert record["session_id"] == launch.resume
    _census(monkeypatch, [])
    assert account_resume.state(workspace) == account_resume.NEEDS


def test_a_process_that_ends_on_sigterm_gets_no_sigkill(tmp_path, monkeypatch):
    workspace = _workspace(tmp_path, "worker")
    session, sent = _hook(monkeypatch, workspace)
    monkeypatch.setattr(occupants, "gone", lambda pid: bool(sent["kills"]))
    account_resume.stop(_event(session))
    assert sent["kills"] == [account_resume.signal.SIGTERM]


@pytest.mark.parametrize(
    ("route", "bots", "expected"),
    [
        ("bot:Lead", None, (None, "bot:Lead")),
        ("bot:Lead", "agent-host", (None, "bot:Lead")),
        ("agent-host:bot:Lead", None, ("agent-host", "bot:Lead")),
        ("", "this-host", (None, "bot:Dispatcher")),
        (None, "agent-host", ("agent-host", "bot:Dispatcher")),
    ],
)
def test_recovery_owner_takes_the_saved_route_or_the_bots_host(
    tmp_path, monkeypatch, route, bots, expected
):
    """Bug: a worker on a machine that runs its own bots mails them through another host."""
    monkeypatch.setattr(account_resume.Path, "home", lambda: tmp_path)
    folder = tmp_path / ".config/slopmeister"
    folder.mkdir(parents=True, mode=0o700)
    folder.parent.chmod(0o700)
    (folder / "host").write_text("this-host\n")
    if bots:
        group = {"bots": {"hosts": {bots: {}}}}
        (folder / "hosts.json").write_text(json.dumps({"all": {"children": group}}))
    for item in folder.iterdir():
        item.chmod(0o600)
    assert account_resume.owner(route) == expected


def test_a_hosts_file_under_a_folder_another_account_can_write_selects_no_recipient(
    tmp_path, monkeypatch
):
    """Bug: a hosts file in a group-writable folder chose which machine received the worker's
    host, workspace and session ID, although the board client refuses that folder."""
    monkeypatch.setattr(account_resume.Path, "home", lambda: tmp_path)
    folder = tmp_path / ".config/slopmeister"
    folder.mkdir(parents=True)
    folder.parent.chmod(0o700)
    (folder / "host").write_text("this-host\n")
    group = {"bots": {"hosts": {"agent-host": {}}}}
    (folder / "hosts.json").write_text(json.dumps({"all": {"children": group}}))
    for item in folder.iterdir():
        item.chmod(0o600)
    folder.chmod(0o770)
    with pytest.raises(
        ValueError, match=f"^unsafe hosts file, another account can write {folder}$"
    ):
        account_resume.owner(None)


def test_a_stop_stays_reported_until_the_launcher_confirms_a_new_start(tmp_path, monkeypatch):
    workspace = _workspace(tmp_path, "worker")
    session = launch_identity.read(workspace, "claude")["session_id"]
    account_resume.write_stop(workspace, launch_identity.read(workspace, "claude"))
    _census(monkeypatch, [])
    needs = [{"workspace": str(workspace), "launchConfiguration": "needs-redispatch"}]
    assert (
        account_resume.sessions() == needs and account_resume.state(workspace) == "needs-redispatch"
    )
    settings = workspace / ".claude/access-settings.json"
    _census(
        monkeypatch, [(7, "claude", workspace, f"claude --resume {session} --settings {settings}")]
    )
    assert account_resume.state(workspace) == "healthy"
    # A record left for an earlier conversation reports nothing.
    launch_identity.write(workspace, ("worker", "claude", str(uuid.uuid4())))
    _census(monkeypatch, [])
    assert account_resume.sessions() == [] and account_resume.state(workspace) == "absent"
    # A gone workspace cannot be redispatched, so its record reports nothing either.
    launch_identity.write(workspace, ("worker", "claude", session))
    assert account_resume.state(workspace) == "needs-redispatch"
    workspace.rename(workspace.with_name("moved"))
    assert account_resume.sessions() == []
    workspace.mkdir()
    account_resume.clear(workspace)
    assert not account_resume.stopped_path(workspace).exists()


@pytest.mark.parametrize(
    "saved", ['{"manager_run": "bot:Lead"', "[]", '{"manager_run": "run_abc"}']
)
def test_an_unreadable_launch_record_mails_no_fallback_owner(tmp_path, monkeypatch, saved):
    """Bug: a truncated record or an earlier Run route sent the worker's mail to the dispatcher."""
    workspace = _workspace(tmp_path, "worker")
    (workspace / "state.json").write_text(saved)
    monkeypatch.setattr(account_resume, "state_directory", lambda workspace: (workspace, True))
    monkeypatch.setattr(account_resume.Path, "home", lambda: tmp_path)
    monkeypatch.setenv("ORCA_TERMINAL_HANDLE", "term_hook")
    monkeypatch.setattr(
        account_resume.prompt_remote, "_orca", lambda *a, **k: pytest.fail("mailed")
    )
    assert account_resume.notify(workspace, {"task": "worker", "session_id": "s"}) is False
