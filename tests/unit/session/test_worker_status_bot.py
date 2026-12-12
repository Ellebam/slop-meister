"""A bot manager's binding, its one-time reminder and the stop that removes it."""

from dataclasses import asdict
import json
from unittest.mock import Mock

import pytest

from slopmeister.session import worker_status_read as status
from slopmeister.session import worker_status_watch as watch

NOW = 100 * 60_000


BOT_ID = "3afa9bbc-4c25-4a9d-9c46-a4e2669c572f"
CHAT = "chat-session-1"
REMINDER_ID = "automation-1"


def bot_folder(tmp_path, monkeypatch, folder=".orca/bots/lead", record=BOT_ID):
    home = tmp_path / "home"
    workspace = home / folder
    workspace.mkdir(parents=True)
    data = record if isinstance(record, bytes) else json.dumps({"id": record, "name": "Lead"})
    (workspace / "bot.json").write_bytes(data if isinstance(data, bytes) else data.encode())
    monkeypatch.setenv("HOME", str(home))
    monkeypatch.setenv("ORCA_AGENT_SESSION_ID", CHAT)
    monkeypatch.chdir(workspace)
    return workspace.resolve()


def bot_orca(monkeypatch, bots, chats=None):
    listing = {"bot": "Lead", "chats": [{"id": "c1", "self": True}, {"id": "c2", "self": False}]}

    def read(command):
        if command[1:3] == ["bot", "list"]:
            assert command == ["orca", "bot", "list", "--environment", "local", "--json"]
            if bots is None:
                raise status.ReadError("status command unavailable")
            return {"ok": True, "result": {"bots": bots}}
        assert command == ["orca", "bot", "chats", "--environment", "local", "--all", "--json"]
        return {"ok": True, "result": listing if chats is None else chats}

    monkeypatch.setattr(status, "read_json", read)


def test_bot_owner_verifies_by_its_folder_record_local_bot_and_chat(tmp_path, monkeypatch):
    workspace = bot_folder(tmp_path, monkeypatch)
    paired = {"id": "paired", "name": "Lead", "server": {"name": "linux"}}
    bot_orca(monkeypatch, [paired, {"id": BOT_ID, "name": "Lead"}])
    owner = watch.attached_owner("orca", "bot:Lead")
    assert owner == watch.Owner(str(workspace), CHAT, "bot:Lead")
    assert owner.lease == f"timer-{CHAT}"
    directory = watch.private_directory(workspace)
    assert directory == workspace / ".slopmeister-tmp/worker-watch"
    assert directory.stat().st_mode & 0o777 == 0o700


LEAD = [{"id": BOT_ID, "name": "Lead"}]


@pytest.mark.parametrize(
    ("case", "orca", "message"),
    [
        ("missing", ([{"id": BOT_ID, "name": "Scout"}], None), "bot did not verify"),
        ("paired only", ([{"id": BOT_ID, "name": "Lead", "server": {}}], None), "bot did not"),
        ("failed list", (None, None), "bot did not verify"),
        ("other record", (LEAD, None), "bot did not verify"),
        ("empty record", (LEAD, None), "bot did not verify"),
        ("oversize record", (LEAD, None), "bot did not verify"),
        ("outside bots", (LEAD, None), "watch requires the bot's own folder"),
        ("no chat", (LEAD, None), "watch requires the bot's own chat"),
        ("other bot's chat", (LEAD, {"bot": "Scout", "chats": [{"self": True}]}), "bot did not"),
        ("no own chat", (LEAD, {"bot": "Lead", "chats": [{"self": False}]}), "bot did not verify"),
    ],
)
def test_bot_owner_refuses_without_its_own_local_bot_and_chat(
    tmp_path, monkeypatch, case, orca, message
):
    folder = ".orca/lead" if case == "outside bots" else ".orca/bots/lead"
    record = {
        "other record": "69100400-2b65-4a5c-a571-2da705e9d393",
        "empty record": "",
        "oversize record": json.dumps({"id": BOT_ID}).encode() + b" " * watch.reminder.RECORD_LIMIT,
    }.get(case, BOT_ID)
    workspace = bot_folder(tmp_path, monkeypatch, folder, record)
    if case == "no chat":
        monkeypatch.delenv("ORCA_AGENT_SESSION_ID")
    bot_orca(monkeypatch, *orca)
    with pytest.raises(status.ReadError, match=message):
        watch.attached_owner("orca", "bot:Lead")
    assert not (workspace / ".slopmeister-tmp").exists()


