"""Jira and Confluence context reads preserve their bounded operation."""

from collections import deque
import json
import shutil
import subprocess
import sys

import pytest

from slopmeister.session.service_actions import (
    confluence,
    jira,
    native_gate,
    process,
    provider,
    wire,
)
from slopmeister.session.service_actions.constants import LIMIT
from tests.integration.install.helpers import ROOT, consumer


@pytest.mark.parametrize(
    "action,args,mode",
    [
        ("jira-read", ["--issue", "TEST-7"], "issue"),
        (
            "confluence-read",
            ["--search", "release notes", "--space", "TEST", "--start", "25"],
            "search",
        ),
        ("confluence-read", ["--title", "release"], "title"),
        *[("confluence-read", ["--" + mode, "🙂" * 1024], mode) for mode in ("search", "title")],
        ("confluence-read", ["--spaces"], "spaces"),
        ("confluence-read", ["--pages-in-space", "~reader"], "pages-in-space"),
        ("confluence-read", ["--children", "123", "--limit", "10"], "children"),
        ("jira-read", ["--permissions", "TEST"], "permissions"),
        ("confluence-read", ["--permissions", "123"], "permissions"),
    ],
)
def test_context_selectors_reach_only_the_named_operation(
    tmp_path, monkeypatch, action, args, mode
):
    module, data, _ = consumer(tmp_path, monkeypatch)
    data["action"] = action
    assert module.operation(data, args)["mode"] == mode


@pytest.mark.parametrize(
    "action,args",
    [
        *[
            ("jira-read", ["--issue", value])
            for value in (
                "",
                "../TEST-1",
                "https://example.invalid/TEST-1",
                "TEST-0",
                "test-1",
                "TEST-1;id",
                "TEST-1\n",
            )
        ],
        ("jira-read", ["--issue", "TEST-1", "--issue", "TEST-2"]),
        ("confluence-read", ["--pages-in-space", ".."]),
        ("confluence-read", ["--pages-in-space", "a/b"]),
        ("confluence-read", ["--search", "--spaces"]),
        ("confluence-read", ["--search", "term\x85text"]),
        *[("confluence-read", ["--" + mode, "🙂" * 1025]) for mode in ("search", "title")],
        ("confluence-read", ["--search", "x", "--limit", "0"]),
        ("confluence-read", ["--search", "x", "--start", "-1"]),
        ("confluence-read", ["--spaces", "--limit", "101"]),
        ("confluence-read", ["--spaces", "--limit", "1", "--limit", "2"]),
        ("confluence-read", ["--page", "1", "--start", "0"]),
    ],
)
def test_context_selector_rejection_precedes_credential_resolution(
    tmp_path, monkeypatch, action, args
):
    module, data, _ = consumer(tmp_path, monkeypatch)
    data["action"] = action
    (tmp_path / "config.json").write_text(json.dumps(data))
    monkeypatch.setattr(module, "service_token", lambda *_args: pytest.fail("credentials touched"))
    with pytest.raises(ValueError, match="ARGUMENTS_NOT_SUPPORTED"):
        module.fetch(args)


@pytest.mark.parametrize("action,value", [("jira-write", "TEST"), ("confluence-write", "123")])
def test_write_actions_no_longer_offer_the_permissions_probe(tmp_path, monkeypatch, action, value):
    module, data, _ = consumer(tmp_path, monkeypatch)
    data["action"] = action
    with pytest.raises(ValueError, match="ARGUMENTS_NOT_SUPPORTED"):
        module.operation(data, ["--permissions", value])


class Client:
    def __init__(self, *responses):
        self.origin = "https://jira.example.invalid"
        self.responses = deque(responses)
        self.calls = []

    def get(self, path, query=None):
        self.calls.append((path, query))
        return self.responses.popleft()

    def url(self, path, query=None):
        return self.origin + "/" + path + ("?pageId=" + query["pageId"] if query else "")


def _jira_context():
    issue = {
        "id": "7",
        "key": "TEST-7",
        "names": {"description": "Description"},
        "schema": {"description": {"type": "string"}},
        "transitions": [],
        "fields": {"description": "Visible", "updated": "2026-09-15", "comment": {"total": 1}},
    }
    client = Client(
        {"name": "reader"},
        issue,
        [],
        {"startAt": 0, "total": 1, "comments": [{"id": "1", "body": "Visible"}]},
        {"id": "7", "key": "TEST-7", "fields": {"updated": "2026-09-15"}},
    )
    return jira.read(client, "reader", {"mode": "issue", "key": "TEST-7"})


