"""Delivery proof from agy's own store: one conversation of this workspace, after the launch,
whose first prompt is the exact kickoff. No other conversation is read."""

import json
from pathlib import Path
import sqlite3

import pytest

from slopmeister.agy import launch as agy_launch
from slopmeister.agy import native
from slopmeister.launch import model, report
from slopmeister.launch.model import INBOX_NOTICE
from slopmeister.session import context_meter, launch_identity

KICKOFF = "Mode: freeform\n\nDo the thing."
LAUNCH = 1_800_000_000.0
ONE = "11111111-1111-1111-1111-111111111111"
TWO = "22222222-2222-2222-2222-222222222222"


def _store(tmp_path: Path, conversations: dict[str, tuple[list[str], str, str]]) -> Path:
    """conversations: id -> (workspace paths, first prompt, ISO creation time)."""
    root = tmp_path / "store"
    root.mkdir()
    with sqlite3.connect(root / "conversation_summaries.db") as db:
        db.execute(
            "create table conversation_summaries"
            " (conversation_id, workspace_uris, last_modified_time)"
        )
        for conversation, (paths, prompt, created) in conversations.items():
            uris = json.dumps([Path(path).as_uri() for path in paths])
            db.execute(
                "insert into conversation_summaries values (?, ?, ?)", (conversation, uris, created)
            )
            log = root / "brain" / conversation / context_meter.TRANSCRIPT
            log.parent.mkdir(parents=True)
            rows = [
                {"type": "USER_INPUT", "created_at": created, "content": prompt},
                {"type": "PLANNER_RESPONSE", "model": "gemini-4-neon-high"},
            ]
            transcript = "".join(json.dumps(row) + "\n" for row in rows)
            log.write_text(transcript)
            log.with_name("transcript_full.jsonl").write_text(transcript)
    return root


def _request(text: str) -> str:
    return native.REQUEST + text + native.REQUEST_END + "\n<metadata/>"


@pytest.fixture
def workspace(tmp_path):
    path = tmp_path / "work"
    path.mkdir()
    return path


def test_bound_exact_kickoff_with_inbox_notice_is_delivered(tmp_path, workspace):
    root = _store(
        tmp_path,
        {ONE: ([str(workspace)], _request(KICKOFF + INBOX_NOTICE), "2027-01-15T08:00:01Z")},
    )
    found = native.find(root, workspace, KICKOFF, LAUNCH)
    assert found == {"session": ONE, "directory": str(workspace), "models": ["gemini-4-neon-high"]}


def test_long_kickoff_confirms_identity_when_full_prompt_lands_after_first_poll(
    tmp_path, workspace, monkeypatch
):
    """The compact log clips a long kickoff before the complete prompt can prove delivery."""
    kickoff = KICKOFF + "\n" + "Long kickoff content.\n" * 250 + "Finish the task."
    root = _store(tmp_path, {ONE: ([str(workspace)], _request(kickoff), "2027-01-15T08:00:01Z")})
    compact = root / "brain" / ONE / context_meter.TRANSCRIPT
    full = compact.with_name("transcript_full.jsonl")
    full_prompt, response = full.read_text().splitlines(keepends=True)
    first = json.loads(full_prompt)
    first.update(
        content=_request(kickoff[:4096] + f"<truncated {len(kickoff) - 4096} bytes>"),
        truncated_fields=["content"],
    )
    compact.write_text(json.dumps(first) + "\n" + response)
    full.unlink()
    pauses = []

    def publish_full_prompt(seconds):
        pauses.append(seconds)
        full.write_text(full_prompt)

    launch = model.Launch("test", workspace.name, "", tool="agy", wt=workspace, kickoff=kickoff)
    delivery = model.Delivery(pid=123)
    monkeypatch.setenv("PLOT_SESSION_STATE_DIR", str(tmp_path))
    monkeypatch.setattr(agy_launch, "_root", lambda: root)
    monkeypatch.setattr(model, "pause", publish_full_prompt)

    report.prepare_identity(launch)
    agy_launch.confirm(launch, delivery, LAUNCH)
    report.confirm_identity(launch, delivery)

    assert pauses == [1]
    assert [
        json.loads(row)["message"]["model"]
        for row in Path(delivery.evidence).read_text().splitlines()[1:]
    ] == ["gemini-4-neon-high"]
    assert launch_identity.read(workspace, "agy")["session_id"] == ONE


