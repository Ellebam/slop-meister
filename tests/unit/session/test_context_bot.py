"""A bot's Home Chat past the limit starts its nightly soft reset once, and only for itself."""

import json

import pytest

from slopmeister.session import context_bot, context_redispatch

BOT = "00000000-0000-4000-8000-00000000000b"
SESSION = "00000000-0000-4000-8000-000000000001"
HOME = "chat-home"
RESET = "automation-reset"


class Orca:
    """Orca's answers by command, and the reset starts it was asked for."""

    def __init__(self, *, agent="claude", runs=(), automations=None, started=True):
        self.bot = {"id": BOT, "name": "Scratch", "agent": agent}
        self.caller = "Scratch"
        self.chats = [{"id": HOME, "self": True, "home": True, "closed": False}]
        self.runs = list(runs)
        self.automations = automations or [
            {"id": RESET, "name": "Nightly soft reset", "bot": {"botId": BOT}}
        ]
        self.started = started
        self.starts = 0

    def __call__(self, command: list[str]) -> dict:
        verb = tuple(command[1:3])
        if verb == ("automations", "run"):
            self.starts += 1
            # An uncertain start may still have queued the run.
            self.runs.append({"status": "queued", "chatSessionId": HOME})
            return {"ok": self.started, "result": {}}
        results = {
            ("bot", "list"): {"bots": [self.bot, {"id": BOT, "name": "Remote", "server": "x"}]},
            ("bot", "chats"): {"bot": self.caller, "chats": self.chats},
            ("automations", "list"): {"automations": self.automations},
            ("automations", "runs"): {"runs": list(self.runs)},
        }
        return {"ok": True, "result": results[verb]}


@pytest.fixture(autouse=True)
def orca_binary(monkeypatch):
    monkeypatch.setattr(context_bot.prompt_record, "orca", lambda: "orca")


@pytest.fixture
def folder(tmp_path):
    workspace = tmp_path / "scratch"
    workspace.mkdir()
    (workspace / "bot.json").write_text(json.dumps({"id": BOT, "name": "Scratch"}))
    return workspace


def meter(workspace, count):
    row = {
        "client": "claude",
        "sessionId": SESSION,
        "workspace": workspace.name,
        "model": "example-model",
        "context": {"current": 100, "peak": 300, "window": 1000},
        "compactions": {"count": count},
    }
    return dict(schema=1, available=True, complete=True, live=False, malformed=0, sessions=[row])


def run(monkeypatch, capsys, folder, orca, count, *flags):
    monkeypatch.setattr(context_bot.status, "read_json", orca)
    monkeypatch.setenv("CLAUDE_CODE_SESSION_ID", SESSION)
    monkeypatch.setattr(context_bot.context_meter, "read", lambda host, since: meter(folder, count))
    code = context_redispatch.main(["bot", "--workspace", str(folder), *flags])
    return code, json.loads(capsys.readouterr().out)


@pytest.mark.parametrize(("count", "action"), [(20, "continue"), (21, "reset"), (21, "protected")])
def test_only_a_clear_home_chat_past_twenty_starts_its_reset(
    monkeypatch, capsys, folder, count, action
):
    orca = Orca()
    # Only the protected case lacks the clear flag.
    flags = () if action == "protected" else ("--questions-clear",)
    code, output = run(monkeypatch, capsys, folder, orca, count, *flags)
    assert output == {"action": action, "compactions": count}
    assert (code, orca.starts) == (int(action == "protected"), int(action == "reset"))


@pytest.mark.parametrize(
    "runs",
    [
        [{"status": "queued", "chatSessionId": "chat-old"}],
        [{"status": "completed", "chatSessionId": HOME}],
    ],
)
def test_a_started_reset_or_one_from_this_chat_is_never_started_again(
    monkeypatch, capsys, folder, runs
):
    orca = Orca(runs=runs)
    code, output = run(monkeypatch, capsys, folder, orca, 21, "--questions-clear")
    assert (code, output["action"], orca.starts) == (0, "already-reset", 0)


