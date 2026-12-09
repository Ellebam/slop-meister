"""The store keeps the first answer, binds a question to its Run and stays inside its limits."""

import json
import sqlite3

import pytest

from slopmeister.session.decision_board import answers as board_answers
from slopmeister.session.decision_board import store as board_store
from tests.support.board import OTHER_RUN, QUESTION, RUN, rows, token


@pytest.fixture
def store(tmp_path):
    return tmp_path / "board.sqlite"


def posted(store, run=RUN, **changes):
    return board_store.post(store, (run, ""), (QUESTION | changes, ""))


def submit(store, number, form, choice, note):
    fields = {"note": [note]}
    if choice is not None:
        fields["choice"] = [str(choice)]
    return board_store.answer(store, board_store.Submission(number, form, fields))


def test_second_submit_cannot_replace_the_first_answer(store):
    number = posted(store)
    form = token(store, number)
    assert submit(store, number, form, 2, "") == "stored"
    assert submit(store, number, form, 1, "changed my mind") == "taken"
    answer = board_store.read(store, board_store.ReadRequest(RUN, number))["answer"]
    assert answer == {"choice": 2, "option": "Good morning", "note": ""}


def test_answer_stays_readable_until_the_agent_removes_it(store):
    """A pickup whose reply was lost on the way is simply run again."""
    number = posted(store)
    submit(store, number, token(store, number), None, "Use both.")
    first = board_store.read(store, board_store.ReadRequest(RUN, number))
    assert board_store.read(store, board_store.ReadRequest(RUN, number)) == first
    assert first["answer"] == {"choice": None, "option": None, "note": "Use both."}
    assert board_store.remove(store, RUN, number) == number
    assert rows(store) == []
    with pytest.raises(board_store.Refused, match=f"no question {number}"):
        board_store.read(store, board_store.ReadRequest(RUN, number))
    assert submit(store, number, "any", 1, "") == "gone"


def test_withdraw_refuses_an_answered_question_and_keeps_the_answer_for_pickup(store):
    """An answer that lands just before a withdrawal must not be lost."""
    answered, opened = posted(store), posted(store, title="Opened")
    submit(store, answered, token(store, answered), 1, "")
    with pytest.raises(board_store.Refused, match=f"question {answered} has an answer, run pickup"):
        board_store.withdraw(store, RUN, answered)
    assert board_store.read(store, board_store.ReadRequest(RUN, answered))["answer"]["choice"] == 1
    assert board_store.withdraw(store, RUN, opened) == opened
    assert [row["number"] for row in rows(store)] == [answered]


@pytest.mark.parametrize(
    "call",
    [
        lambda store, run, number: board_store.read(store, board_store.ReadRequest(run, number)),
        board_store.remove,
        board_store.withdraw,
    ],
    ids=["read", "remove", "withdraw"],
)
def test_another_run_cannot_read_or_remove_the_question(store, call):
    number = posted(store)
    with pytest.raises(board_store.Refused, match="for this Run"):
        call(store, OTHER_RUN, number)
    assert [row["number"] for row in rows(store)] == [number]


def test_listing_shows_only_the_named_runs_questions_and_never_an_answer(store):
    mine, theirs = posted(store), posted(store, run=OTHER_RUN)
    submit(store, mine, token(store, mine), 1, "private note")
    listing = board_store.listing(store, RUN)
    assert [item["number"] for item in listing] == [mine] and theirs != mine
    assert listing[0]["state"] == "answered"
    assert set(listing[0]) == {"number", "state", "title", "context", "recommendation", "options"}


def test_removed_number_is_never_issued_again(store):
    first = posted(store)
    board_store.remove(store, RUN, first)
    assert posted(store) == first + 1


def test_repeated_post_returns_the_stored_number_until_pickup(store):
    """A dropped SSH session hides a stored post, so the agent's repeat must not ask twice."""
    first = posted(store)
    assert posted(store) == first and len(rows(store)) == 1
    assert "key" not in board_store.listing(store, RUN)[0]
    submit(store, first, token(store, first), 1, "")
    assert posted(store) == first
    board_store.read(store, board_store.ReadRequest(RUN, first, consume=True))
    second = posted(store)
    board_store.dismiss(store, second, token(store, second))
    assert posted(store) == second
    with pytest.raises(board_store.Refused, match="removed from the board by the operator"):
        board_store.read(store, board_store.ReadRequest(RUN, second, consume=True))
    assert posted(store) == second + 1


