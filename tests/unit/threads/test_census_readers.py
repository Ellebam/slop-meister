"""Native usage shapes, mirrors and absent fields have distinct meanings."""

import json

import pytest

from slopmeister.threads.census import readers, report
from slopmeister.threads.census.records import Interval, stamp


def window(end="2026-11-08T00:00:00Z"):
    start, stop = stamp("2026-10-03T00:00:00Z"), stamp(end)
    assert start and stop
    return Interval(start, stop)


def log(tmp_path, rows):
    path = tmp_path / "rollout-example.jsonl"
    path.write_text("".join(json.dumps(row) + "\n" for row in rows))
    return path


def assistant(usage, **fields):
    return {
        "type": "assistant",
        "timestamp": "2026-10-05T00:00:00Z",
        "message": {"id": "one", "model": "claude-sample", "usage": usage},
        **fields,
    }


def token(input_tokens, cumulative, timestamp="2026-10-05T00:00:00Z"):
    last = {"output_tokens": 3, "total_tokens": 13}
    if input_tokens is not None:
        last["input_tokens"] = input_tokens
    return {
        "type": "event_msg",
        "timestamp": timestamp,
        "payload": {
            "type": "token_count",
            "info": {
                "last_token_usage": last,
                "total_token_usage": {"input_tokens": cumulative, "output_tokens": 3},
            },
        },
    }


def test_claude_streaming_and_missing_usage(tmp_path):
    usage = {
        "input_tokens": 10,
        "cache_read_input_tokens": 20,
        "cache_creation_input_tokens": 0,
        "output_tokens": 1,
    }
    rows = [
        assistant(usage),
        assistant({**usage, "output_tokens": 8}),
        assistant({"input_tokens": 1}, uuid="different"),
    ]
    rows[-1]["message"]["id"] = "two"
    session = readers.claude(log(tmp_path, rows))
    assert len(session.requests) == 2
    assert (session.requests[0].context, session.requests[0].output) == (30, 8)
    assert session.requests[1].context is None
    assert session.requests[1].output is None


def test_codex_mirror_zero_and_unknown_are_not_the_same(tmp_path):
    rows = [
        {"type": "session_meta", "payload": {"cwd": "/scratch/sample-task"}},
        {"type": "turn_context", "payload": {"model": "gpt-sample"}},
        token(10, 10),
        token(10, 10),
        {"type": "compacted", "timestamp": "2026-10-05T01:00:00Z", "payload": {}},
        token(0, 20),
        token(None, 30),
        token(15, 45),
    ]
    session = readers.codex(log(tmp_path, rows))
    assert [request.context for request in session.requests] == [10, None, 15]
    assert session.requests[-1].model == "gpt-sample"
    assert session.compactions[0].before == 10


def test_cell_names_the_tier_of_its_model(tmp_path):
    """Bug: the weekly reader cannot split tokens by tier, or a made-up model counts as default."""
    rows = [
        {"type": "session_meta", "payload": {"cwd": "/scratch/sample-task"}},
        {"type": "turn_context", "payload": {"model": "gpt-6.1-terra"}},
        token(10, 10),
        {"type": "turn_context", "payload": {"model": "gpt-6.2-sol"}},
        token(10, 20),
        {"type": "turn_context", "payload": {"model": "gpt-sample"}},
        token(10, 30),
    ]
    session = readers.codex(log(tmp_path, rows))
    interval = window()
    cells = report.cells([session], interval, "local", set())
    assert {cell["model"]: cell["tier"] for cell in cells} == {
        "gpt-6.1-terra": "light",
        "gpt-6.2-sol": "default",
        "gpt-sample": "other",
    }


def test_event_only_weeks_and_limit_timestamps_are_clipped(tmp_path):
    hit = token(10, 10, "2026-09-30T00:00:00Z")
    hit["payload"]["rate_limits"] = {"primary": {"used_percent": 100}}
    edge = token(5, 35)
    edge["payload"]["rate_limits"] = {"secondary": {"used_percent": 100}}
    boundary = {"type": "compacted", "timestamp": "2026-10-11T00:00:00Z"}
    session = readers.codex(log(tmp_path, [hit, token(20, 30), edge, boundary]))
    interval = window()
    cells = report.cells([session], interval, "local", set())
    assert sum(cell["limit_hits"] for cell in cells) == 1
    event_cell = next(cell for cell in cells if cell["week"] == "W2")
    assert event_cell["compactions"] == 1
    assert event_cell["mean_context"] is None


def test_untrusted_shapes_and_boolean_counts_stay_unknown(tmp_path):
    rows = [assistant(["unsupported"]), assistant({"input_tokens": True})]
    rows[-1]["message"]["id"] = "two"
    session = readers.claude(log(tmp_path, rows))
    assert all(request.context is None for request in session.requests)


