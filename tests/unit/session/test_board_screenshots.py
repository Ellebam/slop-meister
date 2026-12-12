"""A question's screenshots: the agent sends them, the store keeps them while the question is open
and the phone reads them one by one."""

import base64
from contextlib import closing
import json
from pathlib import Path
import sqlite3
from types import SimpleNamespace

import pytest

from slopmeister.session import board
from slopmeister.session.decision_board import service as board_service
from slopmeister.session.decision_board import store as board_store
from slopmeister.session.decision_board import web as board_web
from tests.support.board import (
    JPEG,
    OPERATOR,
    QUESTION,
    RUN,
    images,
    page,
    png,
    rows,
    settings,
    stdin,
    token,
)
from tests.support.board import mac as mac

IKARUS = "https://ikarus.example.test"
LOGIN = {board_web.LOGIN_HEADER: OPERATOR}


@pytest.fixture
def store(tmp_path):
    return tmp_path / "board.sqlite"


def posted(store, run=RUN, **changes):
    return board_store.post(store, (run, ""), (QUESTION | changes, ""))


def submit(store, number, form, choice, note):
    fields = {"note": [note], "choice": [str(choice)]}
    return board_store.answer(store, board_store.Submission(number, form, fields))


def encoded(*files):
    return [base64.b64encode(data).decode() for data in files]


def test_images_keep_their_order_and_their_digests_join_the_repeat_key(store):
    """The phone shows the evidence in order, and other screenshots make a new question."""
    first = posted(store, images=encoded(png(), JPEG))
    assert posted(store, images=encoded(png(), JPEG)) == first
    other = posted(store, images=encoded(JPEG, png()))
    assert other != first
    [shown] = [item for item in board_store.opened(store) if item["number"] == first]
    assert shown["images"] == [
        {"position": 1, "type": "image/png", "bytes": len(png())},
        {"position": 2, "type": "image/jpeg", "bytes": len(JPEG)},
    ]
    assert board_store.image(store, first, 2) == {
        "number": first,
        "position": 2,
        "type": "image/jpeg",
        "data": encoded(JPEG)[0],
    }
    with pytest.raises(board_store.Refused, match=f"no image 3 on open question {first}"):
        board_store.image(store, first, 3)


def _raw(store, statement, number):
    """An older board binary after a rollback, which knows nothing about images."""
    with closing(sqlite3.connect(store)) as connection:
        connection.execute(statement, (number,))
        connection.commit()


@pytest.mark.parametrize(
    "close",
    [
        lambda store, n: submit(store, n, token(store, n), 1, ""),
        lambda store, n: board_store.dismiss(store, n, token(store, n)),
        lambda store, n: board_store.withdraw(store, RUN, n),
        lambda store, n: board_store.remove(store, RUN, n),
        lambda store, n: _raw(store, "DELETE FROM question WHERE number = ?", n),
        lambda store, n: _raw(store, "UPDATE question SET answer = '{}' WHERE number = ?", n),
    ],
    ids=["answer", "operator-removal", "withdraw", "remove", "old-delete", "old-answer"],
)
def test_a_closed_question_keeps_no_screenshot(store, close):
    number, kept = (
        posted(store, images=encoded(png())),
        posted(store, title="Kept", images=encoded(JPEG)),
    )
    close(store, number)
    assert images(store) == [(kept, 1, "image/jpeg")]
    with pytest.raises(board_store.Refused, match=f"no image 1 on open question {number}"):
        board_store.image(store, number, 1)


# One pixel byte of a PNG changed, so its chunk checksum no longer matches.
DAMAGED = bytes(byte ^ (at == 41) for at, byte in enumerate(png()))
# A real JPEG without its frame header, so no browser knows its size.
SOF = JPEG.index(b"\xff\xc0")
FRAME_END = SOF + 2 + int.from_bytes(JPEG[SOF + 2 : SOF + 4])
NO_FRAME = JPEG[:SOF] + JPEG[FRAME_END:]
SOS = JPEG.index(b"\xff\xda")
NO_SCAN = JPEG[: SOS + 2 + int.from_bytes(JPEG[SOS + 2 : SOS + 4])] + b"\xff\xd9"


@pytest.mark.parametrize(
    "value,message",
    [
        (encoded(*[png()] * 5), "at most 4"),
        ("not a list", "at most 4"),
        ([7], "base64 text of at most 1 MiB"),
        (["@@@="], "base64 text of at most 1 MiB"),
        (encoded(png()[:-12] + b"\x00" * (1024 * 1024 - len(png()) + 13) + png()[-12:]), "1 MiB"),
        (encoded(b"GIF89a" + b"\x00" * 16), "complete PNG or JPEG"),
        (encoded(b"<svg xmlns='http://www.w3.org/2000/svg'/>"), "complete PNG or JPEG"),
        (encoded(png()[:8] + b"\x00" * 32), "complete PNG or JPEG"),
        (encoded(png()[:-12]), "complete PNG or JPEG"),
        (encoded(JPEG[:-2]), "complete PNG or JPEG"),
        # The signature, header and end of a PNG with no pixel data in between.
        (encoded(png()[:33] + png()[-12:]), "complete PNG or JPEG"),
        (encoded(b"\xff\xd8\xff\xe0" + bytes(16) + b"\xff\xd9"), "complete PNG or JPEG"),
        (encoded(DAMAGED), "complete PNG or JPEG"),
        (encoded(NO_FRAME), "complete PNG or JPEG"),
        (encoded(JPEG[: FRAME_END - 2]), "complete PNG or JPEG"),
        (encoded(NO_SCAN), "complete PNG or JPEG"),
    ],
    ids=[
        "five",
        "not-list",
        "not-text",
        "bad-base64",
        "over-1MiB",
        "gif",
        "svg",
        "signature-only",
        "cut-png",
        "cut-jpeg",
        "no-pixels-png",
        "markers-only-jpeg",
        "damaged-png",
        "no-frame-jpeg",
        "cut-off-jpeg",
        "no-scan-jpeg",
    ],
)
def test_an_image_outside_the_limits_refuses_the_whole_question(store, value, message):
    with pytest.raises(board_store.Refused, match=message):
        posted(store, images=value)
    assert rows(store) == [] and images(store) == []