@pytest.mark.parametrize("run", ["run_abc123", "Lead", "mac:bot:Lead"])
def test_a_session_run_never_owns_a_watch(tmp_path, monkeypatch, run):
    """Bug: a retired session manager kept arming the timer with its Run as the owner."""
    workspace = bot_folder(tmp_path, monkeypatch)
    bot_orca(monkeypatch, LEAD)
    with pytest.raises(status.ReadError, match="watch requires a bot address as its owner"):
        watch.attached_owner("orca", run)
    assert not (workspace / ".slopmeister-tmp").exists()


def test_an_armed_timer_starts_through_an_unavailable_ownership_lookup(tmp_path, monkeypatch):
    """Bug: the detached timer repeated the arming check, so one unavailable Orca lookup ended it
    before its retry loop and the manager got no stall notice."""
    workspace = bot_folder(tmp_path, monkeypatch)
    bot_orca(monkeypatch, None)
    monkeypatch.setattr(watch.prompt_record, "orca", lambda: "orca")
    owner = watch.Owner(str(workspace), CHAT, "bot:Lead")
    lease = watch.private_directory(workspace) / owner.lease
    lease.touch()
    started = []
    monkeypatch.setattr(watch, "timer", lambda *args: started.append(args[1]))
    with lease.open() as held:
        args = watch.argparse.Namespace(operation="timer", run="bot:Lead", lease=held.fileno())
        assert watch.command(args) == {} and started == [owner]
    with pytest.raises(status.ReadError, match="bot did not verify"):
        watch.command(watch.argparse.Namespace(operation="watch", run="bot:Lead", member=[]))


@pytest.mark.parametrize(
    ("command", "answer", "expected"),
    [
        ("chats", {"ok": False, "error": {"message": "busy"}}, None),
        ("chats", {"ok": True, "result": "busy"}, None),
        ("chats", {"ok": True, "result": {"bot": "Lead"}}, None),
        ("chats", {"ok": True, "result": {"chats": [{"self": True}]}}, None),
        ("chats", {"ok": True, "result": {"bot": "Scout", "chats": [{"self": True}]}}, False),
        ("chats", {"ok": True, "result": {"bot": "", "chats": [{"self": True}]}}, None),
        ("chats", {"ok": True, "result": {"bot": "Lead", "chats": [None]}}, None),
        ("chats", {"ok": True, "result": {"bot": "Lead", "chats": [{"self": None}]}}, None),
        ("list", {"ok": True, "result": {}}, None),
        ("list", {"ok": True, "result": {"bots": []}}, False),
        ("list", {"ok": True, "result": {"bots": [{"id": BOT_ID}]}}, None),
        ("list", {"ok": True, "result": {"bots": [{"name": "Lead"}]}}, None),
        ("list", {"ok": True, "result": {"bots": [{"id": BOT_ID, "name": ""}]}}, None),
        ("list", {"ok": True, "result": {"bots": ["Lead"]}}, None),
        ("record", b'{"id": "', None),
        ("record", b"", None),
        ("gone", b"", False),
    ],
)
def test_an_unavailable_listing_keeps_retrying(tmp_path, monkeypatch, command, answer, expected):
    """Bug: a failed lookup, a listing without bot names, an empty name, a malformed bot or
    chat row, or a bot record caught mid-write while Orca still lists the bot read as a changed
    owner, so the timer released its lease and sent no stall notice."""
    record = answer if command in ("record", "gone") else BOT_ID
    workspace = bot_folder(tmp_path, monkeypatch, record=record)
    bot_orca(monkeypatch, [] if command == "gone" else LEAD)
    lookup = status.read_json
    monkeypatch.setattr(status, "read_json", lambda a: answer if a[2] == command else lookup(a))
    assert watch.Owner(str(workspace), CHAT, "bot:Lead").current("orca") is expected


