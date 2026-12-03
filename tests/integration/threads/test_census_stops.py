"""The census counts approval stops per week, plot and cause, and keeps their text."""

import json

from tests.support.census import invoke

STOPS = {
    "auto:Merge Without Review": (
        "Permission for this action has been denied by the auto mode classifier. Reason: "
        "[Merge Without Review] SECRET_SENTINEL"
    ),
    "auto:other": (
        "Permission for this action has been denied by the auto mode classifier. Reason: "
        "[Secret Sentinel Reason] SECRET_SENTINEL"
    ),
    "auto:unexplained": (
        "Denied by the auto mode classifier. Reason: The server-side check SECRET_SENTINEL"
    ),
    "auto:no-verdict-leading-cd": (
        "The classifier gave no verdict for Bash: auto mode reviewed this call without its "
        "leading cd SECRET_SENTINEL"
    ),
    "auto:no-verdict-error": "The classifier gave no verdict (error) SECRET_SENTINEL",
    "builtin-safety": "Blocked by the built-in Claude Code safety check SECRET_SENTINEL",
    "settings-deny": "Permission to use Bash with command rm x has been denied. SECRET_SENTINEL",
    "user-rejected": "The user doesn't want to proceed with this tool use. SECRET_SENTINEL",
    "harness-sleep-block": "Blocked: sleep 30 followed by SECRET_SENTINEL",
    "route:service-cert": '{"error": "CERTIFICATE_ACCESS_FAILED"} SECRET_SENTINEL',
}


def _result(text, timestamp="2026-10-05T12:00:00Z", error=True):
    part = {"type": "tool_result", "tool_use_id": "t", "is_error": error, "content": text}
    return {"type": "user", "timestamp": timestamp, "message": {"content": [part]}}


def test_stops_are_counted_by_week_plot_and_cause_without_their_text(tmp_path):
    """Bug: the weekly rerun has no durable stop count, or the count leaks tool output."""
    log = tmp_path / ".claude/projects/example/session.jsonl"
    log.parent.mkdir(parents=True)
    assistant = {
        "type": "assistant",
        "timestamp": "2026-10-05T11:00:00Z",
        "cwd": "/private/workspaces/sample-job",
        "message": {"id": "r", "model": "claude-sample", "usage": {"output_tokens": 1}},
    }
    rows = [assistant, *(_result(text) for text in STOPS.values())]
    rows += [
        _result(STOPS["user-rejected"], "2026-10-13T12:00:00Z"),
        _result("ordinary output SECRET_SENTINEL"),
        _result(STOPS["settings-deny"], "2026-11-08T00:00:00Z"),
        _result(STOPS["builtin-safety"], error=False),
    ]
    log.write_text("".join(json.dumps(row) + "\n" for row in rows))
    result = invoke(tmp_path)
    assert result.returncode == 0, result.stderr
    assert json.loads(result.stdout)["stops"] == {
        "W1": {"sample": dict(sorted(dict.fromkeys(STOPS, 1).items()))},
        "W2": {"sample": {"user-rejected": 1}},
    }
    assert "SECRET_SENTINEL" not in result.stdout + result.stderr
    assert "Secret Sentinel Reason" not in result.stdout + result.stderr
