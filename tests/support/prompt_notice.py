"""A launched worker whose permission hook runs through the installed shell launcher."""

import hashlib
import json
import os
from pathlib import Path
import re
import shlex
import subprocess
import sys

from tests.integration.launch.helpers import executable

ROOT = Path(__file__).resolve().parents[2]
# The stub Orca logs each send's arguments, then the body it read from standard input.
ORCA = (
    '#!/bin/sh\nprintf "%s\\n" "$@" > "$(dirname "$0")/sent"\ncat >> "$(dirname "$0")/sent"\n'
    'printf "%s|%s" "${ORCA_ENVIRONMENT-unset}" "${ORCA_PAIRING_CODE-unset}"'
    ' > "$(dirname "$0")/selectors"\n'
    'echo \'{"ok": true, "result": {"messageId": "msg_notice1"}}\'\n'
)
SESSION = "6f1c2c0e-8a43-4d37-9a51-3c0e1d2b7a10"
COMMAND = {"command": "gh api --method GET repos/o/r/pulls/1", "description": "Read the PR"}
INTERPRETERS = re.compile(r"^for python in .*; do$", re.MULTILINE)


class Worker:
    def __init__(self, tmp_path: Path, route: str = "bot:Lead", tool: str = "claude"):
        self.home = tmp_path / "home"
        library = self.home / ".local/lib/slopmeister-op"
        library.mkdir(parents=True)
        (library / "slopmeister").symlink_to(ROOT / "slopmeister")
        self.workspace = tmp_path / "example-app-worker"
        config = self.workspace / ".slopmeister-config"
        config.mkdir(parents=True)
        (config / "state.json").write_text(json.dumps({"directory": True}))
        self.route = route
        key = hashlib.sha256(str(self.workspace.resolve()).encode()).hexdigest()
        launch = self.home / ".local/state/slopmeister/launch"
        launch.mkdir(parents=True, mode=0o700)
        identity = {
            "version": 1,
            "state": "confirmed",
            "workspace": str(self.workspace.resolve()),
            "task": "example-app-worker",
            "tool": tool,
            "session_id": SESSION,
        }
        saved = launch / f"{key}.json"
        saved.write_text(json.dumps(identity))
        saved.chmod(0o600)
        self.orca = executable(tmp_path / "bin/orca", ORCA)
        self.sent = self.orca.parent / "sent"
        # The installed launcher with this interpreter in place of the fixed system paths.
        source = (ROOT / "plots/home/bin/slopmeister-prompt").read_text()
        text, count = INTERPRETERS.subn(f"for python in {shlex.quote(sys.executable)}; do", source)
        assert count == 1
        self.launcher = executable(tmp_path / "bin/slopmeister-prompt", text)

    def env(self) -> dict:
        env = {k: v for k, v in os.environ.items() if k not in {"CLAUDE_PROJECT_DIR", "HOME"}}
        return env | {
            "HOME": str(self.home),
            "CODEX_THREAD_ID": SESSION,
            "ORCA_TERMINAL_HANDLE": "term_worker",
            # Selectors the worker inherited, which must not choose the manager's runtime.
            "ORCA_ENVIRONMENT": "elsewhere",
            "ORCA_PAIRING_CODE": "paired-code",
            "PLOT_SESSION_ORCA": str(self.orca),
            "SLOPMEISTER_PROMPT_ROUTE": self.route,
        }

    def notice(self, payload: dict) -> None:
        done = subprocess.run(
            [str(self.launcher), "notice"], cwd=self.workspace, env=self.env(),
            input=json.dumps(payload).encode(), capture_output=True, timeout=10, check=False,
        )  # fmt: skip
        # Hook output or status 2 could decide the prompt.
        assert (done.returncode, done.stdout, done.stderr) == (0, b"", b"")


def request(tool_input=COMMAND, tool_name="Bash", **extra) -> dict:
    return {"session_id": SESSION, "tool_name": tool_name, "tool_input": tool_input} | extra
