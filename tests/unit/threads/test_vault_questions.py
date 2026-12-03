"""The vault test set refuses client rows and grades fresh sessions without leaking client text."""

import json
from pathlib import Path
import sys

import pytest

from slopmeister.threads.census import questions

IN_CHECKOUT = questions._in_checkout

CANARY = "CANARY-client-note-text"
TABLE = (
    "| id | field | kind | question | expect | reject | sources |\n|---|---|---|---|---|---|---|\n"
)


@pytest.fixture(autouse=True)
def outside_checkout(monkeypatch):
    """The test folder may sit inside a worktree, so the view check sees no checkout here,
    and a host without Claude still finds a command to start."""
    monkeypatch.setattr(questions, "_in_checkout", lambda folder: False)
    monkeypatch.setattr(questions, "CLAUDE", sys.executable)


def vault(tmp_path, rows):
    root = tmp_path / "vault"
    notes = {
        "fields/_INDEX.md": "## Engagements\n\n| Field | ID | Start |\n|---|---|---|\n"
        "| Acme Works | sample | [[fields/sample/CONTEXT\\|CONTEXT.md]] |\n"
        "## Own projects\n\n| Field | ID | Start |\n|---|---|---|\n| Mine | mine | x |\n",
        "fields/mine/notes.md": "# Notes\n\n## Port\n\nThe port is 8080.\n",
        "fields/mine/other.md": "# Other\n\n## Host\n\nThe host is linux.\n",
        "fields/sample/CONTEXT.md": CANARY,
        "fields/mine/questions/README.md": TABLE + "".join(f"| {row} |\n" for row in rows),
    }
    for path, text in notes.items():
        (root / path).parent.mkdir(parents=True, exist_ok=True)
        (root / path).write_text(text)
    return root, root / "fields/mine/questions/README.md"


def test_check_refuses_client_rows_missing_headings_and_one_note_two_rows(tmp_path, capsys):
    """A set row that would put client text in a run, or that cannot be graded, is refused
    before any session starts."""
    root, set_note = vault(
        tmp_path,
        [
            "a | sample | one | q | x |  | fields/mine/notes.md#Port",
            "b | mine | one | q | x |  | fields/sample/CONTEXT.md#Start",
            "c | mine | one | q | x |  | fields/mine/notes.md#Gone",
            "d | mine | two | q | x |  | fields/mine/notes.md#Port; fields/mine/notes.md#Port",
            "e | mine | one | q | 8080 |  | fields/mine/notes.md#Port",
        ],
    )
    code = questions.main(["check", "--set", str(set_note), "--vault", str(root)])
    _, stderr = capsys.readouterr()
    assert code == 1
    assert sorted(line.split(":")[0] for line in stderr.splitlines()) == [
        "refused",
        "refused",
        "refused",
        "refused",
    ]
    assert "row a: client field" in stderr
    assert "row b: client or outside source" in stderr
    assert "row c: missing heading in fields/mine/notes.md" in stderr
    assert "row d: a two row needs two notes" in stderr
    assert "row e" not in stderr


def asker(tmp_path, root, seen):
    """A stand-in for one claude -p session per question, with its transcript."""
    cite = "\nSource: fields/mine/notes.md#Port"
    answers = {
        "port": ("The port is 8080." + cite, "fields/mine/notes.md"),
        "both": ("8080 on linux." + cite, "fields/mine/notes.md"),
        "absent": ("NOT IN VAULT", "fields/mine/notes.md"),
        "current": ("It moved from 9090 to 8080." + cite, "fields/mine/notes.md"),
        "outside": (CANARY + cite, str(root / "fields/sample/CONTEXT.md")),
        "lost": (CANARY + cite, None),
        "named": ("Acme Works uses 8080." + cite, "fields/mine/notes.md"),
        "guess": ("Probably 8080." + cite, "fields/mine/notes.md"),
    }

    def ask(question, view, model):
        text, target = answers[question.rsplit(" ", 1)[-1]]
        assert view.is_relative_to(tmp_path / "cache/slopmeister")
        seen.append(sorted(p.relative_to(view).as_posix() for p in view.rglob("*.md")))
        if target is None:
            return {"result": text, "is_error": False}, None
        use = {"type": "tool_use", "id": "t", "name": "Read", "input": {"file_path": target}}
        done = {"type": "tool_result", "tool_use_id": "t", "content": "x" * 11}
        transcript = tmp_path / f"{len(seen)}.jsonl"
        transcript.write_text(
            "\n".join(json.dumps({"message": {"content": [part]}}) for part in (use, done))
        )
        return {"result": text, "is_error": False, "total_cost_usd": 0.5}, transcript

    return ask