def _confluence_context():
    page = {
        "id": "8",
        "type": "page",
        "status": "current",
        "title": "Visible",
        "space": {"key": "TEST"},
        "version": {"number": 1},
    }
    client = Client(
        {"type": "known", "username": "reader"},
        {"start": 0, "size": 1, "totalSize": 1, "results": [page], "_links": {}},
    )
    return confluence.read(
        client, "reader", {"mode": "search", "text": "Visible", "start": 0, "limit": 25}
    )


def test_jira_context_and_confluence_research_preserve_complete_visible_data():
    jira_result = _jira_context()
    confluence_result = _confluence_context()
    assert jira_result["issue"]["fields"]["comment"]["comments"][0]["body"] == "Visible"
    assert confluence_result["results"][0]["title"] == "Visible"


def test_context_output_serializer_keeps_control_characters_and_checks_final_bytes():
    value = {"body": '\x00\x7f\x85\x9f\n\\"é🙂'}
    encoded = wire.encode(value)
    assert json.loads(encoded) == value
    assert all(not 127 <= ord(char) <= 159 for char in encoded.decode())
    with pytest.raises(ValueError, match="ACTION_OUTPUT_LIMIT"):
        wire.encode({"body": "\x85" * (LIMIT // 3)})


PROBES = {
    "jira-read": (
        "TEST",
        [
            {"name": "reader"},
            {
                "permissions": {
                    "BROWSE_PROJECTS": {"havePermission": True},
                    "EDIT_ISSUES": {"havePermission": False},
                }
            },
        ],
        [("rest/api/2/myself", None), ("rest/api/2/mypermissions", {"projectKey": "TEST"})],
        {"project": "TEST", "permissions": {"BROWSE_PROJECTS": True, "EDIT_ISSUES": False}},
    ),
    "confluence-read": (
        "123",
        [
            {"type": "known", "username": "reader"},
            {
                "operations": [
                    {"operation": "update", "targetType": "page"},
                    {"operation": "read", "targetType": "page"},
                ]
            },
        ],
        [("rest/api/user/current", None), ("rest/api/content/123", {"expand": "operations"})],
        {"page": "123", "permissions": ["read:page", "update:page"]},
    ),
}


@pytest.mark.parametrize("action", PROBES)
def test_permissions_probe_runs_as_a_read_without_the_write_gate(tmp_path, monkeypatch, action):
    value, responses, calls, expected = PROBES[action]
    module, data, _ = consumer(tmp_path, monkeypatch)
    data["action"] = action
    del data["password_ref"], data["certificate_document"]
    (tmp_path / "config.json").write_text(json.dumps(data))
    monkeypatch.setattr(native_gate, "require_consumer", lambda *_: pytest.fail("write gate"))
    # The fake client has no send method, so any write attempt fails the test.
    client = Client(*responses)
    monkeypatch.setattr(provider, "_client", lambda _data: client)
    steps = []

    def invoke(run):
        steps.append(run.argv[1])
        if run.argv[1] == "user":
            identity = dict(id=data["account_id"], type="SERVICE_ACCOUNT", state="ACTIVE")
            return json.dumps(identity).encode()
        if run.argv[1] == "vault":
            return json.dumps([dict(id=data["vault_id"], name=data["vault_name"])]).encode()
        return wire.encode(provider.read(json.loads(run.payload)))

    monkeypatch.setattr(module, "invoke", invoke)
    result = json.loads(module.fetch(["--permissions", value]))
    success = {"jira-read": "JIRA_CONTEXT_PASS", "confluence-read": "CONFLUENCE_FETCH_PASS"}
    assert result == dict(expected, result=success[action], user="reader", operation="permissions")
    assert steps == ["user", "vault", "run"]
    assert client.calls == calls


@pytest.mark.parametrize(
    "module,identity,operation,answer",
    [
        *[
            (jira, {"name": "reader"}, {"mode": "permissions", "project": "TEST"}, answer)
            for answer in ([], {"permissions": []})
        ],
        *[
            (
                confluence,
                {"type": "known", "username": "reader"},
                {"mode": "permissions", "id": "123"},
                answer,
            )
            for answer in (
                [],
                {"operations": {}},
                {"operations": ["update"]},
                {"operations": [{}]},
                {"operations": [{"operation": "update", "targetType": ["page"]}]},
                {"operations": [{"operation": "", "targetType": "page"}]},
            )
        ],
    ],
)
def test_permissions_probe_refuses_a_malformed_provider_answer(module, identity, operation, answer):
    with pytest.raises(ValueError, match="^RESPONSE_INVALID$"):
        module.read(Client(identity, answer), "reader", operation)


def _scenarios():
    return {
        ".codex": (
            "jira-read",
            {"mode": "issue", "key": "TEST-7"},
            [
                {"name": "reader"},
                {
                    "id": "7",
                    "key": "TEST-7",
                    "fields": {"updated": "now", "comment": {"total": 0}},
                    "transitions": [{"id": "31", "name": "Begin ", "to": {"name": "In Progress"}}],
                },
                [],
                {"startAt": 0, "total": 0, "comments": []},
                {"id": "7", "key": "TEST-7", "fields": {"updated": "now"}},
            ],
            "JIRA_CONTEXT_PASS",
        ),
        ".claude": (
            "confluence-read",
            {"mode": "spaces", "start": 0, "limit": 25},
            [
                {"type": "known", "username": "reader"},
                {"start": 0, "size": 0, "totalSize": 0, "results": [], "_links": {}},
            ],
            "CONFLUENCE_FETCH_PASS",
        ),
    }


def _run_delivered(tmp_path, tool: str, scenario):
    action, operation, responses, expected = scenario
    action_root = tmp_path / tool / "service-actions/example"
    shutil.copytree(ROOT / "slopmeister/session/service_actions", action_root / "service_actions")
    script = (
        "from service_actions import provider\n"
        + f"responses={responses!r}\n"
        + "provider.runtime.require_interpreter=lambda: None\n"
        + "provider.transport.send=lambda request: responses.pop(0)\n"
        + "raise SystemExit(provider.main([]))\n"
    )
    payload = dict(
        origin="https://jira.example.invalid",
        expected_user="reader",
        action=action,
        operation=operation,
    )
    result = subprocess.run(
        [sys.executable, "-c", script],
        cwd=action_root,
        env={"PATH": "/usr/bin:/bin", "JIRA_PAT": "disposable"},
        input=json.dumps(payload),
        capture_output=True,
        text=True,
        timeout=15,
    )
    assert result.returncode == 0, result.stderr + result.stdout
    output = json.loads(result.stdout)
    assert output["result"] == expected
    if action == "jira-read":
        assert output["issue"]["transitions"] == responses[1]["transitions"]


def test_context_driver_reads_printed_chunks_through_both_delivered_chains(tmp_path):
    for tool, scenario in _scenarios().items():
        _run_delivered(tmp_path, tool, scenario)


def test_context_deadline_includes_credential_setup_instead_of_resetting_it(tmp_path, monkeypatch):
    module, data, _ = consumer(tmp_path, monkeypatch)
    data["action"] = "jira-read"
    del data["password_ref"], data["certificate_document"]
    (tmp_path / "config.json").write_text(json.dumps(data))
    now = [1000.0]
    monkeypatch.setattr(module.time, "monotonic", lambda: now[0])

    def invoke(run):
        assert run.deadline == 1300.0
        if run.argv[1] == "user":
            now[0] += 100
            identity = dict(id=data["account_id"], type="SERVICE_ACCOUNT", state="ACTIVE")
            return json.dumps(identity).encode()
        if run.argv[1] == "vault":
            now[0] += 100
            return json.dumps([dict(id=data["vault_id"], name=data["vault_name"])]).encode()
        assert json.loads(run.payload)["remaining_ms"] == 99000
        return b'{"result":"JIRA_CONTEXT_PASS"}'

    monkeypatch.setattr(module, "invoke", invoke)
    assert json.loads(module.fetch(["--issue", "TEST-7"]))["result"] == "JIRA_CONTEXT_PASS"


def test_expired_deadline_refuses_before_starting_another_child(monkeypatch):
    monkeypatch.setattr(
        process.subprocess, "Popen", lambda *_a, **_k: pytest.fail("child launched")
    )
    with pytest.raises(ValueError, match="ACTION_TIMEOUT"):
        process.invoke(process.Run(["unused"], {}, deadline=process.time.monotonic() - 1))
