"""Account recovery stops one conversation, keeps its record and mails only a trusted owner."""

import json
import uuid

import pytest

from slopmeister.launch import account_resume, cli, closure
from slopmeister.launch.model import Launch, Stop
from slopmeister.session import launch_identity, remote_ssh
from slopmeister.threads import occupants
from tests.unit.launch.test_account_resume import _census, _event, _hook, _workspace


def _recovery(workspace):
    launch = Launch("example-client", "worker", "", tool="claude")
    launch.wt = launch.claude_wt = workspace
    launch.resume = launch_identity.read(workspace, "claude")["session_id"]
    return launch


def test_recovery_keeps_a_legacy_stop_record_for_an_aliased_workspace(tmp_path, monkeypatch):
    workspace = _workspace(tmp_path, "worker")
    alias = tmp_path / "alias"
    alias.symlink_to(tmp_path, target_is_directory=True)
    identity = launch_identity.read(workspace, "claude")
    stopped = account_resume.write_stop(alias / workspace.name, identity)
    assert stopped["workspace"] == str(workspace)
    stopped["workspace"] = str(alias / workspace.name)
    account_resume.stopped_path(workspace).write_text(json.dumps(stopped))
    _census(monkeypatch, [])

    assert account_resume.state(alias / workspace.name) == account_resume.NEEDS
    assert account_resume.sessions() == [
        {"workspace": str(workspace), "launchConfiguration": account_resume.NEEDS}
    ]


def test_recovery_spares_every_agent_but_the_stopped_conversation(tmp_path, monkeypatch):
    workspace = _workspace(tmp_path, "worker")
    launch = _recovery(workspace)
    alias = tmp_path / "parent alias"
    alias.symlink_to(tmp_path, target_is_directory=True)
    settings = alias / workspace.name / ".claude/access-settings.json"
    others = [
        (7, "claude", workspace, "claude --effort medium"),
        (7, "claude", workspace / "sub", f"claude --effort medium --resume {uuid.uuid4()}"),
        (7, "codex", workspace, f"codex --resume {launch.resume}"),
        (7, "claude", workspace, f"claude --resume {launch.resume} --settings {settings}"),
    ]
    for other in others:
        _census(monkeypatch, [other])
        with pytest.raises(Stop) as refused:
            closure._select(closure.Closure(launch))
        assert "another agent runs" in refused.value.text
    for admitted in ([], [(7, "claude", workspace, f"claude --resume {launch.resume}")]):
        _census(monkeypatch, admitted)
        closure._select(closure.Closure(launch))


def test_recovery_checks_the_workspace_after_the_preflight(tmp_path, monkeypatch):
    workspace = _workspace(tmp_path, "worker")
    launch = _recovery(workspace)
    closed = []
    monkeypatch.delenv("PLOT_SESSION_NO_LAUNCH", raising=False)
    stubs = ((cli.workspace, "adopt"), (cli.target, "saved_roles"), (cli, "_stopped"))
    for module, name in stubs:
        monkeypatch.setattr(module, name, lambda launch, **_: None)
    monkeypatch.setattr(closure, "_handle", closed.append)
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
    # The test account's own group counts as shared here, so a group-writable folder is unsafe.
    monkeypatch.setattr(remote_ssh, "_private_group", lambda gid: False)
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
