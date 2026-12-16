"""Exercise the Rust service with the existing Python client, on disposable state only."""

import http.client
import json
import os
from pathlib import Path
import socket
import sys
import urllib.parse

from slopmeister.session.decision_board import service, store


def setup(home, config, db, owner):
    settings = {
        "store": str(db),
        "agent_socket": str(home / "run/agent.sock"),
        "web_socket": str(home / "run/web.sock"),
        "agent_user": str(os.getuid()),
        "web_user": str(os.getuid()),
        "operator_device_id": "test-mac",
        "operator_phone_device_id": "test-phone",
        "tailscale_socket": str(home / "run/whois.sock"),
        "operator": "operator@example.invalid",
        "origin": "https://board.invalid",
        "ikarus_origins": "https://viewer.invalid null",
        "orca": str(home / "bin/orca"),
    }
    config.write_text(json.dumps(settings))
    config.chmod(0o600)
    store.post(db, owner, ({"title": "Synthetic question"}, ""))
    store.post(db, (owner[0], "other"), ({"title": "Other question"}, ""))


def denied(home):

    for name in ("web.sock", "agent.sock"):
        with socket.socket(socket.AF_UNIX) as s:
            s.settimeout(2)
            s.connect(str(home / "run" / name))
            assert s.recv(1) == b""


def main():
    case, home = sys.argv[1], Path(sys.argv[2])
    config = home / "config/board.json"
    db = home / "state/board.sqlite"
    owner = ("run_abcdef", "test")
    if case == "setup":
        setup(home, config, db, owner)
    elif case == "list":
        result = service.call(
            json.loads(config.read_text()), {"run": owner[0], "environment": owner[1], "op": "list"}
        )
        assert result == {"questions": store.listing(db, *owner)}
        assert [q["title"] for q in result["questions"]] == ["Synthetic question"]
    elif case in ("publish", "view"):
        from .grove import publish, view

        (publish if case == "publish" else view)(home, sys.argv[3])
    elif case == "local":
        local(home)
    elif case == "wrong_uid":
        settings = json.loads(config.read_text())
        settings["web_user"] = settings["agent_user"] = str(os.getuid() + 1)
        config.write_text(json.dumps(settings))
    elif case == "denied":
        denied(home)
    elif case == "board":
        board(json.loads(config.read_text()))
    else:
        raise ValueError(case)


def check_notice(settings):
    import subprocess

    root = Path(sys.argv[2])
    entry = root / "bin/decision-board"
    entry.symlink_to(sys.argv[3])
    config = root / "config/board.json"
    relay = subprocess.run(
        [entry, "request", "--config", config],
        check=True,
        input=b'{"op":"pending"}\n',
        capture_output=True,
        timeout=5,
    )
    assert len(json.loads(relay.stdout)["pending"]) == 1
    orca = Path(settings["orca"])
    orca.write_text("""#!/bin/sh
case "$2" in
run-show) echo '{"ok":true,"result":{"run":{"id":"run_abcdef","legacy":0,
"coordinator_handle":"term_test"}}}' ;;
send) echo "$@" > notice
      if test -f allow; then
          echo '{"ok":true,"result":{"messageId":"msg_example"}}'; else echo '{}'; fi ;;
*) exit 1 ;;
esac
""")
    orca.chmod(0o700)
    for accepted in (False, True):
        if accepted:
            (root / "allow").touch()
        result = subprocess.run(
            [sys.argv[3], "serve", "board-notify", "--config", config, "--once"],
            cwd=root,
            env={},
            timeout=5,
        )
        assert result.returncode == (0 if accepted else 1)
        message = (root / "notice").read_text()
        assert "--on test --to term_test" in message and "Choose" not in message
        assert bool(service.call(settings, {"op": "pending"})["pending"]) != accepted


def check_identity(settings, web):
    import socketserver
    import threading

    class Handler(socketserver.StreamRequestHandler):
        def handle(self):
            self.request.settimeout(2)
            line = self.rfile.readline().decode()
            addr = line.split("?addr=")[1].split()[0]
            while self.rfile.readline().strip():
                pass
            device = {"192.0.2.1": "test-mac", "192.0.2.2": "test-phone"}.get(addr, "other")
            data = json.dumps({"Node": {"StableID": device, "Addresses": [addr + "/32"]}})
            self.wfile.write(b"HTTP/1.0 200 OK\r\n\r\n" + data.encode())

    with socketserver.UnixStreamServer(settings["tailscale_socket"], Handler) as server:
        thread = threading.Thread(target=server.serve_forever, args=(0.02,))
        thread.start()
        try:

            def check(addr, login):
                return web(login=login, **{"X-Forwarded-For": "192.0.2." + str(addr)})

            assert check(1, False)[1]["device"] == "mac"
            assert check(2, False)[0] == 403
            assert check(2, True)[1]["device"] == "phone"
            assert check(3, False)[0] == 403
            assert check(3, True)[1]["device"] == "none"
        finally:
            server.shutdown()
            thread.join()