def reminder_orca(monkeypatch, sent, pending, removal=True):
    """`removal` False refuses a remove, None also makes the listing unavailable."""
    monkeypatch.setattr(status, "now_ms", lambda: NOW)

    def read(command):
        sent.append(command)
        if command[1:3] == ["automations", "show"]:
            # An expired reminder still answers ok, without the automation.
            return {"ok": True, "result": {"automation": {"id": command[3]}} if pending else {}}
        if command[1:3] == ["automations", "create"]:
            pending.append(True)
            return {"ok": True, "result": {"automation": {"id": REMINDER_ID}}}
        if command[1:3] == ["automations", "list"]:
            if removal is None:
                raise status.ReadError("status command unavailable")
            rows = [{"id": REMINDER_ID}] if pending else []
            return {"ok": True, "result": {"automations": [{"id": "other"}, *rows]}}
        assert command[1:3] == ["automations", "remove"]
        if not removal:
            raise status.ReadError("status command unavailable")
        pending.clear()
        return {"ok": True, "result": {}}

    monkeypatch.setattr(status, "read_json", read)


def test_bot_notice_is_one_reminder_that_names_the_private_notice(tmp_path, monkeypatch):
    directory = watch.private_directory(tmp_path)
    sent, pending = [], []
    reminder_orca(monkeypatch, sent, pending)
    first = {"host": "local", "workspace": "/opt/a", "orcaSessionId": "a", "review": "nudge"}
    watch.notify("orca", watch.Owner(str(tmp_path), CHAT, "bot:Lead"), [first], directory)
    (create,) = sent
    assert create[:5] == ["orca", "automations", "create", "--environment", "local"]
    assert create[create.index("--name") + 1] == "Worker stall check"
    assert create[create.index("--bot") + 1] == "Lead"
    assert "--once" in create and "--from" not in create and "--on" not in create
    assert create[create.index("--by") + 1] == "1970-01-01T01:41:00Z"
    prompt = create[create.index("--prompt") + 1]
    assert ".slopmeister-tmp/worker-watch/due.json" in prompt and "/opt/a" not in prompt
    notice = directory / "due.json"
    assert notice.stat().st_mode & 0o777 == 0o600
    assert json.loads(notice.read_text()) == {"reminder": REMINDER_ID, "workers": [first]}


def test_bot_batch_joins_the_unread_notice(tmp_path, monkeypatch):
    directory = watch.private_directory(tmp_path)
    notice = directory / "due.json"
    sent, pending = [], []
    reminder_orca(monkeypatch, sent, pending)
    first = {"host": "local", "workspace": "/opt/a", "orcaSessionId": "a", "review": "nudge"}
    owner = watch.Owner(str(tmp_path), CHAT, "bot:Lead")
    watch.notify("orca", owner, [first], directory)
    second = first | {"workspace": "/opt/b", "orcaSessionId": "b", "review": "escalate"}
    again, limit = first | {"review": "escalate"}, first | {"review": "over-limit"}
    sent.clear()
    watch.notify("orca", owner, [again, second, limit], directory)
    assert [command[2] for command in sent] == ["show", "show"]
    assert json.loads(notice.read_text())["workers"] == [again, second, limit]
    # Bug: a batch after the reminder ran replaced the notice that its late wake still reads.
    pending.clear()
    sent.clear()
    watch.notify("orca", owner, [third := first | {"orcaSessionId": "c"}], directory)
    assert [command[2] for command in sent] == ["show", "list", "create"]
    assert json.loads(notice.read_text())["workers"] == [again, second, limit, third]


def test_stop_removes_the_pending_reminder_and_its_notice(tmp_path, monkeypatch):
    directory = watch.private_directory(tmp_path)
    sent, pending = [], []
    reminder_orca(monkeypatch, sent, pending)
    owner = watch.Owner(str(tmp_path), CHAT, "bot:Lead")
    item = {"host": "local", "workspace": "/opt/a", "orcaSessionId": "a", "review": "nudge"}
    watch.notify("orca", owner, [item], directory)
    sent.clear()
    watch.start("orca", directory, {"owner": asdict(owner), "workers": []})
    assert [command[2:4] for command in sent] == [["remove", REMINDER_ID]]
    assert not (directory / "due.json").exists()


def test_refresh_from_another_chat_removes_the_old_chats_reminder(tmp_path, monkeypatch):
    monkeypatch.setattr(watch, "launch", lambda *_: None)
    directory = watch.private_directory(tmp_path)
    sent, pending = [], []
    reminder_orca(monkeypatch, sent, pending)
    first = watch.Owner(str(tmp_path), CHAT, "bot:Lead")
    item = {"host": "local", "workspace": "/opt/a", "orcaSessionId": "a", "review": "nudge"}
    member = {"host": "local", "workspace": "/opt/a", "session": "a", "nudged": 0, "since": NOW}
    watch.start("orca", directory, {"owner": asdict(first), "workers": [member]})
    watch.notify("orca", first, [item], directory)
    sent.clear()
    watch.start("orca", directory, {"owner": asdict(first), "workers": [member]})
    assert sent == [] and (directory / "due.json").exists()
    second = watch.Owner(str(tmp_path), "chat-session-2", "bot:Lead")
    watch.start("orca", directory, {"owner": asdict(second), "workers": [member]})
    assert [command[2:4] for command in sent] == [["remove", REMINDER_ID]]
    assert not (directory / "due.json").exists()


