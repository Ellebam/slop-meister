"""One release path gives an open issue back, for its own worker and for the bot after it."""

from contextlib import redirect_stderr
import io
import json
import os
import subprocess

import pytest

from slopmeister.claims import evidence, inventory, lifecycle
from slopmeister.cli import main
from slopmeister.threads import occupants
from tests.integration.claims.helpers import edit, receipt, writes

NAME = "slopmeister-7-work"


@pytest.fixture
def claimed(world, monkeypatch):
    root, _, env, worker, launch, _ = world
    process, workspace = worker(NAME, "claude")
    assert launch(NAME, "claude", "--issue-id", "7").returncode == 0
    for key, value in env.items():
        if os.environ.get(key) != value:
            monkeypatch.setenv(key, value)

    def invoke(action="release"):
        args = ["claims", action, "--workspace", str(workspace)]
        with redirect_stderr(io.StringIO()) as errors:
            code = main(args)
        return subprocess.CompletedProcess(args, code, stderr=errors.getvalue())

    return root, process, workspace, invoke


def _call_from(monkeypatch, process):
    """The command runs below this worker, as its own shell does."""
    monkeypatch.setattr(occupants, "parents", lambda: {os.getpid(): process.pid, process.pid: 1})


def _refused(result, root, workspace, before):
    assert result.returncode == 1
    assert (writes(root), receipt(workspace).read_bytes()) == before
    return result.stderr


def _state(root, workspace):
    return writes(root), receipt(workspace).read_bytes()


@pytest.mark.parametrize("caller", ["worker", "bot-after-stop"])
def test_release_returns_the_open_issue_and_repeats_clean(claimed, monkeypatch, caller):
    root, process, workspace, run = claimed
    if caller == "worker":
        _call_from(monkeypatch, process)
    else:
        process.terminate()
        process.wait(timeout=5)
    result = run()
    assert result.returncode == 0, result.stderr
    remote = json.loads((root / "remote.json").read_text())
    assert remote["state"] == "open" and not remote["labels"]
    assert evidence.read(receipt(workspace))["phase"] == "released"
    assert caller == "bot-after-stop" or process.poll() is None
    done = _state(root, workspace)
    assert run().returncode == 0 and _state(root, workspace) == done


@pytest.mark.parametrize(
    "case", ["foreign-caller", "replaced-worker", "unbound", "other-workspace", "unreadable"]
)
def test_release_refuses_while_another_worker_may_be_alive(claimed, monkeypatch, case):
    """Bug: a claim returns to the backlog while its worker still edits the workspace."""
    root, process, workspace, run = claimed
    if case == "replaced-worker":
        _call_from(monkeypatch, process)
        delivery = evidence.read(receipt(workspace))["delivery"]
        edit(receipt(workspace), delivery={**delivery, "pid_start": "wrong"})
    if case == "unbound":
        _call_from(monkeypatch, process)
        _unbind(workspace)
    if case == "other-workspace":
        _call_from(monkeypatch, process)
        monkeypatch.setattr(lifecycle, "other_owners", lambda *args: [{"issue": 7}])
    if case == "unreadable":

        def census(*args):
            raise occupants.CensusError("cannot inspect processes")

        monkeypatch.setattr(inventory.occupants, "census", census)
    _refused(run(), root, workspace, _state(root, workspace))


def _unbind(workspace):
    saved = evidence.read(receipt(workspace))
    del saved["delivery"]
    evidence.save(receipt(workspace), saved)


def test_an_unbound_claim_is_released_once_the_workspace_is_empty(claimed):
    """Bug: after a failed delivery no worker is proven, and the claim could never end."""
    root, process, workspace, run = claimed
    _unbind(workspace)
    process.terminate()
    process.wait(timeout=5)
    assert run().returncode == 0
    assert evidence.read(receipt(workspace))["phase"] == "released"


def test_close_refuses_a_replacement_worker_until_it_stops(claimed):
    """Bug: a worker the claim never named closed the issue from the same workspace."""
    root, process, workspace, run = claimed
    delivery = evidence.read(receipt(workspace))["delivery"]
    edit(receipt(workspace), delivery={**delivery, "pid_start": "wrong"})
    refusal = _refused(run("close"), root, workspace, _state(root, workspace))
    assert "unverified worker still occupies" in refusal
    process.terminate()
    process.wait(timeout=5)
    assert run("close").returncode == 0
    assert evidence.read(receipt(workspace))["phase"] == "closed"


@pytest.mark.parametrize("action", ["close", "release"])
def test_a_pending_claim_ends_for_its_own_worker(claimed, monkeypatch, action):
    """Bug: a claim whose label write failed could be neither closed nor given back."""
    root, process, workspace, run = claimed
    _call_from(monkeypatch, process)
    edit(receipt(workspace), phase="pending")
    edit(root / "remote.json", labels=[])
    result = run(action)
    assert result.returncode == 0, result.stderr
    saved = evidence.read(receipt(workspace))["phase"]
    assert saved == {"close": "closed", "release": "released"}[action]


@pytest.mark.parametrize("action", ["close", "release"])
def test_a_pending_claim_never_removes_an_unproven_label(claimed, monkeypatch, action):
    """Bug: after a failed label write, the label on the issue can be another worker's claim."""
    root, process, workspace, run = claimed
    _call_from(monkeypatch, process)
    edit(receipt(workspace), phase="pending")
    refusal = _refused(run(action), root, workspace, _state(root, workspace))
    assert "claims reconcile" in refusal


@pytest.mark.parametrize("fields", [{"state": "closed"}, {}], ids=["closed-issue", "closed-claim"])
def test_release_never_reopens_finished_work(claimed, monkeypatch, fields):
    root, process, workspace, run = claimed
    _call_from(monkeypatch, process)
    if fields:
        edit(root / "remote.json", **fields)
    else:
        edit(receipt(workspace), phase="closed")
    _refused(run(), root, workspace, _state(root, workspace))


def test_release_finishes_an_interrupted_abandonment(claimed):
    """Receipts written before this release path can still hold the abandoning phase."""
    root, process, workspace, run = claimed
    process.terminate()
    process.wait(timeout=5)
    edit(receipt(workspace), phase="abandoning", handoff={"path": "gone", "sha256": "old"})
    assert run().returncode == 0
    assert evidence.read(receipt(workspace))["phase"] == "released"
    assert not json.loads((root / "remote.json").read_text())["labels"]