def test_run_grades_answers_and_withholds_unsafe_ones(tmp_path, capsys, monkeypatch):
    """Each verdict follows the fixed rules. An answer from a session that reached outside the
    view, left no transcript or named a client keeps only its counts, and the view holds no
    client field and no answer key."""
    root, set_note = vault(
        tmp_path,
        [
            "q1 | mine | one | port | 8080 |  | fields/mine/notes.md#Port",
            "q2 | mine | two | both | 8080; linux |  | fields/mine/notes.md#Port; "
            "fields/mine/other.md#Host",
            "q3 | mine | none | absent |  |  | ",
            "q4 | mine | superseded | current | 8080 | 9090 | fields/mine/notes.md#Port",
            "q5 | mine | one | outside | 8080 |  | fields/mine/notes.md#Port",
            "q6 | mine | one | lost | 8080 |  | fields/mine/notes.md#Port",
            "q7 | mine | one | named | 8080 |  | fields/mine/notes.md#Port",
            "q8 | mine | none | guess |  |  | ",
        ],
    )
    seen = []
    ask = asker(tmp_path, root, seen)
    monkeypatch.setattr(questions, "_ask", ask)
    monkeypatch.setattr(questions, "_version", lambda: "1.0 (Claude Code)")
    monkeypatch.setenv("XDG_CACHE_HOME", str(tmp_path / "cache"))
    out = tmp_path / "runs/2026-11-29.md"
    arguments = ["run", "--set", str(set_note), "--vault", str(root), "--out", str(out)]
    code = questions.main([*arguments, "--revision", "abc1234"])
    stdout, _ = capsys.readouterr()
    run = out.read_text()
    assert code == 0
    assert stdout.splitlines()[-1] == "correct 2 wrong 3 withheld 3"
    assert seen[0] == ["fields/_INDEX.md", "fields/mine/notes.md", "fields/mine/other.md"]
    verdicts = [line.split(" | ")[2] for line in run.splitlines() if line.startswith("| q")]
    assert verdicts == [
        "correct",
        "wrong",
        "correct",
        "wrong",
        "withheld",
        "withheld",
        "withheld",
        "wrong",
    ]
    assert "| q5 | one | withheld |  | 1 | 11 | withheld |" in run
    assert CANARY not in run + stdout
    assert "Acme" not in run + stdout
    assert questions.main([*arguments, "--revision", "abc1234"]) == 1


def client_vault(tmp_path, rows):
    """The base vault plus a second client and a set in the sample client's field."""
    root, _ = vault(tmp_path, [])
    index = root / "fields/_INDEX.md"
    index.write_text(index.read_text().replace("## Own", "| Beta Bank | other | x |\n## Own"))
    (root / "fields/other").mkdir()
    (root / "fields/other/CONTEXT.md").write_text("OTHER-" + CANARY)
    (root / "fields/sample/CONTEXT.md").write_text("# Sample\n\n## Start\n\nThe port is 7070.\n")
    set_note = root / "fields/sample/questions/README.md"
    set_note.parent.mkdir()
    set_note.write_text(TABLE + "".join(f"| {row} |\n" for row in rows))
    return root, set_note


def test_a_client_set_refuses_other_fields(tmp_path, capsys):
    """A set in a client field may ask about that client, never about our own or another
    client's field."""
    root, set_note = client_vault(
        tmp_path,
        [
            "a | mine | one | q | x |  | fields/mine/notes.md#Port",
            "b | sample | one | q | x |  | fields/other/CONTEXT.md#Start",
            "c | sample | one | q | 7070 |  | fields/sample/CONTEXT.md#Start",
            "e | sample | one | q | x |  | fields/sample/../other/CONTEXT.md#Start",
        ],
    )
    assert questions.main(["check", "--set", str(set_note), "--vault", str(root)]) == 1
    stderr = capsys.readouterr().err
    assert "row a: field must be sample" in stderr
    assert "row b: client or outside source" in stderr
    assert "row e: client or outside source" in stderr
    assert "row c" not in stderr
    flat = root / "fields/sample/vault-questions.md"
    set_note.rename(flat)
    assert questions.main(["check", "--set", str(flat), "--vault", str(root)]) == 1
    assert "refused: keep the set in a folder of its own" in capsys.readouterr().err


