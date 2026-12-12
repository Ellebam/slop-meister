"""The census is reached through the registered command and emits no transcript text."""

from contextlib import closing
import json
from pathlib import Path
import sqlite3

from slopmeister.session import context_meter
from slopmeister.threads.census import cli
from tests.support.census import invoke

AGY_PARENT = "11111111-1111-4111-8111-111111111111"
AGY_SWEEP = "22222222-2222-4222-8222-222222222222"
AGY_WORKSPACE = "file:///w/slopmeister-9-sweep"


def census(home, capsys, plots="sample"):
    """In process, so changed-lines mutation testing sees the agy reader. test_tracer covers
    the registered command."""
    window = ["--since", "2026-10-03", "--until", "2026-11-08", "--vault", str(home / "vault")]
    code = cli.main([*window, "--home", str(home), "--plots", plots])
    out, err = capsys.readouterr()
    return code, out + err, json.loads(out)


def test_tracer(tmp_path):
    log = tmp_path / ".claude/projects/example/session.jsonl"
    log.parent.mkdir(parents=True)
    record = {
        "type": "assistant",
        "timestamp": "2026-10-05T12:00:00Z",
        "cwd": "/private/workspaces/sample-job",
        "message": {
            "id": "request-one",
            "model": "claude-sample",
            "content": "TRANSCRIPT_SENTINEL",
            "usage": {
                "input_tokens": 10,
                "cache_read_input_tokens": 70,
                "cache_creation_input_tokens": 20,
                "output_tokens": 5,
            },
        },
    }
    prompt = {
        "type": "user",
        "timestamp": "2026-10-05T11:59:00Z",
        "message": {"role": "user", "content": "MESSAGE_SENTINEL"},
    }
    log.write_text(json.dumps(prompt) + "\n" + json.dumps(record) + "\n")
    result = invoke(tmp_path)
    assert result.returncode == 0, result.stderr
    cell = json.loads(result.stdout)["cells"][0]
    assert (cell["requests"], cell["input"], cell["output"]) == (1, 100, 5)
    assert (cell["peak_context"], cell["mean_context"]) == (100, 100)
    assert (cell["plot"], cell["role"], cell["week"]) == ("sample", "launched", "W1")
    assert json.loads(result.stdout)["messages"] == {
        "W1": {"messages": {"kickoff": 1}, "requests": {"kickoff": 1}}
    }
    assert "TRANSCRIPT_SENTINEL" not in result.stdout + result.stderr
    assert "MESSAGE_SENTINEL" not in result.stdout + result.stderr
    assert record["cwd"] not in result.stdout + result.stderr
    assert "sample-job" not in result.stdout + result.stderr


def test_codex_mirrors_and_missing_input_through_the_command(tmp_path):
    path = tmp_path / ".codex/sessions/rollout-example.jsonl"
    path.parent.mkdir(parents=True)
    event = {
        "type": "event_msg",
        "timestamp": "2026-10-05T00:00:00Z",
        "payload": {
            "type": "token_count",
            "info": {
                "last_token_usage": {"input_tokens": 100, "output_tokens": 8},
                "total_token_usage": {"input_tokens": 100, "output_tokens": 8},
            },
        },
    }
    unknown = {
        "type": "event_msg",
        "timestamp": "2026-10-06T00:00:00Z",
        "payload": {
            "type": "token_count",
            "info": {
                "last_token_usage": {"output_tokens": 8},
                "total_token_usage": {"input_tokens": 200, "output_tokens": 16},
            },
        },
    }
    rows = [
        {"type": "session_meta", "payload": {"cwd": "/scratch/sample-work"}},
        {"type": "turn_context", "payload": {"model": "gpt-sample"}},
        event,
        event,
        unknown,
    ]
    path.write_text("".join(json.dumps(row) + "\n" for row in rows))
    result = invoke(tmp_path)
    assert result.returncode == 0, result.stderr
    data = json.loads(result.stdout)
    cell = data["cells"][0]
    assert cell["client"] == "codex"
    assert cell["requests"] == 2
    assert cell["input"] is None
    assert cell["output"] == 16
    assert data["coverage"]["unknown_input_records"] == 1
    assert data["replay"]["codex"] == [None, None, None]
    assert data["decisions"]["policy"] == "historical-recommendation"
    assert "/scratch/sample-work" not in result.stdout + result.stderr


