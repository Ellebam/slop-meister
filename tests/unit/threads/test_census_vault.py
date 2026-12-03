"""The weekly vault counts keep fixed definitions and carry no note text."""

from datetime import UTC, datetime
import json

from slopmeister.threads.census import cli, readers, report, vault
from slopmeister.threads.census.records import Interval

VAULT = "/home/someone/.slopmeister/vault"
CLIENTS = frozenset({"sample", "other", "third", "fourth", "fifth"})
WEEK = Interval(datetime(2026, 10, 3, tzinfo=UTC), datetime(2026, 10, 10, tzinfo=UTC))
CANARY = "CANARY-client-note-text"
USAGE = {"input_tokens": 1, "output_tokens": 1}


def write(path, rows):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("".join(json.dumps(row) + "\n" for row in rows))
    return path


def use(call_id, name, arguments, cwd="/work/sample-job"):
    return {
        "type": "assistant",
        "timestamp": "2026-10-05T00:00:00Z",
        "cwd": cwd,
        "message": {
            "id": call_id,
            "usage": USAGE,
            "content": [{"type": "tool_use", "id": call_id, "name": name, "input": arguments}],
        },
    }


def result(call_id, content, error=False):
    part = {"type": "tool_result", "tool_use_id": call_id, "content": content}
    return {"type": "user", "message": {"content": [part | ({"is_error": True} if error else {})]}}


def summary(*sessions, clients=CLIENTS):
    for session in sessions:
        session.role = report.classification(session, {"sample"})[1]
    plot = lambda session: report.classification(session, {"sample"})[0]  # noqa: E731
    return vault.summarize(list(sessions), WEEK, plot, clients)["weeks"]["W1"]


def test_exposure_counts_received_foreign_fields_once_per_session(tmp_path):
    """A client session that receives another client's notes is the safety count. Pointers
    inside shared note text, its own field and refused reads must not count, and a helper
    log must not count its parent twice."""
    main = write(
        tmp_path / "project/s1.jsonl",
        [
            use("a", "Read", {"file_path": f"{VAULT}/fields/other/CONTEXT.md"}),
            result("a", "1\tnotes"),
            use("b", "Grep", {"pattern": "x", "path": VAULT}),
            result("b", f"{VAULT}/fields/third/a.md\n{VAULT}/fields/sample/b.md"),
            use("c", "Read", {"file_path": f"{VAULT}/_system/guidelines/README.md"}),
            result("c", "See [[fields/fifth/CONTEXT|x]] and fields/fifth/ in prose."),
            use("d", "Read", {"file_path": f"{VAULT}/fields/fourth/x.md"}),
            result("d", "denied", error=True),
        ],
    )
    helper = write(
        tmp_path / "project/s1/subagents/agent-1.jsonl",
        [
            use("e", "Bash", {"command": f"cat {VAULT}/fields/other/b.md"}),
            result("e", "text"),
        ],
    )
    exposure = summary(readers.claude(main), readers.claude(helper))["claude"]["exposure"]
    assert exposure == {
        "client_sessions": 1,
        "plots": {"sample": {"sessions": 1, "pairs": 2}},
    }
    unknown = summary(readers.claude(main), clients=None)["claude"]["exposure"]
    assert unknown is None
    quiet = write(tmp_path / "project/s2.jsonl", [use("n", "Read", {"file_path": "/tmp/x.md"})])
    alone = tmp_path / "project/s2/subagents/agent-1.jsonl"
    alone.parent.mkdir(parents=True)
    alone.write_text(helper.read_text())
    exposure = summary(readers.claude(quiet), readers.claude(alone))["claude"]["exposure"]
    assert exposure["plots"] == {"sample": {"sessions": 1, "pairs": 1}}
    moved = write(
        tmp_path / "project/s3.jsonl",
        [use("m", "Bash", {"command": f"cd {VAULT}/fields/other && cat a.md"}), result("m", "x")],
    )
    exposure = summary(readers.claude(moved))["claude"]["exposure"]
    assert exposure["plots"] == {"sample": {"sessions": 1, "pairs": 1}}
    assert vault.fields("fields/other.md fields/_INDEX.md") == frozenset()


def test_read_share_and_bytes_keep_one_result_per_call(tmp_path):
    """A compound command is one read with all its bytes, a missing result leaves its session
    out of the byte figures, and searches stay out of the read share."""
    complete = write(
        tmp_path / "project/s1.jsonl",
        [
            use("a", "Bash", {"command": f"cd {VAULT} && rg -l x && cat a.md b.md"}),
            result("a", "x" * 9000),
            use("b", "Bash", {"command": f"rg -l x {VAULT} | head -5"}),
            result("b", "y" * 100),
            use("c", "Read", {"file_path": f"{VAULT}/c.md"}),
            result("c", [{"type": "text", "text": "z" * 50}]),
            use("d", "Read", {"file_path": "/work/sample-job/README.md"}),
            result("d", "w" * 99999),
        ],
    )
    partial = write(
        tmp_path / "project/s2.jsonl",
        [
            use("f", "Read", {"file_path": "e.md"}, cwd=f"{VAULT}/fields"),
            result("f", "v" * 10),
            use("e", "Read", {"file_path": f"{VAULT}/d.md"}),
        ],
    )
    claude = summary(readers.claude(complete), readers.claude(partial))["claude"]
    assert claude["reads"]["all"] == {"reads": 3, "large": 1, "share": 0.3333, "no_result": 1}
    assert claude["bytes"] == {"sample": {"sessions": 1, "p50": 9150, "p90": 9150, "total": 9150}}
    assert claude["incomplete"] == {"sample": 1}


