"""One streamed update and one out-of-window request must not inflate census."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def run(*args):
    out = subprocess.run(
        [sys.argv[1], "--json", "meter", *args], env=env, capture_output=True, timeout=10
    )
    assert out.returncode == 0, (out.stdout, out.stderr)
    assert b"private-canary" not in out.stdout
    return json.loads(out.stdout)["result"]


with tempfile.TemporaryDirectory() as root:
    home = Path(root).resolve()
    env = {"HOME": str(home), "PATH": os.environ["PATH"]}
    project = home / ".claude/projects/demo"
    project.mkdir(parents=True)
    file = project / "example.jsonl"
    with file.open("w") as f:
        print(json.dumps({"type": "user", "message": {"content": "private-canary"}}), file=f)
        print(
            json.dumps(
                {
                    "type": "attachment",
                    "attachment": {"type": "tools", "names": ["mcp__demo__list"]},
                }
            ),
            file=f,
        )
        for day, output in [(1, 2), (1, 5), (2, 8)]:
            usage = dict(
                input_tokens=12,
                output_tokens=output,
                cache_read_input_tokens=10,
                cache_creation_input_tokens=3,
            )
            print(
                json.dumps(
                    {
                        "type": "assistant",
                        "timestamp": f"2026-01-0{day}T00:00:00Z",
                        "cwd": "/work/demo-task",
                        "message": {"id": str(day), "usage": usage, "model": "sample"},
                    }
                ),
                file=f,
            )
    startup = run("startup", str(file))
    assert (
        startup["prompt_tokens"] == 25
        and startup["kickoff_bytes"] == 14
        and startup["mcp_servers"] == ["demo"]
    )
    usage = run("usage")
    assert usage["sessions"] == 1 and usage["input"] == 24 and usage["output"] == 13, usage
    census = run("census", "--since", "2026-01-01", "--until", "2026-01-02", "--plots", "demo")
    (cell,) = census["cells"]
    assert (
        cell["requests"] == 1
        and cell["output"] == 5
        and cell["input"] == 25
        and cell["plot"] == "demo"
    ), cell
    (home / "demo-NOTES.md").write_bytes(b"0123456789")
    thresholds = {
        "compact_tokens": {"claude": 25, "codex": 50},
        "debloat_bytes": 8,
        "redispatch_compactions": 2,
    }
    census = run(
        "census",
        "--since",
        "2026-01-01",
        "--until",
        "2026-01-02",
        "--plots",
        "demo",
        "--thresholds",
        json.dumps(thresholds),
        "--notes-root",
        str(home),
    )
    assert census["notes_bytes"] == dict(n=1, p50=10, p90=10, max=10)
    assert census["decisions"]["counts"] == {"native-compaction/client": 1}
