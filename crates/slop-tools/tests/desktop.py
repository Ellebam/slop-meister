"""Simulate the desktop image boundary. No field, display, Docker daemon or account is needed."""

import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile

ID = "a" * 64
IMAGE = "fixture:local"


def docker():
    args = sys.argv[1:]
    home = Path.home()
    current = home / "running"
    if args[:2] == ["context", "inspect"]:
        print("unix:///fixture")
    elif args[0] == "ps":
        print(current.read_text() if current.exists() else "")
    elif args[0] == "run":
        assert args[-1] == IMAGE and "--pull=never" in args
        assert "-p" not in args and "--cap-drop=ALL" in args
        current.write_text(ID)
        print(ID)
    elif args[0] == "rm":
        assert args[-1] == current.read_text() == ID
        current.unlink()
    elif args[0] == "exec":
        assert ID in args and current.read_text() == ID
        inside(home, args[-1])
    else:
        raise AssertionError("Unexpected Docker call")


def inside(home, script):
    if "getdisplaygeometry" in script and "png:-" in script:
        sys.stdout.buffer.write(b"1280 800\n\x89PNG\r\n\x1a\nfixture")
    elif "getdisplaygeometry" in script:
        changed = 99999 if (home / "changed").exists() else 0
        print(f"client=1\ngeometry=1280 800\nheld=0\ncaps=off\nchanged={changed}")
    elif "mouseup" in script:
        print("0")
    elif "mousemove" in script:
        (home / "input").write_text(script)
    elif "xclip" in script:
        assert sys.stdin.read() == "test"
    elif "xdotool" in script and "key " in script:
        (home / "input").write_text(script)


def launch(root, name):
    repo = root / name
    repo.mkdir()
    record = root / ".local/state/slop/launch" / (hashlib.sha256(bytes(repo)).hexdigest() + ".json")
    record.parent.mkdir(parents=True, exist_ok=True)
    record.write_text(
        json.dumps(
            dict(
                version=1,
                state="confirmed",
                workspace=str(repo),
                task=name,
                tool="opencode",
                session_id="fixture",
            )
        )
    )
    record.chmod(0o600)
    return str(repo)


def test(root):
    stub = root / "docker"
    stub.write_text(f"#!{sys.executable}\n" + Path(__file__).read_text())
    stub.chmod(0o700)
    repo = launch(root, "owner")
    other = launch(root, "other")

    def run(*args, reason=None, workspace=repo):
        env = dict(PATH=str(root), HOME=str(root), SLOPMEISTER_SESSION_WORKSPACE=workspace)
        out = subprocess.run(
            [sys.argv[1], "desktop", *args], env=env, capture_output=True, timeout=10
        )
        value = json.loads(out.stdout)
        assert out.returncode == int(reason is not None), (args, value)
        if reason:
            assert value["reason"] == reason, (args, value)
        return value

    run("start", reason="DESKTOP_IMAGE_REQUIRED")
    assert not (root / "running").exists()
    run("start", "--image", IMAGE)
    assert run("status")["owner"] == "owner"
    run("shot", workspace=other, reason="DESKTOP_OTHER_SESSION")
    run("click", "10", "20", reason="DESKTOP_LOOK_FIRST")
    shot = Path(run("shot")["path"])
    assert shot.is_file() and not shot.stat().st_mode & 0o077
    check_input(root, run)
    transfer(run, root)
    assert not shot.exists() and not (root / "running").exists()


def transfer(run, root):
    run("handover")
    run("shot", reason="DESKTOP_OPERATOR_HAS_CONTROL")
    run("takeover")
    run("click", "10", "20", reason="DESKTOP_LOOK_FIRST")
    (root / "running").write_text("b" * 64)
    run("stop", reason="DESKTOP_CONTAINER_CHANGED")
    (root / "running").write_text(ID)
    run("stop")
    run("start", "--image", IMAGE)
    (root / "running").unlink()
    assert run("status")["result"] == "DESKTOP_GONE"
    run("stop", "--abandon")


def check_input(root, run):
    (root / "changed").touch()
    run("scroll", "12", "4", "-3", reason="DESKTOP_SCREEN_CHANGED")
    assert not (root / "input").exists()
    (root / "changed").unlink()
    run("shot")
    run("scroll", "12", "4", "-3")
    assert "--repeat 3" in (root / "input").read_text()
    run("scroll", "12", "4", "-3", reason="DESKTOP_LOOK_FIRST")
    run("shot")
    run("click", "10", "20", "--double")
    assert "--repeat 2" in (root / "input").read_text()
    run("shot")
    run("key", "Return", reason="DESKTOP_FIELD_REQUIRED")
    run("key", "ctrl+a;exit", reason="DESKTOP_KEY_REFUSED")
    run("clip", "https://example.test/", reason="DESKTOP_URL_ADDRESS_BAR_ONLY")
    run("clip", "test")


if Path(sys.argv[0]).name == "docker":
    docker()
else:
    with tempfile.TemporaryDirectory() as folder:
        test(Path(folder).resolve())
