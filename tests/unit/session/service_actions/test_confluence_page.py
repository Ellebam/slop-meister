"""Complete Confluence reads preserve children and refuse inconsistent snapshots."""

import pytest

from slopmeister.session.service_actions import confluence
from tests.support.service_client import Client

USER = {"type": "known", "username": "reader"}


def page(number=3, author="reader", identity="1"):
    return {
        "id": identity,
        "type": "page",
        "status": "current",
        "title": "Runbook",
        "version": {
            "number": number,
            "when": f"2026-01-{number:02d}T12:00:00Z",
            "by": {"username": author},
        },
        "body": {"storage": {"value": "<p>Body</p>", "representation": "storage"}},
        "space": {"key": "TEST"},
        "ancestors": [],
    }


def child(identity, kind="comment"):
    return {
        "id": identity,
        "type": kind,
        "body": {"storage": {"value": "Note", "representation": "storage"}},
        "extensions": {"inlineProperties": {}, "resolution": {}},
    }


def window(values=(), start=0, total=None):
    total = len(values) if total is None else total
    more = start + len(values) < total
    return {
        "start": start,
        "size": len(values),
        "totalSize": total,
        "results": list(values),
        "_links": {"next": "https://untrusted.invalid/secret"} if more else {},
    }


def read(client, mode="page"):
    return confluence.read(client, "reader", {"mode": mode, "id": "1"})


def test_page_returns_complete_body_and_paginated_children():
    comments = [child("2"), child("3")]
    attachments = [child("4", "attachment"), child("5", "attachment")]
    client = Client(
        USER,
        page(),
        window(comments[:1], 0, 2),
        window(comments[1:], 1, 2),
        window(attachments[:1], 0, 2),
        window(attachments[1:], 1, 2),
        page(),
    )
    result = read(client)
    assert result["page"]["body_storage"] == "<p>Body</p>"
    assert result["page"]["comments"] == comments
    assert result["page"]["attachments"] == attachments
    assert result["page"]["url"].endswith("pages/viewpage.action?pageId=1")
    assert result["coverage"]["comments"]["complete"] is True
    assert result["coverage"]["attachments"] == {
        "complete": True,
        "returned": 2,
        "binary_retrieved": False,
    }
    assert [query["start"] for _, query in client.calls[2:-1]] == [0, 1, 0, 1]
    assert all(path.startswith("rest/api/") for path, _ in client.calls)
    assert client.calls[-1] == ("rest/api/content/1", {"expand": "version"})
    assert not client.responses


def test_latest_edit_checks_history_and_returns_current_body():
    current, own = page(3, "another"), page(2)
    search = {"start": 0, "results": [current], "_links": {}}
    client = Client(USER, search, own, current, window(), window(), current)
    result = read(client, "latest-edited")
    assert result["page"]["version"]["number"] == 3
    assert result["page"]["latest_user_edit"] == {
        "number": 2,
        "when": "2026-01-02T12:00:00Z",
        "author": "reader",
    }
    assert client.calls[2] == (
        "rest/api/content/1",
        {"status": "historical", "version": 2, "expand": "version"},
    )
    assert not client.responses


@pytest.mark.parametrize("kind", ["comment", "attachment"])
@pytest.mark.parametrize("fault", ["duplicate", "changed-total", "invalid-kind"])
def test_incomplete_or_inconsistent_children_are_refused(kind, fault):
    first = window([child("2", kind)], 0, 2)
    second = window([child("3", kind)], 1, 2)
    if fault == "duplicate":
        second["results"][0]["id"] = "2"
    elif fault == "changed-total":
        second["totalSize"] = 3
    else:
        second["results"][0]["type"] = "page"
    responses = [USER, page(), *([window()] if kind == "attachment" else []), first, second]
    client = Client(*responses)
    expected = "CONTENT_CHANGED" if fault == "changed-total" else "RESPONSE_INVALID"
    with pytest.raises(ValueError, match=expected):
        read(client)
    assert client.calls[-1][0] == f"rest/api/content/1/child/{kind}"
    assert client.calls[-1][1]["start"] == 1


def test_version_change_during_child_collection_refuses_a_partial_result():
    client = Client(USER, page(), window(), window(), page(4))
    with pytest.raises(ValueError, match="CONTENT_CHANGED"):
        read(client)
    assert client.calls[-1] == ("rest/api/content/1", {"expand": "version"})
    assert not client.responses


def test_wrong_identity_cannot_read_page_content():
    client = Client(
        {"type": "known", "username": "someone-else"}, page(), window(), window(), page()
    )
    with pytest.raises(ValueError, match="IDENTITY_MISMATCH"):
        read(client)
    assert client.calls == [("rest/api/user/current", None)]


def test_missing_body_is_refused_before_collecting_children():
    content = page()
    content.pop("body")
    client = Client(USER, content, window(), window(), page())
    with pytest.raises(ValueError, match="RESPONSE_INVALID"):
        read(client)
    assert len(client.calls) == 2
