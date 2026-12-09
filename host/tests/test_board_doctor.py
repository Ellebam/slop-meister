"""The board doctor runs the installed entry only after its bytes match the reviewed revision."""

import subprocess
import sys

import jinja2
import pytest
import yaml

from host.tests.test_deploy import BOARD_PAYLOADS, PAYLOADS, ROOT
from host.tests.test_deploy import deployment as deployment
from host.tests.test_grove_doctor import executable, snapshot
from tests.support.repos import git

ENTRY = "host/ansible/roles/decision_board/templates/decision-board.j2"
TASKS = yaml.safe_load(ROOT.joinpath("taskfiles/host.yml").read_text())
MEMBERS = TASKS["vars"]["BOARD_ARCHIVE_PATHS"].split()
# The stand-in board records each call beside the snapshot and answers as the test orders.
BOARD = """import os, sys
from pathlib import Path


def main(argv):
    with (Path(__file__).resolve().parents[4] / "board-calls").open("a") as record:
        record.write(" ".join(argv) + " " + sys.stdin.readline())
    print(os.environ.get("BOARD_REPLY", '{"pending": []}'))
    return int(os.environ.get("BOARD_EXIT", "0"))
"""
LEAF = "slopmeister/session/decision_board/web.py"
pytestmark = pytest.mark.xdist_group("board-doctor")


@pytest.fixture
def doctor(deployment, tmp_path, monkeypatch):
    repo = deployment[0]
    assert set(MEMBERS) <= {*PAYLOADS, *BOARD_PAYLOADS}, "the fixture lacks a board member"
    for name in MEMBERS:
        text = BOARD if name.endswith("/decision_board/cli.py") else "# synthetic\n"
        (repo / name).write_text(text)
    (repo / ENTRY).parent.mkdir(parents=True)
    (repo / ENTRY).write_bytes((ROOT / ENTRY).read_bytes())
    git(repo, "add", ".")
    git(repo, "commit", "-qm", "Review the board runtime")
    revision = git(repo, "rev-parse", "HEAD").strip()
    world = tmp_path / "custom board root"
    installed = snapshot(repo, revision, world, MEMBERS)
    entry = tmp_path / "decision-board"
    entry.write_text(
        jinja2.Template((ROOT / ENTRY).read_text()).render(
            decision_board_python=sys.executable,
            decision_board_root=str(world),
            decision_board_archive_sha256=installed.name,
        )
        + "\n"
    )
    entry.chmod(0o755)
    binary = tmp_path / "bin"
    executable(binary / "uname", 'printf "%s\\n" "${DOCTOR_OS:-Linux}"\n')
    executable(
        binary / "systemctl",
        'case "$1" in\n show) printf "%s\\n" "${DOCTOR_LOAD:-loaded}";;\n'
        ' is-active) [ "$3" != "${DOCTOR_INACTIVE:-}" ];;\n *) exit 99;;\nesac\n',
    )
    for key in ("BOARD_ENTRY", "HOST_REVISION", "BOARD_REPLY", "BOARD_EXIT"):
        monkeypatch.delenv(key, raising=False)
    return dict(repo=repo, revision=revision, installed=installed, entry=entry, calls=world)


def inspect(world):
    return subprocess.run(
        [
            "task",
            "host:board:doctor",
            f"HOST_REVISION={world['revision']}",
            f"BOARD_ENTRY={world['entry']}",
            f"BOARD_PYTHON={sys.executable}",
        ],
        cwd=world["repo"],
        capture_output=True,
        text=True,
        timeout=20,
    )


def calls(world):
    record = world["calls"] / "board-calls"
    return record.read_text() if record.exists() else ""


def assert_cleaned(world):
    assert not list((world["repo"] / "host/.scratch").glob("board-doctor.*"))


def test_reviewed_snapshot_and_an_answering_agent_socket_pass(doctor):
    result = inspect(doctor)
    assert result.returncode == 0, result.stdout + result.stderr
    assert f"snapshot {doctor['installed'].name} matches HOST_REVISION" in result.stdout
    assert calls(doctor) == 'request {"op": "pending"}\n'
    assert_cleaned(doctor)


def altered(root, entry):
    (root / LEAF).write_text("PRIVATE_CONTENT_SENTINEL")


def missing(root, entry):
    (root / LEAF).unlink()


def extra(root, entry):
    (root / "json.py").write_text("PRIVATE_CONTENT_SENTINEL")


def linked(root, entry):
    outside = root.parent / "outside"
    outside.write_text("PRIVATE_CONTENT_SENTINEL")
    (root / LEAF).unlink()
    (root / LEAF).symlink_to(outside)


def entry_digest(root, entry):
    renamed = root.with_name("0" * 64)
    root.rename(renamed)
    entry.write_text(entry.read_text().replace(str(root), str(renamed)))


def entry_code(root, entry):
    entry.write_text(entry.read_text().replace("import main", "import main as main"))


def no_entry(root, entry):
    entry.unlink()


def entry_interpreter(root, entry):
    """Another program on the interpreter line would run in place of the reviewed bytes."""
    other = entry.with_name("other-python")
    executable(other, f'echo ran >> "{root.parent}/board-calls"\nexec "{sys.executable}" "$@"\n')
    entry.write_text(entry.read_text().replace(f"#!{sys.executable}\n", f"#!{other}\n"))


@pytest.mark.parametrize(
    "damage",
    [altered, missing, extra, linked, entry_digest, entry_code, no_entry, entry_interpreter],
)
def test_drift_is_reported_and_the_drifted_runtime_never_runs(doctor, damage):
    """Bytes changed under the digest-named directory would run as the asking agent's doctor."""
    damage(doctor["installed"], doctor["entry"])
    result = inspect(doctor)
    assert result.returncode != 0 and "board:doctor: FAIL" in result.stderr, result.stdout
    assert "PRIVATE_CONTENT_SENTINEL" not in result.stdout + result.stderr
    assert calls(doctor) == "", "a drifted runtime was executed by its own doctor"
    assert_cleaned(doctor)


@pytest.mark.parametrize(
    "name,value,reason",
    [
        ("DOCTOR_OS", "Darwin", "prerequisite: run on the decision board Linux host"),
        ("DOCTOR_LOAD", "not-found", "prerequisite: decision-board.service is not installed"),
        ("DOCTOR_INACTIVE", "decision-board.service", "decision-board.service is inactive"),
        (
            "DOCTOR_INACTIVE",
            "decision-board-notify.service",
            "decision-board-notify.service is inactive",
        ),
        ("BOARD_EXIT", "1", "the agent socket did not answer"),
        ("BOARD_REPLY", '{"error": "refused"}', "the agent socket did not answer"),
    ],
)
def test_missing_prerequisites_and_a_silent_socket_are_failures(
    doctor, monkeypatch, name, value, reason
):
    monkeypatch.setenv(name, value)
    result = inspect(doctor)
    assert result.returncode != 0 and reason in result.stderr, result.stdout + result.stderr
    assert_cleaned(doctor)
