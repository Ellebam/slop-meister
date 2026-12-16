"""Drive the installed aliases against the same isolated provider and HTTP recorder."""

from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import threading

ROOT = Path(__file__).resolve().parents[2]


class Recorder(BaseHTTPRequestHandler):
    def reply(self, body):
        self.send_response(200)
        self.end_headers()
        self.wfile.write(json.dumps(body).encode())

    def do_POST(self):
        data = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        self.server.questions.append(data)
        self.reply({"accepted": self.server.receipt})

    def do_GET(self):
        self.server.reads.append(self.headers.get("Authorization") == "Bearer inert")
        key = self.server.questions[-1]["id"]
        self.reply({"attributes": {"decisions": {key: self.server.verdict}}})

    def log_message(self, *args):
        pass


def private(path, data, mode=0o600):
    path.parent.mkdir(parents=True, mode=0o700, exist_ok=True)
    path.write_text(data)
    path.chmod(mode)


def setup(home, server):
    cli = home / "bin/op"
    cli.parent.mkdir()
    private(
        home / "real/op",
        """#!/bin/sh
set -eu
touch "$HOME/call"
test "$TMPDIR" = "$XDG_RUNTIME_DIR"
if test "$1" = item; then
  echo '[{"vault":{"id":"a","name":"First"},"id":"x","title":"Entry",
         "category":"Login","notes":"hidden-marker"}]'
  exit
fi
test "$1" = run
shift
while test "$1" != --; do shift; done
shift
exec "$@"
""",
        0o700,
    )
    env = dict(
        HOME=str(home),
        PATH=f"{home}/bin:{home}/real:/usr/bin:/bin",
        SLOPMEISTER_SECRET_BROKER="1",
        SLOPMEISTER_PHONE_SESSION="1",
        XDG_RUNTIME_DIR=str(home),
        TMPDIR="child root",
        OP_CONNECT_TOKEN="hidden-marker",
    )
    private(
        home / ".config/slop/config.toml", "[features]\nonepassword=true\nhome_assistant=true\n"
    )
    folder = home / ".config/slopmeister/op"
    private(
        folder / "tiers.json",
        json.dumps({"tier-one": [{"name": "First"}], "tier-two": [{"name": "Other"}]}),
    )
    for tier in ["one", "two"]:
        private(folder / f"tier-{tier}.token", "hidden-marker")
    url = f"http://127.0.0.1:{server.server_port}"
    private(
        folder / "home-assistant.json",
        json.dumps(dict(ask_url=url + "/ask", answer_url=url + "/answer", token="inert")),
    )
    private(home / "one", "A=op://First/Item/value\nB=old\n")
    private(home / "two", "A=op://Other/Item/value\nB=updated\nC=$B\n")
    private(home / "bad", "PYTHONPATH=hidden-marker\n")
    private(home / "unknown", "A=op://Unknown/Item/value\n")
    private(home / "invalid", "A=op://Unknown\n")
    return cli, env


def compare(home, server):
    cli, env = setup(home, server)
    child = [
        "sh",
        "-c",
        'test -z "$OP_SERVICE_ACCOUNT_TOKEN$OP_CONNECT_TOKEN" && '
        'test "$TMPDIR" = "child root" && test "$C" = updated && '
        'test "$A" = op://Other/Item/value && printf ok && exit 23',
    ]
    request = ["run", "--env-file=one", "--env-file", "two", "--", *child]
    outer = ["tier-two", "--reason", "Verify access", "--", "op"]
    cases = [
        (["documents", "get"], 1, False),
        (["read", "op://First/Item/value"], 1, False),
        (["inject"], 1, False),
        (["--account", "example", "run", "--", "true"], 1, False),
        (["run", "--env-file", "unknown", "--", "true"], 1, False),
        (["run", "--env-file", "invalid", "--", "true"], 1, False),
        (["run", "--", "op", "desktop", "--", "true"], 1, False),
        (["desktop", "--", "op", "run", "--no-masking", "--", "true"], 2, False),
        (["desktop", "--", "op", "metadata", "--vault", "First"], 1, False),
        (["items", "--format=json", "get"], 1, False),
        (["run", "--no-masking", "--", "true"], 1, False),
        (["run", "--env-file=bad", "--", "true"], 1, False),
        (["run", "--env-file=one", "--", "true"], 0, True),
        (["desktop", "--", "op", "run", "--", "true"], 0, True),
        (request, 1, False),
        (outer + request, 23, True),
        (outer + ["metadata", "--vault", "First", "--search", "entry"], 0, True),
    ]
    expected = {}
    for rust in (False, True):
        if rust:
            cli.unlink()
            cli.symlink_to(sys.argv[1])
        else:
            private(
                cli,
                f"#!{sys.executable}\nimport sys\nsys.path.insert(0,{str(ROOT)!r})\n"
                "from slopmeister.session.secret_run import main\nsys.exit(main(sys.argv[1:]))\n",
                0o700,
            )
        for args, code, called in cases + [(outer + request, 1, False)] * 2:
            exercise(cli, env, server, (args, code, called), outer + request)
            if args[0] == "tier-two":
                verify_question(server, expected, tuple(args))
            else:
                assert not server.questions


def exercise(cli, env, server, case, requested):
    args, code, called = case
    home = cli.parent.parent
    server.questions, server.reads = [], []
    server.verdict = "approved" if called else "denied"
    server.receipt = not (args == requested and not called and server.refused)
    if args == requested and not called:
        server.refused = not server.refused
    marker = home / "call"
    marker.unlink(missing_ok=True)
    out = subprocess.run([cli, *args], env=env, cwd=home, capture_output=True, timeout=10)
    assert b"hidden-marker" not in out.stdout + out.stderr
    assert out.returncode == code and marker.exists() == called, (
        cli.is_symlink(),
        args[0],
        code,
        out.returncode,
    )
    if code == 23:
        assert out.stdout == b"ok"
    if called and "metadata" in args:
        assert json.loads(out.stdout)[0]["title"] == "Entry"


def verify_question(server, expected, key):
    assert len(server.questions) == 1
    assert server.reads == ([True] if server.receipt else [])
    question = server.questions[0]
    assert len(question["id"]) == 32 and "Verify access" in question["message"]
    assert "hidden-marker" not in str(question)
    assert question["message"] == expected.setdefault(key, question["message"])


with tempfile.TemporaryDirectory() as tmp, ThreadingHTTPServer(("127.0.0.1", 0), Recorder) as http:
    http.refused = False
    thread = threading.Thread(target=http.serve_forever, daemon=True)
    thread.start()
    try:
        compare(Path(tmp).resolve(), http)
    finally:
        http.shutdown()
        thread.join()