def test_only_the_same_run_environment_and_question_count_as_a_repeat(store):
    first = posted(store)
    others = [
        posted(store, title="Another question"),
        posted(store, run=OTHER_RUN),
        board_store.post(store, (RUN, "mac"), (QUESTION, "")),
        board_store.post(store, (RUN, ""), (QUESTION, "slopmeister")),
    ]
    assert len({first, *others}) == 5


def test_a_full_board_still_returns_the_number_of_a_stored_post(store):
    numbers = [posted(store, title=f"Question {n}") for n in range(board_store.MAX_QUESTIONS)]
    assert posted(store, title="Question 0") == numbers[0]


@pytest.mark.parametrize(
    "changes",
    [
        {"title": "t" * 201},
        {"title": "   "},
        {"context": "c" * 4001},
        {"recommendation": "r" * 1001},
        {"options": ["o"] * 7},
        {"options": ["o" * 301]},
        {"options": [""]},
        {"options": "Hello"},
        {"title": "nul\x00byte"},
        {"answer": "preset"},
    ],
)
def test_question_outside_the_limits_is_refused_and_not_stored(store, changes):
    with pytest.raises(board_store.Refused):
        posted(store, **changes)
    assert rows(store) == []


def test_full_store_refuses_a_post_until_a_question_is_removed(store):
    numbers = [posted(store, title=f"Question {n}") for n in range(board_store.MAX_QUESTIONS)]
    with pytest.raises(board_store.Refused, match="the board is full"):
        posted(store)
    board_store.remove(store, RUN, numbers[0])
    assert posted(store) == numbers[-1] + 1


def test_answered_question_waiting_for_pickup_does_not_fill_the_board(store):
    """Bug: answers its dead Run never picks up count toward the limit and block every new post."""
    numbers = [posted(store, title=f"Question {n}") for n in range(board_store.MAX_QUESTIONS)]
    assert submit(store, numbers[0], token(store, numbers[0]), 1, "") == "stored"
    assert posted(store) == numbers[-1] + 1
    assert (
        board_store.read(store, board_store.ReadRequest(RUN, numbers[0]))["answer"]["choice"] == 1
    )
    with pytest.raises(board_store.Refused, match="the board is full"):
        posted(store, title="One too many")


@pytest.mark.parametrize(
    "form,choice,note",
    [
        ("wrong-token", 1, ""),
        (None, 4, ""),
        (None, 0, ""),
        (None, None, "  "),
        (None, 1, "n" * (board_answers.MAX_ANSWER + 1)),
    ],
)
def test_invalid_submit_is_refused_and_leaves_the_question_open(store, form, choice, note):
    number = posted(store)
    with pytest.raises(board_store.Refused):
        submit(store, number, form or token(store, number), choice, note)
    assert board_store.read(store, board_store.ReadRequest(RUN, number))["answer"] is None


@pytest.mark.parametrize(
    "run,environment",
    [
        ("run_XYZ", ""),
        ("../run_aaaaaa01", ""),
        (None, ""),
        (RUN, "Mac"),
        (RUN, "a b"),
        (RUN, None),
        ("bot:", "mac"),
        ("bot:Bob bin", "mac"),
        ("bot:Bobbin --to run:run_aaaaaa01", "mac"),
    ],
)
def test_address_refuses_a_run_or_environment_that_could_steer_the_notice(run, environment):
    with pytest.raises(board_store.Refused):
        board_store.address(run, environment)


def test_address_accepts_an_orca_bot_by_name():
    """A bot has no terminal behind a Run, so its questions and notices use its bot address."""
    assert board_store.address("bot:Bobbin", "mac") == ("bot:Bobbin", "mac")


def test_notice_is_pending_only_between_the_answer_and_its_delivery(store):
    number = board_store.post(store, (RUN, "mac"), (QUESTION, ""))
    assert board_store.pending(store) == []
    submit(store, number, token(store, number), 1, "")
    assert board_store.pending(store) == [
        {"number": number, "run": RUN, "environment": "mac", "removed": 0}
    ]
    board_store.delivered(store, number)
    assert board_store.pending(store) == []
    read = board_store.ReadRequest(RUN, number, environment="mac")
    assert board_store.read(store, read)["answer"]["choice"] == 1