def test_an_image_of_exactly_1_mib_is_stored(store):
    """A screenshot at the documented limit reaches the phone."""
    whole = png(total=1024 * 1024)
    number = posted(store, images=encoded(whole))
    assert board_store.image(store, number, 1)["data"] == encoded(whole)[0]


def shot(config, number, position, origin=IKARUS):
    return page(config, "GET", f"/api/image/{number}/{position}", {"Origin": origin, **LOGIN})


def test_the_phone_reads_each_screenshot_of_an_open_question_only(tmp_path):
    config = settings(tmp_path, ikarus_origins=IKARUS)
    files = encoded(png(), JPEG)
    number = posted(Path(config["store"]), images=files)
    listing = page(config, "GET", "/api/questions", {"Origin": IKARUS, **LOGIN})
    [listed] = json.loads(listing.text)["questions"]
    assert [item["type"] for item in listed["images"]] == ["image/png", "image/jpeg"]
    reply = shot(config, number, 2)
    assert reply.status == 200
    assert reply.headers["Access-Control-Allow-Origin"] == IKARUS
    assert reply.headers["Cache-Control"] == "no-store"
    assert json.loads(reply.text) == {
        "number": number,
        "position": 2,
        "type": "image/jpeg",
        "data": files[1],
    }
    assert shot(config, number, 1, origin="https://elsewhere.example.test").status == 403
    assert page(config, "GET", f"/api/image/{number}/1", {"Origin": IKARUS}).status == 403
    assert shot(config, number, 3).status == 404
    submit(Path(config["store"]), number, token(Path(config["store"]), number), 1, "")
    reply = shot(config, number, 1)
    assert reply.status == 404 and "no image 1" in json.loads(reply.text)["error"]


def test_a_local_post_with_screenshots_says_only_ikarus_shows_them(mac, monkeypatch, capsys):
    """The local board page has no images, so the agent must not send the operator there."""
    (mac.home / "a.png").write_bytes(png())
    monkeypatch.chdir(mac.home)
    monkeypatch.setenv("XDG_STATE_HOME", str(mac.home / "state"))
    unreachable = SimpleNamespace(returncode=255, stdout=b"")
    monkeypatch.setattr(board.subprocess, "run", lambda *args, **options: unreachable)
    monkeypatch.setattr(board_service, "call", lambda config, request: {"number": 3})
    stdin(monkeypatch, QUESTION)
    assert board.main(["post", "--run", RUN, "--image", "a.png"]) == 0
    shown = capsys.readouterr()
    assert json.loads(shown.out) == {"number": 3, "board": "local"}
    assert "the local board page shows no screenshots, only Ikarus does" in shown.err


def test_mac_post_sends_each_screenshot_in_the_order_named(mac, monkeypatch, capsys):
    (mac.home / "a.png").write_bytes(png())
    (mac.home / "b.jpg").write_bytes(JPEG)
    monkeypatch.chdir(mac.home)
    stdin(monkeypatch, QUESTION)
    mac.replies.extend(
        [{"questions": []}, {"number": 7, "url": "https://board.example.test:8445/"}]
    )
    assert board.main(["post", "--run", RUN, "--image", "a.png", "--image", "b.jpg"]) == 0
    shown = capsys.readouterr()
    assert json.loads(shown.out)["number"] == 7 and "only Ikarus" not in shown.err
    sent = mac.calls[-1][1]["question"]["images"]
    assert [base64.b64decode(item) for item in sent] == [png(), JPEG]


@pytest.mark.parametrize(
    "files,message",
    [
        ({"a.gif": b"GIF89a" + bytes(16)}, "a.gif: each image must be a complete PNG or JPEG file"),
        (
            {"a.png": png()[:-12] + bytes(1024 * 1024) + png()[-12:]},
            "a.png is not a file of at most 1 MiB",
        ),
        ({f"{n}.png": png(n) for n in range(5)}, "images must be a list of at most 4"),
        ({}, "missing.png"),
    ],
    ids=["gif", "over-1MiB", "five", "missing"],
)
def test_a_bad_screenshot_stops_the_post_before_any_request(
    mac, monkeypatch, capsys, files, message
):
    for name, data in files.items():
        (mac.home / name).write_bytes(data)
    monkeypatch.chdir(mac.home)
    stdin(monkeypatch, QUESTION)
    flags = [flag for name in files or ["missing.png"] for flag in ("--image", name)]
    assert board.main(["post", "--run", RUN, *flags]) == 1
    assert message in capsys.readouterr().err
    assert mac.calls == []
