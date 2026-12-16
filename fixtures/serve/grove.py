"""Grove producer and viewer contract in the test kit's private directory."""

import http.client
import json
import os
import socket
import subprocess
import time

HOST = "grove.example.ts.net:8443"
PAGE = b"<!doctype html><title>Test</title>"


def publish(home, slop):
    os.umask(0o077)
    pages = home / "pages"
    pages.mkdir()
    pages.chmod(0o2750)
    config = home / "config/grove.json"
    config.write_text(json.dumps({"directory": str(pages), "base_url": f"https://{HOST}"}))
    alias = home / "bin/grove"
    alias.symlink_to(slop)

    def invoke(*args, data=b"", code=0):
        result = subprocess.run(
            args,
            cwd=home,
            input=data,
            capture_output=True,
            timeout=5,
            env={"HOME": str(home), "PATH": os.defpath},
        )
        assert result.returncode == code, (result.returncode, result.stderr)
        return result

    storage(invoke, pages, alias, config, slop)
    source, publish_args, url = worktree(invoke, home, pages, slop, config)
    remote_route(home, config, source, publish_args, url)
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        (home / "port").write_text(str(sock.getsockname()[1]))


def storage(invoke, pages, alias, config, slop):
    receive = [alias, "receive", "--config", config]
    url = invoke(*receive, data=PAGE).stdout.decode().strip()
    assert url.startswith(f"https://{HOST}/")
    page = pages / url.split("/")[-1]
    assert page.read_bytes() == PAGE
    assert page.stat().st_mode & 0o777 == 0o640
    assert page.stat().st_gid == pages.stat().st_gid
    assert (pages / ".lock").stat().st_mode & 0o777 == 0o600
    os.utime(page, (1, 1))
    unknown = pages / "unknown"
    unknown.touch()
    cleanup = [slop, "bloom", "cleanup", "--config", config]
    for args in (cleanup, receive):
        assert b"GROVE_UNEXPECTED_ENTRY" in invoke(*args, data=PAGE, code=65).stderr
        assert page.exists() and unknown.exists()
    unknown.unlink()
    invoke(*cleanup)
    assert not page.exists()


def worktree(invoke, home, pages, slop, config):
    large = pages / ("0" * 32 + ".html")
    with large.open("wb") as stream:
        stream.truncate(64 * 1024 * 1024)
    os.utime(large, (2200000000, 2200000000))
    work = home / "work"
    invoke("git", "init", "-q", work)
    source = work / "bloom-test.html"
    source.write_bytes(PAGE)
    publish_args = [
        slop,
        "bloom",
        "publish",
        "--worktree",
        work,
        "--config",
        config,
        "--page",
        source,
    ]
    assert b"source" in invoke(*publish_args, code=1).stderr
    (work / ".gitignore").write_text("bloom-*.html\n")
    link = home / "other"
    link.hardlink_to(source)
    assert b"source" in invoke(*publish_args, code=1).stderr
    link.unlink()
    url = invoke(*publish_args).stdout.decode().strip()
    assert url.startswith(f"https://{HOST}/")
    assert not large.exists()
    (home / "url").write_text(url)
    return source, publish_args, url


def remote_route(home, config, source, publish_args, url):
    route = home / ".ssh/slopmeister-remote.conf"
    route.parent.mkdir()
    route.write_text("Host test\n")
    remote = home / "config/remote.json"
    remote.write_text(json.dumps({"host": "test", "base_url": f"https://{HOST}"}))
    ssh = home / "mock/ssh"
    ssh.parent.mkdir()
    ssh.write_text("""#!/bin/sh
case "$*" in *"-- test /bin/zsh -lc '/usr/local/bin/grove receive'") ;; *) exit 2 ;; esac
cat > sent
cat receipt
""")
    ssh.chmod(0o700)
    remote_args = [remote if arg == config else arg for arg in publish_args]
    for receipt, expected in [(url, url), ("https://other.invalid/bad", str(source))]:
        (home / "receipt").write_text(receipt)
        # Only the synthetic ssh is visible. The test must never try a real host.
        git = ssh.parent / "git"
        if not git.exists():
            git.symlink_to("/usr/bin/git")
            (ssh.parent / "cat").symlink_to("/bin/cat")
        result = subprocess.run(
            remote_args,
            cwd=home,
            capture_output=True,
            check=True,
            timeout=5,
            env={"HOME": str(home), "PATH": str(ssh.parent)},
        )
        assert result.stdout.decode().strip() == expected
        assert (home / "sent").read_bytes() == PAGE


def view(home, slop):
    path = "/" + (home / "url").read_text().split("/")[-1]
    port = int((home / "port").read_text())

    def request(method="GET", route=path, **headers):
        client = http.client.HTTPConnection("127.0.0.1", port, timeout=3)
        client.request(method, route, headers={"Host": HOST, **headers})
        res = client.getresponse()
        assert "sandbox allow-scripts" in res.getheader("Content-Security-Policy")
        assert res.getheader("Cache-Control") == "no-store"
        data = res.read()
        client.close()
        return res.status, data

    for _ in range(100):
        try:
            assert request() == (200, PAGE)
            break
        except ConnectionRefusedError:
            time.sleep(0.01)
    else:
        raise AssertionError("no loopback viewer")
    assert request("HEAD") == (200, b"")
    assert request("POST")[0] == 404
    assert request(Host="other.invalid")[0] == 404
    assert request(Origin="null")[0] == 404
    for route in ("/", "/.lock", "/../config/grove.json", path + "?query"):
        assert request(route=route)[0] == 404
    assert request() == (200, PAGE)