def test_threshold_override_is_validated_and_extra_text_is_not_echoed(tmp_path):
    thresholds = {
        "debloat_bytes": 100,
        "compact_tokens": {"claude": 200, "codex": 300},
        "redispatch_compactions": 4,
        "content": "PRIVATE_SENTINEL",
    }
    result = invoke(tmp_path, "--thresholds", json.dumps(thresholds))
    assert result.returncode == 0, result.stderr
    assert "PRIVATE_SENTINEL" not in result.stdout + result.stderr
    assert json.loads(result.stdout)["decisions"]["thresholds"]["redispatch_compactions"] == 4
    result = invoke(tmp_path, "--thresholds", '{"compact_tokens": []}')
    assert result.returncode == 1
    assert "cannot read inputs or unsupported argument data" in result.stderr


def test_unknown_native_identity_and_undated_usage_are_visible(tmp_path):
    path = tmp_path / ".claude/projects/example/session.jsonl"
    path.parent.mkdir(parents=True)
    usage = {
        "input_tokens": 1,
        "cache_read_input_tokens": 0,
        "cache_creation_input_tokens": 0,
        "output_tokens": 2,
    }
    rows = [
        {
            "type": "assistant",
            "timestamp": "2026-10-05T00:00:00Z",
            "message": {"model": "claude-sample", "usage": usage},
        },
        {"type": "assistant", "message": {"id": "undated", "usage": usage}},
    ]
    path.write_text("".join(json.dumps(row) + "\n" for row in rows))
    result = invoke(tmp_path)
    assert result.returncode == 0, result.stderr
    data = json.loads(result.stdout)
    assert data["cells"][0]["requests"] is None
    assert data["cells"][0]["input"] is None
    assert data["coverage"]["unknown_request_identity_records"] == 1
    assert data["coverage"]["undated_usage_records"] == 1


def test_exact_end_boundary_and_outside_limit_events_are_excluded(tmp_path):
    path = tmp_path / ".claude/projects/example/session.jsonl"
    path.parent.mkdir(parents=True)
    usage = {
        "input_tokens": 100,
        "cache_read_input_tokens": 0,
        "cache_creation_input_tokens": 0,
        "output_tokens": 8,
    }
    rows = [
        {
            "type": "assistant",
            "timestamp": "2026-10-05T00:00:00Z",
            "message": {"id": "inside", "model": "claude-sample", "usage": usage},
        },
        {
            "type": "assistant",
            "timestamp": "2026-11-08T00:00:00Z",
            "error": "rate_limit",
            "message": {"id": "outside", "usage": usage},
        },
    ]
    path.write_text("".join(json.dumps(row) + "\n" for row in rows))
    result = invoke(tmp_path)
    assert result.returncode == 0, result.stderr
    data = json.loads(result.stdout)
    assert sum(cell["requests"] for cell in data["cells"]) == 1
    assert sum(cell["limit_hits"] for cell in data["cells"]) == 0
    assert data["coverage"]["out_of_window_limit_hits_in_active_sessions"] == 1


def test_unsupported_usage_shape_is_reported(tmp_path):
    path = tmp_path / ".claude/projects/example/session.jsonl"
    path.parent.mkdir(parents=True)
    path.write_text(
        json.dumps(
            {
                "type": "future-response",
                "usage": {"tokens": 100},
                "timestamp": "2026-10-05T00:00:00Z",
            }
        )
        + "\n"
    )
    result = invoke(tmp_path)
    assert result.returncode == 0, result.stderr
    data = json.loads(result.stdout)
    assert data["coverage"].get("unsupported_usage_records", 0) == 1
    assert data["cells"] == []


def claude_log(home, cwd=None):
    log = home / ".claude/projects/example/session.jsonl"
    log.parent.mkdir(parents=True)
    record = {
        "type": "assistant",
        "timestamp": "2026-10-05T12:00:00Z",
        "cwd": cwd,
        "message": {
            "id": "one",
            "model": "claude-sample",
            "usage": {
                "input_tokens": 10,
                "cache_read_input_tokens": 0,
                "cache_creation_input_tokens": 0,
                "output_tokens": 5,
            },
        },
    }
    log.write_text(json.dumps(record) + "\n")
    return log


def agy_conversation(root, conversation, parent):
    with closing(sqlite3.connect(root / "conversation_summaries.db")) as db:
        db.execute(
            "insert into conversation_summaries values (?, ?, ?, ?, ?)",
            (
                conversation,
                json.dumps([AGY_WORKSPACE]),
                "2026-10-05 12:00:00",
                "research" if parent else "",
                parent,
            ),
        )
        db.commit()
    return root / "brain" / conversation / context_meter.FULL_TRANSCRIPT


