"""`workstation clean` lists agent leftovers with sizes and removes exactly those with --apply."""

import json
import os
from pathlib import Path
import subprocess
import sys
import time

import pytest

from slopmeister.workstation import clean
from tests.support.fakes import fake_binary, path_with

# Holds the owner lock like a live review process, then reports that it holds it.
HOLDER = (
    "import fcntl, sys, time; f = open(sys.argv[1]); fcntl.flock(f, fcntl.LOCK_EX); "
    "print(1, flush=True); time.sleep(60)"
)
OLD = time.time() - 8 * 24 * 3600
# The Docker stand-in logs its arguments and whether BuildKit was switched off.
DOCKER_RECORD = 'echo "$*${DOCKER_BUILDKIT:+ BUILDKIT=$DOCKER_BUILDKIT}"'
REMOVED = [
    "checks/run-gone",
    "checks/run-active/checkout",
    "checks/run-recordless-old",
    "checks/run-recordless-young/checkout",
    "spine-tests/run-1/logs",
    "slots/code-slot2.failed-1",
    "X/org.chromium.Chromium.code_sign_clone/code_sign_clone.old",
]
KEPT = [
    "checks/run-active/evidence",
    "checks/run-live/checkout",
    "checks/run-busy/checkout",
    "checks/run-leased/checkout",
    "checks/run-recordless-young/evidence",
    "spine-tests/run-1/run.json",
    "spine-tests/run-1/result.json",
    "slots/code-slot1/tester.json",
    "slots/code-slot3.failed-1",
    "X/org.chromium.Chromium.code_sign_clone/code_sign_clone.young",
    "authenticator/accounts.json",
    "workspace/README.md",
]


def _live(command, **options):
    process = subprocess.Popen(command, stdout=subprocess.PIPE, text=True, **options)
    assert process.stdout.readline().strip() == "1"
    return process


def _seed(place, removed_workspace: Path) -> None:
    for relative in [*REMOVED, *KEPT]:
        path = place(relative)
        if path.suffix == ".json" or path.name == "README.md":
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text("{}")
        else:
            path.mkdir(parents=True, exist_ok=True)
            (path / "blob").write_bytes(b"x" * 100_000)
    owners = dict.fromkeys(("active", "live", "busy", "leased"), place("workspace/"))
    for name, owner in {**owners, "gone": removed_workspace}.items():
        place(f"checks/run-{name}/owner").write_text(str(owner))
    lease = {"run": str(place("checks/run-leased").resolve()), "repository": "/r 2",
             "target": "code", "name": "w", "slot": 1}  # fmt: skip
    place("slots/code-slot1/tester.json").write_text(json.dumps(lease))
    for old in ("checks/run-recordless-old", "slots/code-slot2.failed-1",
                "X/org.chromium.Chromium.code_sign_clone/code_sign_clone.old"):  # fmt: skip
        os.utime(place(old), (OLD, OLD))


def _stand_ins(binaries: Path, root: Path) -> tuple[Path, Path]:
    """getconf names the Mac temp folder, docker logs its arguments and reads its endpoint."""
    fake_binary(binaries, "getconf", f"echo {root}/folders/T/")
    log, endpoint = root / "docker.log", root / "endpoint"
    endpoint.write_text("unix:///run/docker.sock")
    fake_binary(binaries, "docker", f"""{DOCKER_RECORD} >> {log}
case "$*" in
  "context inspect"*) cat {endpoint} ;;
  *"system df"*) echo '{{"Type":"Images","Reclaimable":"9GB"}}'
     echo '{{"Type":"Build Cache","Reclaimable":"1.5GB (100%)","Size":"2GB"}}' ;;
esac""")  # fmt: skip
    return log, endpoint


@pytest.fixture
def machine(tmp_path, monkeypatch):
    """Every leftover kind next to every decoy, with a Docker stand-in that logs its arguments."""
    state = tmp_path / "state/slopmeister"
    places = {"checks": state / "checks", "spine-tests": state / "spine-tests",
              "authenticator": state / "authenticator", "slots": tmp_path / "slots",
              "X": tmp_path / "folders/X", "workspace": tmp_path / "workspace"}  # fmt: skip

    def place(relative: str) -> Path:
        head, _, rest = relative.partition("/")
        return places[head] / rest

    _seed(place, tmp_path / "removed-workspace")
    log, endpoint = _stand_ins(tmp_path / "bin", tmp_path)
    monkeypatch.setenv("PATH", path_with(tmp_path / "bin"))
    monkeypatch.setenv("XDG_STATE_HOME", str(tmp_path / "state"))
    monkeypatch.setenv("SLOT_STATE_DIR", str(places["slots"]))
    monkeypatch.setenv("SLOPMEISTER_PLATFORM", "darwin")
    holders = [
        _live([sys.executable, "-c", HOLDER, str(place("checks/run-live/owner"))]),
        _live(["sh", "-c", "echo 1; exec sleep 60"], cwd=place("checks/run-busy/checkout")),
    ]
    try:
        yield place, log, endpoint
    finally:
        for process in holders:
            process.kill()
            process.wait()


def test_dry_run_lists_leftovers_with_sizes_and_apply_removes_only_them(machine, capsys):
    """Bug: agent leftovers filled the disk and nothing listed or removed them safely."""
    place, log, _ = machine
    assert clean.clean(apply=False) == 0
    listing = capsys.readouterr().out
    marked = [line for line in listing.splitlines() if line.startswith("remove")]
    assert len(marked) == len(REMOVED) + 1 and "Nothing removed. 8 leftover" in listing
    for relative in REMOVED:
        # A spine-test run is listed by its folder, its timing records stay inside.
        listed = place(relative).parent if relative.startswith("spine-tests") else place(relative)
        assert any(line.endswith(str(listed)) and " kB " in line for line in marked)
    assert any("1.5GB  Docker build cache  unix:///run/docker.sock" in line for line in marked)
    assert "(live owner)" in listing and "(a process uses it)" in listing
    assert "task slot:down -- '/r 2' code w --slot 1" in listing
    assert all(place(relative).exists() for relative in [*REMOVED, *KEPT])
    assert "prune" not in log.read_text()

    assert clean.clean(apply=True) == 0
    assert "Removed 8 leftover(s), 0 failed." in capsys.readouterr().out
    assert [relative for relative in REMOVED if place(relative).exists()] == []
    assert [relative for relative in KEPT if not place(relative).exists()] == []
    pruned = [line for line in log.read_text().splitlines() if "prune" in line]
    # BuildKit off keeps the prune on this Engine even when a remote buildx builder is selected.
    assert pruned == ["-H unix:///run/docker.sock builder prune --all --force BUILDKIT=0"]


def test_remote_docker_endpoint_is_never_pruned(machine, capsys):
    _, log, endpoint = machine
    endpoint.write_text("tcp://build.example:2376")
    assert clean.clean(apply=True) == 0
    assert "(remote Docker endpoint, not this machine)" in capsys.readouterr().out
    assert log.read_text().splitlines() == ["context inspect --format {{.Endpoints.docker.Host}}"]
