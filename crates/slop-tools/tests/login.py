"""One private page-tool double and a loopback service with independent sign-in state."""

import http.server
import json
import os
from pathlib import Path
import secrets
import shutil
import subprocess
import sys
import tempfile
import threading
import urllib.request

ACCOUNT = "tester@example.test"
ORIGIN = "https://login.microsoftonline.com"


class Account(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def screen(self):
        account = "other@example.test" if self.server.case == "mismatch" else ACCOUNT
        nodes = [
            ("titleTextView", "Sign in"),
            ("auth_message_text_view", "Test&#10;" + account),
            ("auth_enter_correct_num_text_input", self.server.entered),
            ("positiveButton", "Yes"),
        ]
        if self.server.signed_in:
            nodes = [("done", "Done")]
        return (
            '<?xml version="1.0"?><hierarchy>'
            + "".join(
                f'<node package="com.azure.authenticator" text="{value}" enabled="true" '
                f'resource-id="com.azure.authenticator:id/{name}" '
                f'bounds="[0,{i * 50}][50,{i * 50 + 50}]" />'
                for i, (name, value) in enumerate(nodes)
            )
            + "</hierarchy>"
        )

    def device(self, data):
        args = data["args"]
        assert args[:2] == ["-s", "emulator-5554"]
        args = args[2:]
        if args == ["emu", "avd", "name"]:
            result = "authenticator"
        elif args == ["exec-out", "uiautomator", "dump", "/dev/tty"]:
            result = self.screen()
        elif args == ["shell", "dumpsys", "window", "InputMethod"]:
            result = "isVisible=false"
        elif args[:3] == ["shell", "input", "tap"]:
            self.server.tapped = True
            if args[4] == "175":
                self.server.signed_in = self.server.entered == self.server.number
            else:
                assert args[4] == "125"
            result = ""
        elif args[0] == "shell" and args[1].startswith("read "):
            self.server.entered = data["input"]
            result = ""
        else:
            raise AssertionError("Unexpected device operation")
        return result

    def fill(self, data):
        self.server.submitted = True
        assert data["own"] == "owned"
        [step] = data["steps"]
        [field] = step["fields"]
        if (
            self.server.case == "code"
            and step["origin"] == ORIGIN
            and step["path"] == "/test"
            and field["value"] == self.server.code
        ):
            self.server.signed_in = True
            return {"result": "BROWSER_LOGIN_SUBMITTED"}
        return {"result": "BROWSER_BLOCKED", "phase": "preflight"}

    def do_POST(self):
        data = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        case = self.server.case
        page = dict(origin=ORIGIN, path="/test", account=ACCOUNT, field=True)
        if case == "foreign":
            page["origin"] = "https://wrong.example.test"
        if case == "other":
            page["account"] = "other@example.test"
        if self.path == "/page":
            result = dict(page, number=self.server.number)
        elif self.path == "/device":
            result = self.device(data)
        elif self.path == "/fill":
            result = self.fill(data)
        else:
            raise AssertionError("Unexpected request")
        self.send_response(200)
        self.end_headers()
        self.wfile.write(json.dumps(result).encode())


def page_tool():
    def request(path, data):
        url = (Path.home() / "service").read_text() + path
        with urllib.request.urlopen(url, json.dumps(data).encode(), timeout=3) as reply:
            return json.load(reply)

    assert not any(key.startswith("BROWSER_LOGIN_") for key in os.environ)
    if Path(sys.argv[0]).name == "adb":
        print(request("/device", {"args": sys.argv[1:], "input": sys.stdin.read().strip()}))
    elif "eval" in sys.argv:
        print("### Result")
        print(json.dumps(json.dumps(request("/page", {}))))
        print("###")
    elif Path(sys.argv[1]).name == "playwright-cli.js":
        with (Path.home() / "calls").open("a") as calls:
            print(*sys.argv[2:], file=calls)
        if (Path.home() / "peer").exists():
            print("- keep:\n  - status: open\n- job: (attached)")
    else:
        data = json.load(sys.stdin)
        if data["action"] == "filled":
            print(json.dumps({"result": "EMPTY", "address": ORIGIN + "/test"}))
        elif data["action"] == "fill":
            print(json.dumps(request("/fill", data)))
        else:
            raise AssertionError("Unexpected browser command")


def setup(server, home, state, runtime):
    (home / "service").write_text(f"http://127.0.0.1:{server.server_port}")
    node = home / "node"
    node.write_text(f"#!{sys.executable}\n" + Path(__file__).read_text())
    node.chmod(0o700)
    shutil.copy(node, home / "adb")
    library = home / ".local/share/slopmeister/playwright/node_modules/playwright-core"
    library.mkdir(parents=True)
    sockets = runtime / "sockets/browser"
    sockets.mkdir(parents=True, mode=0o700)
    sockets.parent.chmod(0o700)
    (sockets / "test.sock").touch()
    owner = state / "owner.json"
    owner.write_text(
        json.dumps(
            dict(
                profile=runtime.name,
                worktree=str(Path.cwd()),
                own="owned",
                mode="playwright",
                filtered=True,
            )
        )
    )
    owner.chmod(0o600)
    env = dict(
        PATH=str(home) + os.pathsep + os.environ["PATH"],
        HOME=str(home),
        SLOPMEISTER_SESSION_WORKSPACE=str(Path.cwd()),
    )
    return env


def test(binary, server, home, state, runtime):
    env = setup(server, home, state, runtime)
    for case in ["other", "foreign", "expired", "code", "mismatch", "match"]:
        server.case = case
        server.code = str(100000 + secrets.randbelow(900000))
        server.number = str(100 + secrets.randbelow(900))
        server.signed_in = server.tapped = server.submitted = False
        server.entered = ""
        action = "approve" if case in ("match", "mismatch") else "code"
        ok = case in ("code", "match")
        env["BROWSER_LOGIN_OTP"] = server.code
        result = subprocess.run(
            [binary, "authenticator", action, state, "--account", ACCOUNT],
            env=env,
            capture_output=True,
            timeout=15,
        )
        assert server.code.encode() not in result.stdout + result.stderr
        assert server.number.encode() not in result.stdout + result.stderr
        assert result.returncode == (0 if ok else 1), case
        assert server.signed_in == ok, case
        if case == "match":
            assert json.loads(result.stdout)["result"] == "AUTHENTICATOR_APPROVED"
        if case == "code":
            assert json.loads(result.stdout)["result"] == "AUTHENTICATOR_CODE_ENTERED"
        assert server.code.encode() not in (state / "owner.json").read_bytes()
        assert server.tapped == (case == "match")
        assert server.submitted == (case in ("code", "expired"))
    failed_start(binary, env, home, runtime)


def failed_start(binary, env, home, runtime):
    (runtime / "sockets/browser/test.sock").unlink()
    (home / "tmutil").write_text("#!/bin/sh\nexit 0\n")
    (home / "tmutil").chmod(0o700)
    calls = home / "calls"
    for peer in (False, True):
        if peer:
            (home / "peer").touch()
        calls.write_text("")
        result = subprocess.run(
            [binary, "browser", "start", "--profile", runtime.name, "https://example.test/"],
            env=env,
            capture_output=True,
            timeout=15,
        )
        assert result.returncode == 1
        log = calls.read_text()
        assert ("-s=keep open" in log) == (not peer)
        assert "list --all" in log
        assert ("-s=keep close" in log) == (not peer)
        assert json.loads(result.stdout)["reason"] == "BROWSER_PAGE_NOT_REACHED"


if Path(sys.argv[0]).name in ("node", "adb"):
    page_tool()
else:
    base = Path("/tmp").resolve()
    pool = base / f"sm-browser-{os.getuid()}"
    pool.mkdir(exist_ok=True, mode=0o700)
    assert (
        pool.resolve() == pool
        and pool.stat().st_uid == os.getuid()
        and not pool.stat().st_mode & 0o077
    )
    with (
        http.server.HTTPServer(("127.0.0.1", 0), Account) as service,
        tempfile.TemporaryDirectory(dir=Path.home()) as home,
        tempfile.TemporaryDirectory(prefix="slopmeister-browser-", dir=base) as state,
    ):
        profile = pool / ("qa-" + secrets.token_hex(6))
        profile.mkdir(mode=0o700)
        threading.Thread(target=service.serve_forever, daemon=True).start()
        try:
            test(sys.argv[1], service, Path(home).resolve(), Path(state), profile)
        finally:
            service.shutdown()
            shutil.rmtree(profile)