def test_unaccepted_reminder_leaves_the_batch_due(tmp_path, monkeypatch):
    monkeypatch.setattr(status, "now_ms", lambda: NOW)
    directory = watch.private_directory(tmp_path)
    monkeypatch.setattr(status, "read_json", lambda command: {"ok": False})
    item = {"host": "local", "workspace": "/opt/a", "orcaSessionId": "a", "review": "nudge"}
    with pytest.raises(status.ReadError, match="watch reminder was not accepted"):
        watch.notify("orca", watch.Owner(str(tmp_path), CHAT, "bot:Lead"), [item], directory)
    assert not (directory / "due.json").exists()


def test_bot_batch_that_misses_a_running_reminder_gets_a_new_one(tmp_path, monkeypatch):
    directory = watch.private_directory(tmp_path)
    sent, pending = [], []
    reminder_orca(monkeypatch, sent, pending)
    owner = watch.Owner(str(tmp_path), CHAT, "bot:Lead")
    first = {"host": "local", "workspace": "/opt/a", "orcaSessionId": "a", "review": "nudge"}
    watch.notify("orca", owner, [first], directory)
    second = first | {"workspace": "/opt/b", "orcaSessionId": "b"}
    write = watch.reminder.launch_identity.replace_bytes

    def runs_first(*args, **kwargs):
        pending.clear()  # The reminder runs while the joined notice is written.
        write(*args, **kwargs)

    monkeypatch.setattr(watch.reminder.launch_identity, "replace_bytes", runs_first)
    sent.clear()
    watch.notify("orca", owner, [second], directory)
    assert [command[2] for command in sent] == ["show", "show", "list", "create"]
    assert json.loads((directory / "due.json").read_text())["workers"] == [first, second]


@pytest.mark.parametrize("row", [None, {"name": "Worker stall check"}], ids=["failed", "no ID"])
def test_an_unanswered_lookup_keeps_the_pending_batch(tmp_path, monkeypatch, row):
    """Bug: a failed reminder lookup, or a listing row without its ID, replaced the unread
    notice with the new batch alone."""
    directory = watch.private_directory(tmp_path)
    sent, pending = [], []
    reminder_orca(monkeypatch, sent, pending)
    owner = watch.Owner(str(tmp_path), CHAT, "bot:Lead")
    first = {"host": "local", "workspace": "/opt/a", "orcaSessionId": "a", "review": "nudge"}
    watch.notify("orca", owner, [first], directory)
    notice = (directory / "due.json").read_bytes()
    answered = status.read_json

    def lookup_fails(command):
        if command[2] in ("show", "list"):
            sent.append(command)
            if command[2] == "list" and row:
                return {"ok": True, "result": {"automations": [row]}}
            raise status.ReadError("no answer")
        return answered(command)

    monkeypatch.setattr(status, "read_json", lookup_fails)
    sent.clear()
    second = first | {"workspace": "/opt/b", "orcaSessionId": "b"}
    with pytest.raises(status.ReadError):
        watch.notify("orca", owner, [second], directory)
    assert [command[2] for command in sent] == ["show", "list"]
    assert (directory / "due.json").read_bytes() == notice


@pytest.mark.parametrize("removal", [False, None], ids=["refused", "unlisted"])
def test_stop_keeps_the_notice_while_orca_may_still_hold_the_reminder(
    tmp_path, monkeypatch, removal
):
    directory = watch.private_directory(tmp_path)
    sent, pending = [], []
    reminder_orca(monkeypatch, sent, pending, removal)
    owner = watch.Owner(str(tmp_path), CHAT, "bot:Lead")
    item = {"host": "local", "workspace": "/opt/a", "orcaSessionId": "a", "review": "nudge"}
    watch.notify("orca", owner, [item], directory)
    with pytest.raises(status.ReadError, match="watch reminder was not removed"):
        watch.reminder.cancel("orca", directory)
    assert json.loads((directory / "due.json").read_text())["reminder"] == REMINDER_ID


