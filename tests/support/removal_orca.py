# Answers like a running Orca that lists the scratch repository, and records every call.
ORCA = """#!/usr/bin/env python3
import json, os, sys
args = sys.argv[1:-1]
with open(os.environ["ORCA_CALLS"], "a") as calls:
    calls.write(json.dumps(args) + "\\n")
running = "ORCA_CLOSED" not in os.environ
result = {"app": {"running": running}, "runtime": {"reachable": True}} if args == ["status"] else {}
if args[:2] == ["repo", "list"]:
    result = {"repos": [{"path": os.environ["ORCA_REPO"], "id": "repo-1"}]}
print(json.dumps({"ok": True, "result": result}))
"""