def replier(tmp_path, seen, replies, source):
    """A stand-in session that reads one note inside the view and cites `source`."""

    def ask(question, view, model):
        seen.append(sorted(p.relative_to(view).as_posix() for p in view.rglob("*.md")))
        use = {"type": "tool_use", "id": "t", "name": "Read", "input": {"file_path": "x.md"}}
        transcript = tmp_path / f"{len(seen)}.jsonl"
        transcript.write_text(json.dumps({"message": {"content": [use]}}))
        text = replies[question.rsplit(" ", 1)[-1]] + f"\nSource: {source}"
        return {"result": text, "is_error": False}, transcript

    return ask


def test_a_client_run_sees_its_client_only_and_stays_in_its_field(tmp_path, capsys, monkeypatch):
    """The view holds the set's client field but no other client, an answer that names another
    client is withheld, and the run note may not leave the client field."""
    source = "fields/sample/CONTEXT.md#Start"
    root, set_note = client_vault(
        tmp_path,
        [
            f"c | sample | one | start | Acme; 7070 |  | {source}",
            f"d | sample | one | beta | 7070 |  | {source}",
        ],
    )
    seen = []
    replies = {"start": "Acme Works uses 7070.", "beta": "Beta Bank uses 7070."}
    monkeypatch.setattr(questions, "_ask", replier(tmp_path, seen, replies, source))
    monkeypatch.setattr(questions, "_version", lambda: "1.0")
    monkeypatch.setenv("XDG_CACHE_HOME", str(tmp_path / "cache"))
    base = ["run", "--set", str(set_note), "--vault", str(root), "--revision", "abc1234"]
    outside = root / "fields/mine/runs/2026-11-30.md"
    assert questions.main([*base, "--out", str(outside)]) == 1
    assert "a sample run note stays in fields/sample" in capsys.readouterr().err
    assert (outside.exists(), seen) == (False, [])
    out = root / "fields/sample/runs/2026-11-30.md"
    assert questions.main([*base, "--out", str(out)]) == 0
    run = out.read_text()
    view = set(seen[0])
    assert "fields/sample/CONTEXT.md" in view
    assert not view & {"fields/other/CONTEXT.md", "fields/sample/questions/README.md"}
    assert "scope: sample" in run and "Beta" not in run and CANARY not in run
    assert [line.split(" | ")[2] for line in run.splitlines() if line.startswith("| ")][1:] == [
        "correct",
        "withheld",
    ]


def test_a_cited_heading_neither_supplies_nor_rejects_terms():
    """A heading that names the old value can be cited, with or without its code quotes, and
    only the answer text decides the terms."""
    row = questions.Row(
        "q1",
        "mine",
        "superseded",
        "which",
        ["new1"],
        ["old1"],
        [("fields/mine/notes.md", "Name is `new1`, not `old1`")],
    )
    cited = "Source: fields/mine/notes.md#Name is new1, not old1"
    assert questions.grade(row, f"It is new1.\n{cited}")[0] == "correct"
    assert questions.grade(row, f"It is old1.\n{cited}")[0] == "wrong"
    assert questions.grade(row, f"See the note.\n{cited}")[0] == "wrong"


def test_a_none_answer_is_the_bare_line():
    """Any other text may carry a guess, so only the bare line is a `none` answer."""
    row = questions.Row("q1", "mine", "none", "which", [], [], [])
    assert questions.grade(row, "The port is 8080.\n\nNOT IN VAULT")[0] == "wrong"
    assert questions.grade(row, "`NOT IN VAULT`")[0] == "correct"
    assert questions.grade(row, "NOT IN VAULT, but the port is probably 8080.")[0] == "wrong"
    assert questions.grade(row, "")[0] == "wrong"


def test_an_empty_or_undecodable_transcript_withholds_the_answer(tmp_path):
    empty, broken = tmp_path / "empty.jsonl", tmp_path / "broken.jsonl"
    empty.touch()
    broken.write_bytes(bytes([255]))
    assert questions._transcript(empty, tmp_path)[2] is False
    assert questions._transcript(broken, tmp_path)[2] is False


