"""A bot manager's queued tickets read with expected durations and never disturb session rows."""

import json
import os

import pytest

from slopmeister.session import launch_identity
from slopmeister.session.service_actions import process
from slopmeister.threads.timing import live
from tests.support.timing_live import NOW, log, stamp
from tests.support.timing_live import setup_live as setup_live

QUEUED_KEYS = {
    "kind",
    "host",
    "manager",
    "lane",
    "position",
    "ticket",
    "plot",
    "state",
    "expected_seconds",
    "estimate_sessions",
    "observed_at",
}


def bots(monkeypatch, *listed):
    names = [{"id": identity, "name": name} for name, identity in listed]
    remote = {"id": "far", "name": "Far", "server": {"name": "mac"}}
    monkeypatch.setattr(live, "bot_listing", lambda: {"bots": [*names, remote]})


def folder(home, name, identity, lanes=None):
    path = home / ".orca/bots" / name
    path.mkdir(parents=True)
    (path / "bot.json").write_text(json.dumps({"id": identity}))
    if lanes is not None:
        text = lanes if isinstance(lanes, str) else json.dumps({"version": 1, "lanes": lanes})
        (path / "lanes.json").write_text(text)
    return path


def lane(name, *tickets, plot="sample"):
    return {"lane": name, "tickets": [{"ticket": t, "plot": plot} for t in tickets]}


def history(home, *finishes):
    for task, finish in enumerate(finishes, 2):
        _, path = log(home, home / f"sample-{task}-history", closed=True)
        path.write_text(path.read_text().replace(stamp(600), stamp(finish)))
        os.utime(path, (NOW, NOW))


def queued(rows):
    return [row for row in rows if row.get("kind") == "queued"]


def test_lanes_keep_order_with_same_plot_median_and_count(setup_live, monkeypatch):
    home, _, _ = setup_live
    (home / "plots/other").mkdir()
    (home / "plots/other/plot.toml").write_text("")
    history(home, 600, 700, 900)
    log(home, home / "other-9-history", closed=True)
    sample = [lane("a", "Ourco/demo#3", "ourco/demo#4"), lane("b", "ourco/demo#5")]
    folder(home, "lead", "id-lead", [*sample, lane("c", "ourco/demo#6", plot="other")])
    bots(monkeypatch, ("Lead", "id-lead"))
    rows = live.rows("Linux", with_queue=True)
    assert rows[0]["name"] == "sample-1-task"
    found = queued(rows)
    assert [(r["lane"], r["position"], r["ticket"], r["plot"]) for r in found] == [
        ("a", 1, "ourco/demo#3", "sample"),
        ("a", 2, "ourco/demo#4", "sample"),
        ("b", 1, "ourco/demo#5", "sample"),
        ("c", 1, "ourco/demo#6", "other"),
    ]
    assert all(set(row) == QUEUED_KEYS for row in found)
    assert {(r["manager"], r["state"], r["host"]) for r in found} == {
        ("bot:Lead", "known", "Linux")
    }
    estimates = [(r["expected_seconds"], r["estimate_sessions"]) for r in found]
    assert estimates == [(700, 3)] * 3 + [(600, 1)]


def test_no_earlier_sessions_read_null_with_zero(setup_live, monkeypatch):
    home, workspace, _ = setup_live
    session_id, _ = log(home, workspace, closed=True)
    launch_identity.write(workspace, (workspace.name, "codex", session_id))
    folder(home, "lead", "id-lead", [lane("a", "ourco/demo#3")])
    bots(monkeypatch, ("Lead", "id-lead"))
    (row,) = queued(live.rows("Linux", with_queue=True))
    assert (row["state"], row["expected_seconds"], row["estimate_sessions"]) == ("known", None, 0)


def test_plain_live_reads_no_bots_and_no_queue(setup_live, monkeypatch):
    home, _, _ = setup_live
    folder(home, "lead", "id-lead", [lane("a", "ourco/demo#3")])
    monkeypatch.setattr(live, "bot_listing", lambda: pytest.fail("bot list read"))
    (row,) = live.rows("Linux")
    assert "kind" not in row


@pytest.mark.parametrize(("owner", "shown"), [("ourco", "ourco/demo#3"), ("someco", None)])
def test_live_session_replaces_its_queued_ticket_in_any_case(setup_live, monkeypatch, owner, shown):
    home, workspace, _ = setup_live
    metadata = home / "repo.git/worktrees" / workspace.name
    (metadata / "slopmeister-config").mkdir(parents=True)
    (workspace / ".git").write_text(f"gitdir: {metadata}\n")
    receipt = {"repository": f"{owner}/demo", "issue": 3}
    (metadata / "slopmeister-config/issue.json").write_text(json.dumps(receipt))
    folder(home, "lead", "id-lead", [lane("a", f"{owner.title()}/Demo#3", "ourco/demo#4")])
    bots(monkeypatch, ("Lead", "id-lead"))
    rows = live.rows("Linux", with_queue=True)
    assert rows[0]["ticket"] == shown
    assert [(r["position"], r["ticket"]) for r in queued(rows)] == [(2, "ourco/demo#4")]


