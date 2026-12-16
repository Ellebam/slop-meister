"""Check action text and single-use pickup against the Python contract."""

import json
import sqlite3

from slopmeister.session.decision_board import actions


def local_actions(home, cfg, call, deny, web):
    action = {
        "kind": "merge",
        "target": {
            "forge": "github",
            "repository": "example.invalid/a/b",
            "branch": "test",
            "pull_request": 1,
            "head": "a" * 40,
            "base": "b" * 40,
        },
    }
    question = {"title": "Synthetic", "actions": [action]}
    if not cfg["actions"]:
        deny("post", question=question)
    else:
        for i in [1, 2]:
            if i == 2:
                action = {
                    "kind": "commit",
                    "text": "Test",
                    "target": {
                        "directory": "/demo",
                        "branch": "test",
                        "head": "a" * 40,
                        "tree": "b" * 40,
                    },
                }
                question["actions"] = [action]
            assert call("post", question=question)["number"] == i
            token = json.loads(web("/api/questions")[1])["questions"][0]["token"]
            code, _ = web(f"/api/answer/{i}", {"action": 1, "token": token})
            assert code == (400 if i == 1 else 200)
        deny("take", number=2, expect=[action])
        stale = dict(action, text="Different")
        answer = call("take", number=2, expect=stale)["answer"]
        assert answer["matched"] is None
        assert answer["reason"] == "the pressed action differs from the fresh read"
        batch(call, deny, web, action, stale)
        gitlab(call, deny)
        pickup(home, call, deny, web, action)


def batch(call, deny, web, action, stale):
    shown = [action, dict(action, text="Second"), dict(action, text="Third")]
    question = {"title": "Batch", "actions": shown, "approve_all": True}
    n = call("post", question=question)["number"]
    record = json.loads(web("/api/questions")[1])["questions"][0]
    assert web(f"/api/answer/{n}", {"action": "all", "token": record["token"]})[0] == 200
    deny("take", number=n, expect=[action])
    expect = [action, None, stale]
    record["answer"] = {"type": "action", "source": "local", "all": True, "note": ""}
    answer = call("take", number=n, expect=expect)["answer"]
    assert answer == actions.taken(record, expect)
    assert [item["action"] for item in answer["matched"]] == [1]
    assert [item["action"] for item in answer["refused"]] == [2, 3]
    deny("take", number=n, expect=shown)


def gitlab(call, deny):
    target = {
        "forge": "gitlab",
        "repository": "example.invalid/a/b",
        "pull_request": 1,
        "body_file": "/demo/body",
    }
    action = {"kind": "pr-comment", "target": target, "text": "See /docs"}
    question = {"title": "Comment", "actions": [action]}
    n = call("post", question=question)["number"]
    assert call("withdraw", number=n) == {"removed": n}
    for separator in "\r\n\v\f\x1c\x1d\x1e\x85\u2028\u2029":
        action["text"] = f"Looks good{separator}  /merge"
        deny("post", question=question)


def pickup(home, call, deny, web, action):
    for source, expected in (("local", None), (None, action), ("other", action)):
        question = {"title": "Pickup", "actions": [action]}
        n = call("post", question=question)["number"]
        record = json.loads(web("/api/questions")[1])["questions"][0]
        answer = {"type": "action", "value": 1, "note": "Test"}
        if source:
            answer["source"] = source
        with sqlite3.connect(home / "state/slopmeister/board/board.sqlite3") as db:
            db.execute("UPDATE question SET answer=? WHERE number=?", (json.dumps(answer), n))
        record["answer"] = answer
        args = {} if expected is None else {"expect": expected}
        result = call("take", number=n, **args)["answer"]
        assert result == actions.taken(record, expected)
        deny("take", number=n, expect=action)
