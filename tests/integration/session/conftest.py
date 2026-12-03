from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import shutil
import threading
from types import SimpleNamespace

import pytest

from slopmeister.session import launch_identity, secret_approval, secret_run, secret_tier, ship
from tests.support import repos
from tests.support.installed_op import ROOT, installed
from tests.support.op_session import LISTS, ONE, TWO, private
from tests.support.ship_origin import BODY, REMOTE, Origin
from tests.support.standin import HTTP_POLL_SECONDS


class HomeAssistant(BaseHTTPRequestHandler):
    """Records each question and answers it at once with the test's verdict."""

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        self.server.asked.append(body)
        self.server.decisions[body["id"]] = self.server.verdict
        status, reply = self.server.replies.get("/ask", (200, b'{"accepted": true}'))
        if status is None:
            self.connection.sendall(reply)
            self.close_connection = True
            return
        self.send_response(status, "PRIVATE_RESPONSE")
        self.end_headers()
        self.wfile.write(reply)

    def do_GET(self):
        self.server.read.append(self.path)
        default = json.dumps({"attributes": {"decisions": self.server.decisions}}).encode()
        status, reply = self.server.replies.get("/answer", (200, default))
        if status is None:
            self.connection.sendall(reply)
            self.close_connection = True
            return
        self.send_response(status, "PRIVATE_RESPONSE")
        self.end_headers()
        self.wfile.write(reply)

    def log_message(self, *args):
        pass


def machine_files(home: Path, port: int) -> None:
    """Both tokens, the tier lists, the route and one env file per tier."""
    files = home / secret_tier.DIRECTORY
    files.mkdir(parents=True, mode=0o700)
    base = f"http://127.0.0.1:{port}"
    route = {"ask_url": base + "/ask", "answer_url": base + "/answer", "token": "read"}
    private(files / "tier-one.token", ONE + "\n")
    private(files / "tier-two.token", TWO + "\n")
    private(files / secret_tier.LISTS, json.dumps(LISTS))
    private(files / secret_approval.SETTINGS, json.dumps(route))
    (home / "one.env").write_text("DEMO=op://Everyday/Item/credential\n")
    (home / "two.env").write_text("DEMO=op://Production/Item/credential\n")


@pytest.fixture
def machine(tmp_path, monkeypatch):
    """The installed op on a machine with its files, and Home Assistant answering as told."""
    server = ThreadingHTTPServer(("127.0.0.1", 0), HomeAssistant)
    server.asked, server.decisions, server.verdict = [], {}, "approved"
    server.replies, server.read = {}, []
    thread = threading.Thread(
        target=server.serve_forever, kwargs={"poll_interval": HTTP_POLL_SECONDS}
    )
    thread.start()
    server.home, server.path = installed(tmp_path)
    machine_files(server.home, server.server_port)
    workspace = server.home / "task-123"
    (workspace / ".claude").mkdir(parents=True)
    shutil.copy(ROOT / "dist/claude/settings.json", workspace / secret_run.RULES)
    with monkeypatch.context() as local:
        local.setenv("HOME", str(server.home))
        launch_identity.write(
            workspace, (workspace.name, "claude", "11111111-1111-4111-8111-111111111111")
        )
    server.extra_env = {"SLOPMEISTER_SESSION_WORKSPACE": str(workspace)}
    yield server
    server.shutdown()
    thread.join()
    server.server_close()


@pytest.fixture
def world(tmp_path, monkeypatch):
    """A task repository whose origin and GitHub are the ship tests' fake Origin."""
    for key in [key for key in os.environ if key.startswith("GIT_")]:
        monkeypatch.delenv(key)
    repo = tmp_path / "repo"
    repo.mkdir()
    repos.git(repo, "init", "-qb", "task")

    def git(*args):
        return repos.git(repo, *args).strip()

    git("commit", "-q", "--allow-empty", "-m", "Create app")
    git("remote", "add", "origin", REMOTE)
    state = dict(
        worktree=str(repo), directory=False, commit="allow", shipping="allow",
        baseline=git("rev-parse", "HEAD"), roots=[".claude", ".agents", "CLAUDE.md"],
        ship_target=dict(remote=REMOTE, branch="task"),
    )  # fmt: skip
    origin = Origin()
    monkeypatch.setattr(ship, "command", origin.command)
    monkeypatch.setattr(ship, "entry_workspace", lambda: repo)
    sleep = SimpleNamespace(sleep=lambda seconds: origin.calls.append(("sleep", seconds)))
    monkeypatch.setattr(ship, "time", sleep)
    return dict(repo=repo, git=git, state=state, origin=origin, body=BODY, tmp=tmp_path)