@pytest.mark.parametrize("mark", report.DELIVERED_MARKS)
def test_delivered_worker_and_native_auxiliary_roles(tmp_path, mark):
    """Bug: a session delivered before or after the session manager was retired drops out of
    the worker count, or a former manager copy counts as a role that no longer exists."""
    workspace = tmp_path / "sample-job"
    workspace.mkdir()
    (workspace / "AGENTS.md").write_text(mark + "\nRules for a session dispatched as a manager.")
    usage = {
        "input_tokens": 1,
        "cache_read_input_tokens": 0,
        "cache_creation_input_tokens": 0,
        "output_tokens": 1,
    }
    session = readers.claude(log(tmp_path, [assistant(usage, cwd=str(workspace))]))
    assert report.classification(session, {"sample"}) == ("sample", "worker")
    session = readers.codex(
        log(
            tmp_path,
            [
                {
                    "type": "session_meta",
                    "payload": {
                        "cwd": str(workspace),
                        "source": {"subagent": {"other": "guardian"}},
                    },
                },
                {
                    "type": "session_meta",
                    "payload": {"cwd": "/scratch/copied-parent", "source": "exec"},
                },
                token(10, 10),
            ],
        )
    )
    assert report.classification(session, {"sample"}) == ("sample", "review")


def test_unreadable_source_roots_are_not_reported_as_missing(tmp_path, monkeypatch):
    from slopmeister.threads.census import cli

    def denied(root, *, onerror):
        onerror(PermissionError("PRIVATE_PATH_SENTINEL"))
        return iter(())

    monkeypatch.setattr(cli.os, "walk", denied)
    sessions, coverage = cli._scan(tmp_path)
    assert sessions == []
    assert coverage["source_roots"] == {
        "claude": "unreadable",
        "codex": "unreadable",
        "agy": "missing",
    }
    assert coverage["unreadable_files"] == 0
    assert coverage["unreadable_roots"] == 2
    assert "PRIVATE_PATH_SENTINEL" not in repr(coverage)


def user(text, timestamp, **fields):
    return {"type": "user", "timestamp": timestamp, "message": {"content": text}, **fields}


def queued(text, origin, **fields):
    attachment = {"type": "queued_command", "prompt": text, "origin": {"kind": origin}}
    record = {"type": "attachment", "timestamp": "2026-10-05T00:04:00Z", "attachment": attachment}
    return {**record, **fields}


def test_claude_message_kinds_and_triggers(tmp_path):
    usage = {"input_tokens": 1, "output_tokens": 1}
    rows = [
        user("Mode: spine kickoff", "2026-10-05T00:00:00Z"),
        assistant(usage),
        user([{"type": "tool_result", "content": "x"}], "2026-10-05T00:00:01Z"),
        user("sidechain prompt", "2026-10-05T00:00:02Z", isSidechain=True),
        user("<system-reminder>meta</system-reminder>", "2026-10-05T00:00:03Z"),
        user("[relayed by manager m on the operator's order] go", "2026-10-05T00:01:00Z"),
        {**assistant(usage), "message": {"id": "two", "model": "m", "usage": usage}},
        user("You have 2 orchestration messages. Run it.", "2026-10-05T00:02:00Z"),
        {**assistant(usage), "message": {"id": "three", "model": "m", "usage": usage}},
        user([{"type": "text", "text": "please also check"}], "2026-10-05T00:03:00Z"),
        {**assistant(usage), "message": {"id": "four", "model": "m", "usage": usage}},
        queued("You have 1 orchestration message. Run it.", "human"),
        queued("background task finished", "task-notification"),
        queued("meta prompt", "human", isMeta=True),
        queued("task finished", "human", turnOrigin="task_notification"),
        {**assistant(usage), "message": {"id": "four", "model": "m", "usage": usage}},
        {**assistant(usage), "message": {"id": "five", "model": "m", "usage": usage}},
    ]
    session = readers.claude(log(tmp_path, rows))
    kinds = ["kickoff", "relay", "notice", "operator", "notice"]
    assert [kind for _, kind in session.messages] == kinds
    assert [q.trigger for q in session.requests] == kinds


def said(text, timestamp):
    content = [{"type": "input_text", "text": text}]
    payload = {"type": "message", "role": "user", "content": content}
    return {"type": "response_item", "timestamp": timestamp, "payload": payload}


def test_codex_pasted_relay_is_classified(tmp_path):
    rows = [
        said("<environment_context>x</environment_context>", "2026-10-05T00:00:00Z"),
        said("Mode: spine", "2026-10-05T00:00:01Z"),
        said("<pasted_content>Manager decision: go</pasted_content>", "2026-10-05T00:00:02Z"),
        token(10, 10),
    ]
    session = readers.codex(log(tmp_path, rows))
    assert [kind for _, kind in session.messages] == ["kickoff", "relay"]
    assert [q.trigger for q in session.requests] == ["relay"]


