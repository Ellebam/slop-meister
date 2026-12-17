"""Worker observations must distinguish explicit null waits from unavailable evidence."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def status(fails=False):
    env["TEST_WORKERS"] = json.dumps(record)
    p = subprocess.run(
        [sys.argv[1], "--json", "worker", "status"], capture_output=True, env=env, timeout=15
    )
    assert p.returncode == int(fails), (p.stdout, p.stderr)
    assert b"private-canary" not in p.stdout
    if not fails:
        return json.loads(p.stdout)["result"]["workers"]


with tempfile.TemporaryDirectory() as root:
    home = Path(root).resolve()
    ws = home / "demo"
    ws.mkdir()
    (ws / "demo-NOTES.md").write_text("private-canary\nContext recovery owner: host:local\n")
    (ws / "work").write_text("hello")
    env = dict(
        PATH=os.environ["PATH"],
        HOME=str(home),
        TEST_CALLS=str(home / "calls"),
        PLOT_SESSION_ORCA=str(Path(__file__).with_name("orca").resolve()),
    )
    agent = dict(
        agentType="codex", orcaSessionId="demo", hasLivePty=True, state="done", agentWait=None
    )
    record = dict(truncated=False, worktrees=[dict(path=str(ws), agents=[agent])])
    (row,) = status()
    assert (
        row["wait"] is None and row["notesAt"] and row["workAt"] and row["compactions"] == "unknown"
    )
    del agent["agentWait"]
    assert status()[0]["wait"] == "unknown"
    record["worktrees"][0]["agents"].append(dict(agent, hasLivePty=False))
    assert all(r["workAt"] is None for r in status())
    record["truncated"] = True
    status(True)