@pytest.mark.parametrize(
    "damage",
    [
        "missing",
        "nested",
        "not json",
        "boolean version",
        "three segments",
        "undeclared plot",
        "duplicate",
        "stale folder",
        "link",
    ],
)
def test_bad_declaration_is_unknown_for_that_bot_only(setup_live, monkeypatch, damage):
    home, _, _ = setup_live
    folder(home, "scout", "id-scout", [lane("e", "ourco/demo#9")])
    lanes = {
        "missing": None,
        "nested": "[" * 60_000,
        "not json": "{",
        "boolean version": json.dumps({"version": True, "lanes": [lane("a", "ourco/x#1")]}),
        "three segments": [lane("a", "ourco/x/y#1")],
        "undeclared plot": [lane("a", "ourco/x#1", plot="z")],
        "duplicate": [lane("a", "ourco/x#1", "Ourco/X#1")],
    }.get(damage, [lane("a", "ourco/x#1")])
    path = folder(home, "lead", "id-lead", lanes)
    if damage == "stale folder":
        folder(home, "lead-old", "id-lead", [lane("a", "ourco/x#1")])
    if damage == "link":
        (path / "lanes.json").rename(home / "elsewhere.json")
        (path / "lanes.json").symlink_to(home / "elsewhere.json")
    bots(monkeypatch, ("Lead", "id-lead"), ("Scout", "id-scout"))
    rows = live.rows("Linux", with_queue=True)
    assert rows[0]["name"] == "sample-1-task"
    lead, scout = queued(rows)
    assert lead == {key: None for key in QUEUED_KEYS} | {
        "kind": "queued",
        "host": "Linux",
        "manager": "bot:Lead",
        "state": "unknown",
        "observed_at": NOW,
    }
    assert (scout["ticket"], scout["state"]) == ("ourco/demo#9", "known")


@pytest.mark.parametrize("damage", ["nested record", "unreadable folder"])
def test_bad_bot_folder_reads_unknown_and_keeps_session_rows(setup_live, monkeypatch, damage):
    home, _, _ = setup_live
    path = folder(home, "lead", "id-lead", [lane("a", "ourco/x#1")])
    if damage == "nested record":
        (home / ".orca/bots/broken").mkdir()
        (home / ".orca/bots/broken/bot.json").write_text("[" * 60_000)
    else:
        monkeypatch.setattr(type(path), "iterdir", lambda self: (_ for _ in ()).throw(OSError()))
    bots(monkeypatch, ("Lead", "id-lead"))
    session, row = live.rows("Linux", with_queue=True)
    assert session["name"] == "sample-1-task"
    expected = "unknown" if damage == "unreadable folder" else "known"
    assert (row["manager"], row["state"]) == ("bot:Lead", expected)


def test_unknown_owner_and_private_lleads_are_withheld(setup_live, monkeypatch):
    home, _, _ = setup_live
    tickets = ("someco/repo#1", "someco/repo#2", "ourco/privateco#3")
    folder(home, "lead", "id-lead", [lane("a", *tickets), lane("privateco-lane", "ourco/d#4")])
    bots(monkeypatch, ("Lead", "id-lead"))
    found = queued(live.rows("Linux", with_queue=True))
    assert [(r["lane"], r["position"], r["ticket"]) for r in found] == [
        ("a", 1, None),
        ("a", 2, None),
        ("a", 3, None),
        (None, 1, "ourco/d#4"),
    ]


def test_private_host_is_withheld_on_every_row(setup_live, monkeypatch):
    home, _, _ = setup_live
    folder(home, "lead", "id-lead", [lane("a", "ourco/demo#3")])
    folder(home, "scout", "id-scout")
    bots(monkeypatch, ("Lead", "id-lead"), ("Scout", "id-scout"))
    rows = live.rows("privateco", with_queue=True)
    assert len(queued(rows)) == 2
    assert [row["host"] for row in rows] == [None, None, None]


def test_unreadable_bot_list_keeps_session_rows(setup_live, monkeypatch, capsys):
    monkeypatch.setattr(live, "bot_listing", lambda: None)
    (row,) = live.rows("Linux", with_queue=True)
    assert row["name"] == "sample-1-task"
    assert "bot list unavailable" in capsys.readouterr().err


@pytest.mark.parametrize("output", ["[" * 60_000, "not json", '{"ok": false}', "[]"])
def test_bad_bot_list_output_reads_unavailable(monkeypatch, output):
    monkeypatch.setattr(live, "invoke", lambda run: output)
    assert live.bot_listing() is None


def test_failed_bot_list_with_structured_result_reads_unavailable(monkeypatch):
    def failed(run):
        raise process._failure(bytearray(b'{"ok": false, "result": {"code": 1}}'), "bot list")

    monkeypatch.setattr(live, "invoke", failed)
    assert live.bot_listing() is None


def test_no_declared_owner_shows_no_ticket(setup_live, monkeypatch):
    home, _, _ = setup_live
    monkeypatch.delenv("SLOPMEISTER_GITHUB_OWNER")
    folder(home, "lead", "id-lead", [lane("a", "ourco/demo#3")])
    bots(monkeypatch, ("Lead", "id-lead"))
    (row,) = queued(live.rows("Linux", with_queue=True))
    assert row["ticket"] is None and row["position"] == 1


def test_display_name_bot_uses_canonical_id_and_skips_invalid_rows(setup_live, monkeypatch):
    home, _, _ = setup_live
    uid = "8a94d1db-2183-4bd3-abdf-4ff3af615b50"
    folder(home, "build-manager", uid, [lane("a", "ourco/demo#3")])
    folder(home, "bad-id", "bad id", [lane("b", "ourco/demo#4")])
    folder(home, "bad-name", "id-bad", [lane("c", "ourco/demo#5")])
    monkeypatch.setattr(
        live,
        "bot_listing",
        lambda: {
            "bots": [
                {"id": "", "name": "EmptyId"},
                {"id": 123, "name": "IntId"},
                {"id": "id-noname", "name": 456},
                {"id": "bad id", "name": "Bad | Id"},
                {"id": "id-bad", "name": "Bad:Name"},
                {"id": uid, "name": "Build | Manager"},
            ]
        },
    )
    rows = queued(live.rows("Linux", with_queue=True))
    assert [(r["manager"], r["ticket"], r["state"]) for r in rows] == [
        (f"bot:{uid}", "ourco/demo#3", "known")
    ]