def test_finished_runs_of_other_chats_or_failed_ones_do_not_block_a_reset(
    monkeypatch, capsys, folder
):
    runs = [
        {"status": "completed", "chatSessionId": "chat-old"},
        {"status": "dispatch_failed", "chatSessionId": HOME},
    ]
    orca = Orca(runs=runs)
    _, output = run(monkeypatch, capsys, folder, orca, 21, "--questions-clear")
    assert (output["action"], orca.starts) == ("reset", 1)


def test_an_uncertain_start_is_unknown_then_already_reset(monkeypatch, capsys, folder):
    orca = Orca(started=False)
    first = run(monkeypatch, capsys, folder, orca, 21, "--questions-clear")
    second = run(monkeypatch, capsys, folder, orca, 21, "--questions-clear")
    assert first == (1, {"action": "unknown", "reason": "reset start uncertain"})
    assert (second[1]["action"], orca.starts) == ("already-reset", 1)


def other_caller(orca):
    orca.caller = "Other"


def no_bot_names(orca):
    # Two missing names are equal, so they would pass as the calling bot's.
    orca.caller = None
    orca.bot["name"] = None


def not_home(orca):
    orca.chats[0]["home"] = False


def no_chat_id(orca):
    # Without the chat's id, a run without one would read as a reset from this chat.
    orca.chats[0].pop("id")
    orca.runs = [{"status": "completed"}]


def no_automation(orca):
    orca.automations = []


def two_automations(orca):
    orca.automations = orca.automations * 2


@pytest.mark.parametrize(
    ("change", "reason"),
    [
        (other_caller, "this folder is not the calling bot's"),
        (no_bot_names, "this folder is not the calling bot's"),
        (not_home, "not the bot's Home Chat"),
        (no_chat_id, "not the bot's Home Chat"),
        (no_automation, "not exactly one nightly soft reset"),
        (two_automations, "not exactly one nightly soft reset"),
    ],
)
def test_another_bot_chat_or_reset_is_unknown_and_starts_nothing(
    monkeypatch, capsys, folder, change, reason
):
    orca = Orca()
    change(orca)
    code, output = run(monkeypatch, capsys, folder, orca, 21, "--questions-clear")
    assert (code, output, orca.starts) == (1, {"action": "unknown", "reason": reason}, 0)


def test_a_host_without_orca_is_unknown(monkeypatch, capsys, folder):
    monkeypatch.setattr(context_bot.prompt_record, "orca", lambda: None)
    orca = Orca()
    code, output = run(monkeypatch, capsys, folder, orca, 21, "--questions-clear")
    assert (code, output["reason"], orca.starts) == (1, "Orca CLI unavailable", 0)


def test_a_foreign_folder_is_unknown(monkeypatch, capsys, folder):
    (folder / "bot.json").write_text(json.dumps({"id": "another-bot", "name": "Scratch"}))
    orca = Orca()
    code, output = run(monkeypatch, capsys, folder, orca, 21, "--questions-clear")
    assert (code, output["reason"], orca.starts) == (1, "this folder is not the calling bot's", 0)


@pytest.mark.parametrize(("closed", "action"), [(True, "reset"), (False, "unknown")])
def test_an_agy_bot_counts_its_newest_conversation_only_while_alone(
    monkeypatch, capsys, folder, closed, action
):
    orca = Orca(agent="antigravity")
    orca.chats.append({"id": "chat-two", "self": False, "home": False, "closed": closed})
    bound = ["conversation-old", "conversation-new"]
    monkeypatch.setattr(context_bot.context_meter, "agy_bound", lambda root, path: bound)
    counts = {"conversation-old": 2, "conversation-new": 21}
    monkeypatch.setattr(
        context_bot.context_meter, "agy_count", lambda root, path, session: counts[session]
    )
    _, output = run(monkeypatch, capsys, folder, orca, 0, "--questions-clear")
    assert output["action"] == action
    assert orca.starts == int(action == "reset")
