"""Use two disposable homes and the real remote-stdio handler for ownership transfers."""

import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def run(host, *args, error=None):
    home = root / host
    env = dict(
        HOME=str(home),
        PATH=f"{root}:{os.environ['PATH']}",
        TEST_CALLS=str(home / "calls"),
        TEST_SLOP=sys.argv[1],
        ORCA_AGENT_SESSION_ID="chat",
        PLOT_SESSION_ORCA=str(Path(__file__).with_name("orca").resolve()),
    )
    result = subprocess.run(
        [sys.argv[1], "--json", *args],
        env=env,
        timeout=15,
        cwd=home / ".orca/bots/demo",
        capture_output=True,
    )
    data = json.loads(result.stdout)
    if error:
        assert result.returncode == 1 and error in data["error"], data
    else:
        assert result.returncode == 0, (args, data, result.stderr)
        return data["result"]


def node(host, *args, error=None):
    return run(host, "node", *args, error=error)


os.umask(0o077)
with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
    root = Path(tmp).resolve()
    for tool in ("codex", "claude"):
        (root / tool).symlink_to("/usr/bin/true")
    ssh = root / "ssh"
    ssh.write_text("""#!/usr/bin/env python3
import os,sys
from pathlib import Path
assert sys.argv[-3]=="--" and sys.argv[-1]==".local/bin/slop remote-stdio"
assert sys.argv[-2] in ("alpha","beta")
if (Path.home()/"offline").exists():
    sys.exit(255)
os.environ["HOME"]=str(Path.home().parent/sys.argv[-2])
os.execv(os.environ["TEST_SLOP"],["slop","remote-stdio"])
""")
    ssh.chmod(0o700)
    for name in ("alpha", "beta"):
        home = root / name
        config = home / ".config/slop"
        config.mkdir(parents=True)
        (config / "host").write_text(name)
        (config / "hosts.json").write_text(
            '{"agent_hosts":{"hosts":{"alpha":{},"beta":{}}},"bots":{"hosts":{"alpha":{}}}}'
        )
        bot = home / ".orca/bots/demo"
        bot.mkdir(parents=True)
        (bot / "bot.json").write_text('{"id":"demo"}')
        (home / ".ssh").mkdir()
        (home / ".ssh/slopmeister-remote.conf").write_text("Host alpha\nHost beta\n")
        data = home / ".local/share/slop"
        digest = hashlib.sha256(b"demo").hexdigest()
        pin = data / "releases" / digest / "slop"
        pin.parent.mkdir(parents=True)
        pin.write_bytes(b"demo")
        pin.chmod(0o700)
        (data / "current").symlink_to("releases/" + digest)

    take = ["takeover", "--plot", "demo", "--from", "alpha"]
    back = ["handback", "--plot", "demo"]
    unrelated = ["launch", "slopmeister", "slopmeister-check", "--directory", "--preflight"]
    node("beta", *take, error="has not drained")
    node("beta", *take, "--attested", "unreachable", error="isolation statement")
    fenced = "alpha cannot act or restart for demo. Successor is beta."
    assert node("beta", *take, "--attested", fenced)["confirmed"] == ["beta"]
    assert node("alpha", "status")["roster"]["plots"] == {}
    assert node("alpha", "drain")["drained"]
    node("alpha", *back, error="has not drained")
    assert node("alpha", "drain", "--host", "beta")["drained"]
    for host in ("alpha", "beta"):
        run(host, *unrelated, error="node drained")
    assert node("alpha", *back)["owner"]["generation"] == 2
    assert node("alpha", "status")["roster"]["active"] == {"demo": 2}
    assert not node("beta", "status")["roster"]["active"]
    for host in ("alpha", "beta"):
        assert run(host, *unrelated)["preflight"]
    assert node("beta", "drain", "--host", "alpha")["drained"]
    state = root / "beta/.local/state/slop"
    index = state / "launch-index.json"
    index.write_text(json.dumps({"version": 1, "refs": {"missing": "a" * 64}}))
    node("beta", *take, error="incomplete launch index")
    assert not node("beta", "status")["roster"]["active"]
    index.write_text(json.dumps({"version": 1, "refs": {}}))
    (state / "launch-refs").mkdir()
    assert node("beta", *take)["confirmed"] == ["alpha", "beta"]
    assert node("beta", "drain")["drained"]
    offline = root / "beta/offline"
    offline.touch()
    node("alpha", *back, error="handback committed, check former node drain")
    assert node("alpha", "status")["roster"]["active"] == {"demo": 4}
    assert node("beta", "status")["drained"]
    offline.unlink()
    assert node("alpha", *back)["owner"]["generation"] == 4
    for host in ("alpha", "beta"):
        assert not node(host, "status")["drained"], host
    assert node("beta", "drain")["drained"]
    assert node("alpha", *back)["owner"]["generation"] == 4
    assert node("beta", "status")["drained"]

    # A new transfer also drains plots that already returned to the primary.
    first = [
        "launch",
        "slopmeister",
        "slopmeister-check",
        "--directory",
        "--preflight",
        "--managed-by",
        "bot:Demo",
    ]
    for plot in ("slopmeister", "example-app"):
        assert node("alpha", "drain")["drained"]
        node("beta", "takeover", "--plot", plot, "--from", "alpha")
        node("beta", "drain")
        if plot == "example-app":
            down = root / "alpha/offline"
            down.touch()
            node("alpha", "handback", "--plot", plot, error="remote unreachable")
            down.unlink()
            assert node("alpha", "status")["drained"]
            run("alpha", *first, error="plot owner held or changed")
            # A reachable peer may have a different record for the earlier return.
            file = state / "roster.json"
            remote = json.loads(file.read_text())
            remote["plots"]["slopmeister"]["generation"] += 2
            file.write_text(json.dumps(remote))
            node("alpha", "handback", "--plot", plot, error="owner comparison failed")
            assert node("alpha", "status")["drained"]
            remote = json.loads(file.read_text())
            remote["plots"]["slopmeister"]["generation"] -= 2
            file.write_text(json.dumps(remote))
        node("alpha", "handback", "--plot", plot)
        assert run("alpha", *first)["preflight"]
    assert node("alpha", "status")["roster"]["active"] == {
        "demo": 4,
        "slopmeister": 2,
        "example-app": 2,
    }
    assert run(
        "alpha", "launch", "example-notes", "example-notes-check", "--directory", "--preflight"
    )["preflight"]
    node("alpha", "drain")
    node("alpha", "handback", "--plot", "example-app", error="conflicting transfer records")
    assert node("alpha", "status")["drained"]
    run("alpha", *first, error="plot owner held or changed")