def client_requests(settings):

    def agent(op, **kwargs):
        return service.call(settings, dict(op=op, run="run_abcdef", environment="test", **kwargs))

    def refused(op, **kwargs):
        try:
            agent(op, **kwargs)
        except ValueError as exc:
            assert "no question" in str(exc) or "refused" in str(exc) or "full" in str(exc), exc
        else:
            raise AssertionError(op)

    def web(path="/api/questions", fields=None, login=True, **extra):
        client = http.client.HTTPConnection("board.invalid", timeout=3)
        client.sock = socket.socket(socket.AF_UNIX)
        client.sock.settimeout(3)
        client.sock.connect(settings["web_socket"])
        headers = {"Origin": "https://viewer.invalid", **extra}
        if login:
            headers["Tailscale-User-Login"] = settings["operator"]
        if fields is None:
            client.request("GET", path, headers=headers)
        else:
            headers["Content-Type"] = "application/x-www-form-urlencoded"
            client.request("POST", path, urllib.parse.urlencode(fields), headers)
        response = client.getresponse()
        data = response.read()
        client.close()
        return response.status, json.loads(data) if response.status == 200 else None

    return agent, refused, web


def board(settings):
    agent, refused, web = client_requests(settings)
    assert agent("post", question={"title": "Synthetic question"})["number"] == 1
    check_identity(settings, web)
    assert web(login=False)[0] == 403
    assert web(**{"Tailscale-Funnel-Request": "1"})[0] == 403
    assert web(Origin="null")[0] == 403
    assert web(Host="other.invalid")[0] == 403
    slider(settings, agent, refused, web)
    screenshot(settings, agent, web)
    capacity(agent, refused, web)


def slider(settings, agent, refused, web):
    q = {"title": "Choose 🎨", "input": {"type": "number", "min": 1, "max": 8}}
    number = agent("post", question=q)["number"]
    assert store.post(Path(settings["store"]), ("run_abcdef", "test"), (q, "")) == number
    status, page = web()
    assert status == 200 and page["device"] == "none"
    token = page["questions"][0]["token"]
    path = f"/api/answer/{number}"
    form = {"token": token, "value": "7", "use": "yes"}
    assert web(path, dict(form, token="wrong"))[0] == 400
    assert web(path, dict(form, value="9"))[0] == 400
    assert web(path, form)[1]["outcome"] == "stored"
    assert web(path, dict(form, value="6"))[1]["outcome"] == "taken"
    assert agent("pending")["pending"][0]["number"] == number
    check_notice(settings)
    refused("withdraw", number=number)
    refused("take", number=2)
    assert agent("take", number=number)["answer"] == {"type": "number", "value": 7, "note": ""}
    refused("take", number=number)


def screenshot(settings, agent, web):
    image = (
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lE"
        "QVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="
    )
    n = agent("post", question={"title": "Screenshot", "images": [image]})["number"]
    path = f"/api/image/{n}/1"
    assert web(path)[1] == store.image(Path(settings["store"]), n, 1)
    assert web(path)[1]["data"] == image
    assert agent("read", number=n)["state"] == "open"
    assert agent("remove", number=n) == {"removed": n}
    assert web(path)[0] == 404