def agy_store(home):
    """One agy worker conversation and one research sweep it started, in agy's own layout."""
    root = home / ".gemini/antigravity-cli"
    root.mkdir(parents=True)
    with closing(sqlite3.connect(root / "conversation_summaries.db")) as db:
        db.execute(
            "create table conversation_summaries (conversation_id text, workspace_uris text,"
            " last_modified_time datetime, agent_name text, parent_conversation_id text)"
        )
        db.commit()
    for conversation, parent, model in (
        (AGY_PARENT, "", "gemini-4-neon-high"),
        (AGY_SWEEP, AGY_PARENT, "gemini-3.5-flash-lite"),
    ):
        log = agy_conversation(root, conversation, parent)
        log.parent.mkdir(parents=True)
        rows = [
            {
                "type": "USER_INPUT",
                "created_at": "2026-10-05T11:59:00Z",
                "content": "MESSAGE_SENTINEL",
                "next": "PLANNER_RESPONSE",
            },
            {
                "type": "PLANNER_RESPONSE",
                "created_at": "2026-10-05T12:00:00Z",
                "model": model,
                "input_tokens": 10,
                "cache_read_tokens": 30,
                "output_tokens": 4,
                "content": "TRANSCRIPT_SENTINEL",
            },
            {
                "type": "PLANNER_RESPONSE",
                "created_at": "2026-10-05T12:01:00Z",
                "model": model,
                "input_tokens": 5,
                "output_tokens": 2,
            },
        ]
        text = "".join(json.dumps(row) + "\n" for row in rows)
        log.write_text(text + '{"type": "PLANNER_RESPONSE", "trunc\n')
    return root


def test_agy_sweep_is_a_cheapest_subagent_cell_and_no_delivery(tmp_path, capsys, monkeypatch):
    """Bug: glean misses agy sweeps, counts agy's unread main session, reports a delivery row
    from sweep tokens alone, or fails on a relative home."""
    agy_store(tmp_path)
    claude_log(tmp_path, "/w/slopmeister-9-sweep")
    monkeypatch.chdir(tmp_path)
    code, text, data = census(Path("."), capsys, "slopmeister")
    assert code == 0, text
    cells = [cell for cell in data["cells"] if cell["client"] == "agy"]
    assert [(c["model"], c["plot"], c["role"], c["tier"]) for c in cells] == [
        ("gemini-3.5-flash-lite", "slopmeister", "subagent", "cheapest")
    ]
    assert (cells[0]["requests"], cells[0]["input"], cells[0]["output"]) == (2, 45, 6)
    assert [(t["name"], t["input"], t["output"]) for t in data["tasks"]] == [
        ("slopmeister-9-sweep", 10, 5)
    ]
    assert data["coverage"]["source_roots"]["agy"] == "present"
    assert (data["files"]["malformed"], data["coverage"]["unreadable_files"]) == (1, 0)
    for private in ("TRANSCRIPT_SENTINEL", "MESSAGE_SENTINEL", AGY_WORKSPACE):
        assert private not in text
    assert "slopmeister-9-sweep" not in json.dumps(cells)


def test_unreadable_agy_store_keeps_the_other_figures(tmp_path, capsys):
    """Bug: a broken agy store hides the Claude and Codex figures or passes as complete."""
    root = agy_store(tmp_path)
    (root / "conversation_summaries.db").write_bytes(b"not a database")
    claude_log(tmp_path)
    code, _, data = census(tmp_path, capsys)
    assert code == 1
    assert data["coverage"]["source_roots"]["agy"] == "unreadable"
    assert (data["coverage"]["unreadable_roots"], data["coverage"]["unreadable_files"]) == (1, 0)
    assert [cell["client"] for cell in data["cells"]] == ["claude"]


def test_unreadable_agy_sweeps_are_counted_and_later_sweeps_read(tmp_path, capsys):
    """Bug: the census follows a symlinked transcript or conversation folder out of agy's store,
    hides a refused file, or stops at the first sweep it cannot read. These ids sort before the
    readable sweep."""
    root = agy_store(tmp_path)
    outside = tmp_path / "outside.jsonl"
    outside.write_text("")
    agy_conversation(root, "00000000-0000-4000-8000-000000000001", AGY_PARENT)
    for number in (2, 3):
        log = agy_conversation(root, f"00000000-0000-4000-8000-00000000000{number}", AGY_PARENT)
        log.parent.mkdir(parents=True)
        log.symlink_to(outside)
    agy_conversation(root, "00000000-0000-4000-8000-000000000004", AGY_PARENT).mkdir(parents=True)
    linked = root / "brain" / "00000000-0000-4000-8000-000000000005"
    agy_conversation(root, linked.name, AGY_PARENT)
    linked.symlink_to(root / "brain" / AGY_SWEEP)
    claude = claude_log(tmp_path)
    claude.rename(tmp_path / "claude.jsonl")
    claude.symlink_to(tmp_path / "claude.jsonl")
    code, _, data = census(tmp_path, capsys)
    assert code == 1
    assert [(c["client"], c["requests"]) for c in data["cells"]] == [("agy", 2)]
    assert data["coverage"]["unreadable_files"] == 5