def test_codex_review_prompts_are_not_operator_messages(tmp_path):
    guardian = {"source": {"subagent": {"other": "guardian"}}}
    rows = [
        {"type": "session_meta", "timestamp": "2026-10-05T00:00:00Z", "payload": guardian},
        said("# AGENTS.md instructions for a checkout", "2026-10-05T00:00:00Z"),
        said("<environment_context>x</environment_context>", "2026-10-05T00:00:00Z"),
        said("The following is the Codex agent history to review", "2026-10-05T00:00:01Z"),
        token(10, 10),
        said("[3] assistant: more history", "2026-10-05T00:00:02Z"),
        said("Is this action allowed?", "2026-10-05T00:00:03Z"),
        token(10, 20),
    ]
    empty = {"type": "message", "role": "user", "content": None}
    rows.append({"type": "response_item", "timestamp": "2026-10-05T00:00:04Z", "payload": empty})
    session = readers.codex(log(tmp_path, rows))
    assert [kind for _, kind in session.messages] == ["autoreview"] * 3
    assert [q.trigger for q in session.requests] == ["autoreview"] * 2
    weeks = report.messages([session], window("2026-10-17T00:00:00Z"))
    assert weeks == {
        "W1": {
            "messages": {"autoreview": 3},
            "requests": {"autoreview": 2},
        }
    }


def test_task_route_needs_a_goal_kickoff_or_a_light_edit_helper(tmp_path):
    """Bug: the task route counts malformed goals, read-only sweeps or default-model edits."""
    usage = {"input_tokens": 1, "output_tokens": 1}
    stamp_at = "2026-10-05T00:00:00Z"

    def claude_session(folder, cwd, model, tools=(), prompt=None):
        directory = tmp_path / folder
        directory.mkdir(parents=True)
        content = [
            {
                "type": "tool_use",
                "id": f"{folder}-{name}",
                "name": name,
                "input": {"file_path": "/w/a.py"},
            }
            for name in tools
        ]
        record = assistant(usage, cwd=cwd)
        record["message"] = {**record["message"], "id": folder, "model": model, "content": content}
        rows = [user(prompt, stamp_at)] if prompt else []
        return readers.claude(log(directory, [*rows, record]))

    goal = "Mode: spine\n\nGoal: the sample outcome.\nDone when:\n- it passes."
    codex_rows = [
        {
            "type": "session_meta",
            "payload": {"cwd": "/w/slopmeister-9-helper", "source": {"subagent": {}}},
        },
        {"type": "turn_context", "payload": {"model": "gpt-6.1-terra"}},
        {
            "type": "response_item",
            "timestamp": stamp_at,
            "payload": {"type": "custom_tool_call", "name": "apply_patch", "input": "x"},
        },
        token(10, 10),
    ]
    (tmp_path / "e").mkdir()
    sessions = [
        claude_session("a", "/w/slopmeister-9-goal", "claude-opus-5-5", prompt=goal),
        claude_session(
            "b",
            "/w/slopmeister-9-plain",
            "claude-opus-5-5",
            prompt="Mode: spine\n\nGoal: the sample outcome.\nDone when:",
        ),
        claude_session(
            "c/subagents", "/w/slopmeister-9-plain", "claude-sonnet-5-5", ("Read", "Bash")
        ),
        claude_session("d/subagents", "/w/slopmeister-9-plain", "claude-opus-5-5", ("Edit",)),
        readers.codex(log(tmp_path / "e", codex_rows)),
        claude_session("f", "/w/client-9-secret", "claude-opus-5-5"),
    ]
    for session in sessions:
        session.role = report.classification(session, {"slopmeister", "example-app", "client"})[1]
    interval = window()
    assert report.tasks(sessions, interval, {"slopmeister", "client"}) == [
        row
        for row in report.tasks(sessions, interval, {"slopmeister", "example-app", "client"})
        if row["name"].startswith("slopmeister-")
    ]
    rows = report.tasks(sessions, interval, {"slopmeister", "example-app", "client"})
    assert {row["name"]: row["route"] for row in rows} == {
        "slopmeister-9-helper": "helpers",
        "slopmeister-9-goal": "goal",
        "slopmeister-9-plain": "plain",
    }
    assert not any("client" in row["name"] for row in rows)


def test_inaccessible_agy_store_is_unreadable_not_missing(tmp_path):
    """Bug: an agy store the census cannot search passes as absent, so glean trusts its figures."""
    from slopmeister.threads.census import cli

    root = tmp_path / "agy"
    root.mkdir()
    (root / "conversation_summaries.db").write_bytes(b"")
    root.chmod(0)
    try:
        assert cli._agy(root) == ("unreadable", [], 0)
    finally:
        root.chmod(0o700)