def packed(output):
    """A Codex batch result as the logs keep it, the command output inside escaped JSON."""
    value = {"status": "fulfilled", "value": {"exit_code": 0, "output": output}}
    return [
        {"type": "input_text", "text": "Script completed\nOutput:\n"},
        {"type": "input_text", "text": json.dumps(value)},
    ]


def test_codex_calls_match_outputs_by_call_id(tmp_path):
    """Codex batches and commands with a vault working directory are vault calls, and edits
    are not. A Codex search result packs its lines into escaped JSON, and each listed field
    counts."""
    exec_input = f'text(await Promise.allSettled([["a", "cat {VAULT}/fields/other/x.md"]]))'
    search = f'text(await Promise.allSettled([["s", "rg -l \\"a|b\\" {VAULT}"]]))'
    arguments = json.dumps({"cmd": "rg -n x .", "workdir": f"{VAULT}/fields"})
    read = packed("n" * 9001)
    listed = packed(f"{VAULT}/fields/third/a.md\n{VAULT}/fields/fourth/b.md\n")
    rows = [
        {"type": "session_meta", "payload": {"cwd": "/work/sample-job"}},
        *(
            {"type": "response_item", "timestamp": "2026-10-05T00:00:00Z", "payload": payload}
            for payload in [
                {"type": "custom_tool_call", "name": "exec", "call_id": "1", "input": exec_input},
                {"type": "function_call", "name": "shell", "call_id": "2", "arguments": arguments},
                {"type": "custom_tool_call", "name": "apply_patch", "call_id": "3", "input": VAULT},
                {"type": "custom_tool_call_output", "call_id": "1", "output": read},
                {"type": "function_call_output", "call_id": "2", "output": [{"text": "m" * 7}]},
                {"type": "custom_tool_call", "name": "exec", "call_id": "4", "input": search},
                {"type": "custom_tool_call_output", "call_id": "4", "output": listed},
            ]
        ),
    ]
    codex = summary(readers.codex(write(tmp_path / "rollout-1.jsonl", rows)))["codex"]
    assert codex["reads"]["all"] == {"reads": 1, "large": 1, "share": 1.0, "no_result": 0}
    sizes = [len(vault.text_of(value).encode()) for value in (read, listed)]
    assert codex["bytes"]["sample"]["total"] == sum(sizes) + 7
    assert codex["exposure"]["plots"] == {"sample": {"sessions": 1, "pairs": 3}}


def test_a_quoted_pattern_keeps_a_search():
    """The global vault search quotes `a|b`, and a pipe outside quotes still splits."""
    assert vault.kind(f"rg -il --glob '*.md' 'one|two' \"${{SLOPMEISTER_VAULT:-{VAULT}}}\"") == (
        "search"
    )
    assert vault.kind("rg -l x | head -3 && cat a.md") == "read"


def census(capsys, home, root):
    arguments = ["--since", "2026-10-03", "--until", "2026-10-10", "--plots", "sample"]
    code = cli.main([*arguments, "--home", str(home), "--vault", str(root)])
    assert code == 0
    return capsys.readouterr().out


def test_census_output_names_counts_but_never_note_text(tmp_path, capsys):
    """Count 1 reads the client fields from the vault index, and the census output never
    carries the text a vault call returned."""
    index = tmp_path / "vault/fields/_INDEX.md"
    index.parent.mkdir(parents=True)
    index.write_text(
        "## Engagements\n\n| Field | ID | Start |\n|---|---|---|\n| A | sample | x |\n"
        "## Own projects\n\n| Field | ID | Start |\n|---|---|---|\n| B | mine | x |\n"
        "## Archived\n\n| Field | ID | Archived |\n|---|---|---|\n| C | other | x |\n"
    )
    write(
        tmp_path / "home/.claude/projects/p/s1.jsonl",
        [
            use("a", "Read", {"file_path": f"{VAULT}/fields/other/CONTEXT.md"}),
            result("a", CANARY),
            use("b", "Read", {"file_path": f"{VAULT}/fields/mine/CONTEXT.md"}),
            result("b", CANARY),
        ],
    )
    stdout = census(capsys, tmp_path / "home", tmp_path / "vault")
    assert CANARY not in stdout
    output = json.loads(stdout)["vault"]
    assert output["client_fields"] == 2
    assert output["weeks"]["W1"]["claude"]["exposure"]["plots"] == {
        "sample": {"sessions": 1, "pairs": 1}
    }
    missing = json.loads(census(capsys, tmp_path / "home", tmp_path / "none"))
    assert missing["vault"]["weeks"]["W1"]["claude"]["exposure"] is None