def test_stop_after_the_reminder_ran_finds_it_unlisted(tmp_path, monkeypatch):
    directory = watch.private_directory(tmp_path)
    sent, pending = [], []
    reminder_orca(monkeypatch, sent, pending, removal=False)
    owner = watch.Owner(str(tmp_path), CHAT, "bot:Lead")
    item = {"host": "local", "workspace": "/opt/a", "orcaSessionId": "a", "review": "nudge"}
    watch.notify("orca", owner, [item], directory)
    pending.clear()
    sent.clear()
    watch.start("orca", directory, {"owner": asdict(owner), "workers": []})
    assert [command[2] for command in sent] == ["remove", "list"]
    assert not (directory / "due.json").exists()


def test_failed_stop_leaves_roster_and_notice_for_a_retry(tmp_path, monkeypatch):
    monkeypatch.setattr(watch, "launch", lambda *_: None)
    directory = watch.private_directory(tmp_path)
    sent, pending = [], []
    reminder_orca(monkeypatch, sent, pending, removal=None)
    owner = watch.Owner(str(tmp_path), CHAT, "bot:Lead")
    member = {"host": "local", "workspace": "/opt/a", "session": "a", "nudged": 0, "since": NOW}
    watch.start("orca", directory, {"owner": asdict(owner), "workers": [member]})
    item = {"host": "local", "workspace": "/opt/a", "orcaSessionId": "a", "review": "nudge"}
    watch.notify("orca", owner, [item], directory)
    roster = (directory / "roster.json").read_bytes()
    other = watch.Owner(str(tmp_path), "chat-session-2", "bot:Lead")
    for config in (
        {"owner": asdict(owner), "workers": []},
        {"owner": asdict(other), "workers": [member]},
    ):
        with pytest.raises(status.ReadError, match="watch reminder was not removed"):
            watch.start("orca", directory, config)
        assert (directory / "roster.json").read_bytes() == roster
        assert (directory / "due.json").exists()


@pytest.mark.parametrize("waiting", [False, True], ids=["new", "pending"])
def test_unwritten_notice_removes_its_new_reminder(tmp_path, monkeypatch, waiting):
    directory, sent, pending = watch.private_directory(tmp_path), [], []
    reminder_orca(monkeypatch, sent, pending)
    owner, due = watch.Owner(str(tmp_path), CHAT, "bot:Lead"), directory / "due.json"
    item = {"host": "local", "workspace": "/opt/a", "orcaSessionId": "a", "review": "nudge"}
    if waiting:
        watch.notify("orca", owner, [item], directory)
    notice = due.exists() and due.read_bytes()
    monkeypatch.setattr(watch.reminder.launch_identity, "replace_bytes", Mock(side_effect=OSError))
    with pytest.raises(status.ReadError, match="due notice was not"):
        watch.notify("orca", owner, [item | {"workspace": "/opt/b"}], directory)
    assert [command[2] for command in sent] == ["create", "show" if waiting else "remove"]
    assert bool(pending) is waiting and (due.exists() and due.read_bytes()) == notice


def test_rearming_starts_a_timer_only_when_none_holds_the_lease(tmp_path, monkeypatch):
    monkeypatch.setattr(status, "now_ms", lambda: NOW)
    directory = watch.private_directory(tmp_path)
    started = []
    monkeypatch.setattr(watch.subprocess, "Popen", lambda *args, **kwargs: started.append(args))
    owner = watch.Owner(str(tmp_path), CHAT, "bot:Lead")
    member = {"host": "local", "workspace": "/opt/a", "session": "a", "nudged": 0, "since": NOW}
    watch.start("orca", directory, {"owner": asdict(owner), "workers": [member]})
    roster = (directory / "roster.json").read_bytes()
    later = member | {"since": NOW + 60_000}
    # A running timer holds its lease, so re-arming the same roster starts nothing.
    with watch.locked(directory / owner.lease, wait=False):
        watch.start("orca", directory, {"owner": asdict(owner), "workers": [later]})
    assert len(started) == 1 and (directory / "roster.json").read_bytes() == roster
    # After a reboot nothing holds it, so the same re-arm starts the timer again.
    watch.start("orca", directory, {"owner": asdict(owner), "workers": [later]})
    assert len(started) == 2 and (directory / "roster.json").read_bytes() == roster