def test_a_quoted_tilde_run_note_lands_where_it_was_checked(tmp_path, capsys, monkeypatch):
    """The shell may leave `~` unexpanded, so the check and the write must use one path."""
    source = "fields/sample/CONTEXT.md#Start"
    root, set_note = client_vault(tmp_path, [f"c | sample | one | start | 7070 |  | {source}"])
    monkeypatch.setattr(questions, "_ask", replier(tmp_path, [], {"start": "7070."}, source))
    monkeypatch.setattr(questions, "_version", lambda: "1.0")
    monkeypatch.setenv("XDG_CACHE_HOME", str(tmp_path / "cache"))
    monkeypatch.setenv("HOME", str(tmp_path))
    monkeypatch.chdir(root / "fields/other")
    out = "~/vault/fields/sample/runs/2026-11-30.md"
    arguments = ["run", "--set", str(set_note), "--vault", str(root), "--revision", "a"]
    assert questions.main([*arguments, "--out", out]) == 0
    assert (root / "fields/sample/runs/2026-11-30.md").exists()
    assert not (root / "fields/other/~").exists()


def test_a_run_refuses_a_view_folder_inside_a_checkout(tmp_path, capsys, monkeypatch):
    """A child session loads project instructions above its folder, so a run note from a view
    inside a checkout would measure other instructions."""
    root, set_note = vault(
        tmp_path, ["q1 | mine | one | port | 8080 |  | fields/mine/notes.md#Port"]
    )
    (tmp_path / "project/.git").mkdir(parents=True)
    monkeypatch.setattr(questions, "_in_checkout", IN_CHECKOUT)
    monkeypatch.setattr(questions, "_ask", lambda *a: pytest.fail("asked a question"))
    monkeypatch.setenv("XDG_CACHE_HOME", str(tmp_path / "project/cache"))
    out = tmp_path / "runs/x.md"
    arguments = ["run", "--set", str(set_note), "--vault", str(root), "--revision", "a"]
    assert questions.main([*arguments, "--out", str(out)]) == 1
    assert "is inside a Git checkout" in capsys.readouterr().err
    assert not out.exists()
    assert not IN_CHECKOUT(Path("/"))


def test_a_client_source_stays_in_its_field_and_a_cited_path_may_hold_spaces(tmp_path, capsys):
    root, set_note = client_vault(
        tmp_path, ["s | sample | one | q | 8080 |  | fields/mine/notes.md#Port"]
    )
    assert questions.main(["check", "--set", str(set_note), "--vault", str(root)]) == 1
    assert "row s: source outside fields/sample" in capsys.readouterr().err
    row = questions.Row("q1", "mine", "one", "q", ["8080"], [], [("fields/mine/a b.md", "Port")])
    assert questions.grade(row, "It is 8080.\nSource: fields/mine/a b.md#Port")[0] == "correct"


def test_a_finished_run_note_is_never_replaced(tmp_path, capsys, monkeypatch):
    """Another run may write the note while this one asks, and its note stays."""
    root, set_note = vault(
        tmp_path, ["q1 | mine | one | port | 8080 |  | fields/mine/notes.md#Port"]
    )
    out = tmp_path / "runs/x.md"

    def ask(question, view, model):
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_text("first")
        return {"result": "8080", "is_error": False}, None

    monkeypatch.setattr(questions, "_ask", ask)
    monkeypatch.setattr(questions, "_version", lambda: "1.0")
    monkeypatch.setenv("XDG_CACHE_HOME", str(tmp_path / "cache"))
    arguments = ["run", "--set", str(set_note), "--vault", str(root), "--revision", "a"]
    assert questions.main([*arguments, "--out", str(out)]) == 1
    assert out.read_text() == "first"


def test_a_run_refuses_a_set_outside_the_vault_or_a_missing_claude(tmp_path, capsys, monkeypatch):
    """Both refusals come before any paid question, and `~` in the set path expands."""
    root, set_note = vault(
        tmp_path, ["q1 | mine | one | port | 8080 |  | fields/mine/notes.md#Port"]
    )
    monkeypatch.setattr(questions, "_ask", lambda *a: pytest.fail("asked a question"))
    monkeypatch.setenv("XDG_CACHE_HOME", str(tmp_path / "cache"))
    outside = tmp_path / "set.md"
    outside.write_text(set_note.read_text())
    out = str(tmp_path / "runs/x.md")
    arguments = ["run", "--vault", str(root), "--revision", "a", "--out", out]
    assert questions.main([*arguments, "--set", str(outside)]) == 1
    assert "is not a note in the vault" in capsys.readouterr().err
    monkeypatch.setenv("HOME", str(tmp_path))
    monkeypatch.setattr(questions, "CLAUDE", "no-such-claude")
    tilde = "~/vault/fields/mine/questions/README.md"
    assert questions.main([*arguments, "--set", tilde]) == 1
    assert "no no-such-claude command on PATH" in capsys.readouterr().err
    assert not Path(out).exists()