@pytest.mark.parametrize(
    "case",
    ["other-workspace", "no-binding", "older", "quoted", "later-match", "two-matches"],
)
def test_unproven_delivery_stays_unconfirmed(tmp_path, workspace, case):
    """Bug: another session's conversation, an older one or a kickoff quoted inside another
    prompt proves this launch."""
    late, early = "2027-01-15T08:00:01Z", "2027-01-15T07:59:00Z"
    stores = {
        "other-workspace": {ONE: ([str(tmp_path)], _request(KICKOFF), late)},
        "no-binding": {ONE: ([], _request(KICKOFF), late)},
        "older": {ONE: ([str(workspace)], _request(KICKOFF), early)},
        "quoted": {ONE: ([str(workspace)], _request("see: " + KICKOFF), late)},
        "later-match": {ONE: ([str(workspace)], _request(KICKOFF), late)},
        "two-matches": {
            ONE: ([str(workspace)], _request(KICKOFF), late),
            TWO: ([str(workspace)], _request(KICKOFF), late),
        },
    }
    root = _store(tmp_path, stores[case])
    if case == "later-match":
        full = root / "brain" / ONE / context_meter.FULL_TRANSCRIPT
        wrong = {
            "type": "USER_INPUT",
            "content": _request("Different first prompt."),
            "created_at": late,
        }
        full.write_text(json.dumps(wrong) + "\n" + full.read_text())
    matches = 2 if case == "two-matches" else 0
    with pytest.raises(native.Blocked, match=f"{matches} agy conversations in"):
        native.find(root, workspace, KICKOFF, LAUNCH)


def test_missing_store_is_blocked(tmp_path, workspace):
    with pytest.raises(native.Blocked, match="unreadable"):
        native.find(tmp_path / "absent", workspace, KICKOFF, LAUNCH)


def test_refresh_reads_only_the_confirmed_conversation(tmp_path, workspace):
    """Bug: an older conversation with the same kickoff in a reused worktree path made the
    refresh ambiguous, so the model never reached the receipt."""
    late, early = "2027-01-15T08:00:01Z", "2027-01-15T07:00:00Z"
    root = _store(
        tmp_path,
        {
            ONE: ([str(workspace)], _request(KICKOFF), late),
            TWO: ([str(workspace)], _request(KICKOFF), early),
        },
    )
    with pytest.raises(native.Blocked):
        native.find(root, workspace, KICKOFF, 0)
    assert native.find(root, workspace, KICKOFF, 0, ONE)["session"] == ONE


def test_bound_conversations_are_listed_oldest_first(tmp_path, workspace):
    """Bug risk: a bot's count reads the newest bound conversation as its Home Chat, so a store
    listed in insertion order would count an older chat."""
    early, late = "2027-01-15T08:00:01Z", "2027-01-15T09:00:01Z"
    root = _store(
        tmp_path, {ONE: ([str(workspace)], "x", late), TWO: ([str(workspace)], "y", early)}
    )
    assert context_meter.agy_bound(root, str(workspace)) == [TWO, ONE]


def test_compactions_count_only_agy_checkpoints_of_the_bound_conversation(tmp_path, workspace):
    """Bug: agy writes no log the Context Meter reads, so an agy worker never got a count, or
    a quoted resume text, a pending checkpoint or another workspace's conversation counted."""
    late = "2027-01-15T08:00:01Z"
    root = _store(
        tmp_path,
        {ONE: ([str(workspace)], _request(KICKOFF), late), TWO: ([str(tmp_path)], "x", late)},
    )
    resume = context_meter.COMPACTION + "\n\nYou are continuing."
    checkpoint = {"type": "CHECKPOINT", "source": "SYSTEM", "status": "DONE", "content": resume}
    rows = [
        checkpoint,
        checkpoint,
        {**checkpoint, "status": "RUNNING"},
        {**checkpoint, "source": "USER"},
        {"type": "USER_INPUT", "content": resume},
    ]
    for conversation in (ONE, TWO):
        with (root / "brain" / conversation / context_meter.TRANSCRIPT).open("a") as log:
            log.write("".join(json.dumps(row) + "\n" for row in rows))
    assert context_meter.agy_count(root, workspace, ONE) == 2
    assert context_meter.agy_count(root, workspace, TWO) is None
    with pytest.raises(sqlite3.Error):
        context_meter.agy_count(tmp_path / "absent", workspace, ONE)
    # A bound conversation without its transcript proves no count, it is not zero.
    (root / "brain" / ONE / context_meter.TRANSCRIPT).unlink()
    assert context_meter.agy_count(root, workspace, ONE) is None