def test_the_same_run_on_another_machine_cannot_reach_a_question(store):
    number = board_store.post(store, (RUN, "mac"), (QUESTION, ""))
    assert board_store.listing(store, RUN) == []
    for call in (
        lambda: board_store.read(store, board_store.ReadRequest(RUN, number)),
        lambda: board_store.withdraw(store, RUN, number),
        lambda: board_store.remove(store, RUN, number),
    ):
        with pytest.raises(board_store.Refused, match=f"no question {number} for this Run"):
            call()
    assert [item["number"] for item in board_store.listing(store, RUN, "mac")] == [number]


def test_existing_database_keeps_question_token_and_first_answer(store):
    first, second = posted(store), posted(store, title="Second")
    form = token(store, first)
    submit(store, second, token(store, second), 2, "legacy")
    with sqlite3.connect(store) as connection:
        connection.execute("ALTER TABLE question DROP COLUMN details")
    assert (
        board_store.read(store, board_store.ReadRequest(RUN, second))["answer"]["option"]
        == "Good morning"
    )
    assert [json.loads(row["details"]) for row in rows(store)] == [{}, {}]
    assert submit(store, first, form, 1, "") == "stored"
    assert posted(store) > second


@pytest.mark.parametrize(
    "changes",
    [
        {"plot": "forged"},
        {"input": {"type": "custom"}},
        {"input": {"type": "rank"}, "options": ["one"]},
        {"input": {"type": "number", "min": False, "max": 2}, "options": []},
        {"input": {"type": "range", "min": 0, "max": 101}, "options": []},
        {"input": {"type": "range", "min": 0, "max": 2, "step": 0.5}, "options": []},
        {"table": {"headers": ["a", "b"], "rows": [["a"]]}},
        {"table": {"headers": ["a"], "rows": [["x" * 201]]}},
        {"table": {"headers": ["a"], "rows": [["\ud800"]]}},
    ],
)
def test_invalid_rich_question_does_not_enter_board(store, changes):
    with pytest.raises(board_store.Refused):
        posted(store, **changes)
    assert rows(store) == []


@pytest.mark.parametrize(
    "kind,fields",
    [
        ("multiple", {"value": ["2", "2"]}),
        ("multiple", {"choice": ["2"], "note": ["extra field"]}),
        ("rank", {"value": ["1", "2", "2"]}),
        ("range", {"value": ["4", "2"], "use": ["yes"]}),
        ("number", {"value": ["2.5"], "use": ["yes"]}),
        ("number", {"value": ["6"], "use": ["yes"]}),
    ],
)
def test_invalid_or_untouched_answer_keeps_question_open(store, kind, fields):
    refusal(store, kind, fields)
    assert refusal(store, "rank", {"value": ["1", "2", "2"]}).startswith("Each option")
    assert refusal(store, "range", {"value": ["4", "2"], "use": ["yes"]}).startswith("The lower")


def test_a_partly_filled_rank_explains_how_to_finish(store):
    message = refusal(store, "rank", {"value": ["2", "", "3"]})
    assert message.startswith("Choose an option for every rank")


@pytest.mark.parametrize(
    "kind, fields, instruction",
    [
        ("multiple", {}, "Tick at least one option"),
        ("rank", {"value": ["", "", ""]}, "Rank every option"),
        ("number", {"value": ["2"]}, "Move the slider and tick Use this selection"),
        ("range", {"value": ["2", "4"]}, "Move the sliders and tick Use this selection"),
    ],
)
def test_empty_answers_explain_what_to_do_for_each_input(store, kind, fields, instruction):
    assert refusal(store, kind, fields).startswith(instruction)


def refusal(store, kind, fields):
    """The message the operator reads beside the card, and a check that the card stays open."""
    question = {"input": {"type": kind}}
    if kind in ("number", "range"):
        question = {"input": {"type": kind, "min": 0, "max": 5}, "options": []}
    number = posted(store, **question)
    with pytest.raises(board_store.Refused) as error:
        board_store.answer(store, board_store.Submission(number, token(store, number), fields))
    assert board_store.read(store, board_store.ReadRequest(RUN, number))["answer"] is None
    return str(error.value)