def capacity(agent, refused, web):
    import base64

    image = base64.b64encode(b"invalid").decode()
    refused("post", question={"title": "Bad", "images": [image]})
    refused("post", question={"title": "Too large", "context": "a" * 17000})
    refused("post", question={"title": "Extra", "unexpected": True})
    # Python counts a space after each comma and colon in the text envelope.
    request = {
        "op": "post",
        "run": "run_abcdef",
        "environment": "test",
        "question": {"title": "Limit", "context": "🎨" * 4000, "recommendation": ""},
    }
    q = request["question"]
    q["recommendation"] = "a" * (service.MAX_REQUEST - service._text_bytes(request))
    refused("post", question=dict(q, recommendation=q["recommendation"] + "a"))
    assert agent("remove", number=agent("post", question=q)["number"])["removed"]
    n = agent("post", question={"title": "Dismiss"})["number"]
    token = web()[1]["questions"][0]["token"]
    assert web(f"/api/remove/{n}", {"token": token})[0] == 400
    assert agent("withdraw", number=n) == {"removed": n}
    for i in range(48):
        agent("post", question={"title": f"Test {i}"})
    refused("post", question={"title": "Full"})
    assert agent("post", question={"title": "Synthetic question"})["number"] == 1
    token = web()[1]["questions"][-1]["token"]
    assert web("/api/answer/1", {"token": token, "note": "OK"})[1]["outcome"] == "stored"
    assert agent("post", question={"title": "Full"})["number"] > 50


def local(home):

    cfg = json.loads((home / "local.json").read_text())
    folder = home / "state/slopmeister/board"
    sock = folder / "agent.sock"
    assert folder.stat().st_mode & 0o777 == 0o700
    assert sock.stat().st_mode & 0o777 == 0o600

    def call(op, **kwargs):
        return service.call({"agent_socket": str(sock)}, dict(op=op, run="run_abcdef", **kwargs))

    def deny(op, **kwargs):
        try:
            call(op, **kwargs)
        except ValueError as exc:
            assert "refused" in str(exc)
        else:
            raise AssertionError(op)

    local_form(cfg, call, deny)
    assert call("stop")["stopped"]


def local_form(cfg, call, deny):

    origin = call("status")["url"].rstrip("/")
    assert origin == f"http://127.0.0.1:{cfg['port']}"
    deny("pending")
    client = http.client.HTTPConnection("127.0.0.1", cfg["port"], timeout=3)

    def web(path, fields=None):
        headers = {"Origin": origin}
        if fields is None:
            client.request("GET", path, headers=headers)
        else:
            headers["Content-Type"] = "application/x-www-form-urlencoded"
            client.request("POST", path, urllib.parse.urlencode(fields), headers)
        reply = client.getresponse()
        data = reply.read()
        return reply.status, data

    assert b"Decision board" in web("/")[1]
    local_actions(cfg, call, deny, web)


def local_actions(cfg, call, deny, web):
    action = {
        "kind": "merge",
        "target": {
            "forge": "github",
            "repository": "example.invalid/a/b",
            "branch": "test",
            "pull_request": 1,
            "head": "a" * 40,
            "base": "b" * 40,
        },
    }
    question = {"title": "Synthetic", "actions": [action]}
    if not cfg["actions"]:
        deny("post", question=question)
    else:
        for i in [1, 2]:
            if i == 2:
                action = {
                    "kind": "commit",
                    "text": "Test",
                    "target": {
                        "directory": "/demo",
                        "branch": "test",
                        "head": "a" * 40,
                        "tree": "b" * 40,
                    },
                }
                question["actions"] = [action]
            assert call("post", question=question)["number"] == i
            token = json.loads(web("/api/questions")[1])["questions"][0]["token"]
            code, _ = web(f"/api/answer/{i}", {"action": 1, "token": token})
            assert code == (400 if i == 1 else 200)
        deny("take", number=2, expect=[action])
        stale = dict(action, text="Different")
        answer = call("take", number=2, expect=stale)["answer"]
        assert answer["matched"] is None
        assert answer["reason"] == "the pressed action differs from the fresh read"
        batch(call, deny, web, action, stale)


def batch(call, deny, web, action, stale):
    from slopmeister.session.decision_board import actions

    shown = [action, dict(action, text="Second"), dict(action, text="Third")]
    question = {"title": "Batch", "actions": shown, "approve_all": True}
    n = call("post", question=question)["number"]
    record = json.loads(web("/api/questions")[1])["questions"][0]
    assert web(f"/api/answer/{n}", {"action": "all", "token": record["token"]})[0] == 200
    deny("take", number=n, expect=[action])
    expect = [action, None, stale]
    record["answer"] = {"type": "action", "source": "local", "all": True, "note": ""}
    answer = call("take", number=n, expect=expect)["answer"]
    assert answer == actions.taken(record, expect)
    assert [item["action"] for item in answer["matched"]] == [1]
    assert [item["action"] for item in answer["refused"]] == [2, 3]
    deny("take", number=n, expect=shown)


if __name__ == "__main__":
    main()
