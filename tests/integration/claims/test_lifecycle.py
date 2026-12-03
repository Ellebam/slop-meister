"""Claim lifecycle writes remain recoverable and idempotent."""

import json

import pytest

from slopmeister.claims import evidence, github, lifecycle
from slopmeister.slots import claimed
from tests.integration.claims.helpers import receipt, writes
from tests.support import trees


def test_legacy_recovery_never_overwrites_a_concurrent_association(monkeypatch, tmp_path):
    path = tmp_path / "issue.json"
    trees.write(tmp_path, "state.json", json.dumps({"ship_target": {"remote": "remote"}}))
    kickoff = trees.write(tmp_path, "kickoff.md", "Mode: spine\nWork.\n")
    monkeypatch.setattr(evidence, "receipt_path", lambda _: path)
    monkeypatch.setattr(evidence, "eligible", lambda *_: True)
    other = {"issue": 8, "phase": "pending"}
    monkeypatch.setattr(evidence, "delivery_evidence", lambda _: evidence.save(path, other))
    context = github.Repository(tmp_path, tmp_path, "owner/project", "remote", "slopmeister")
    with pytest.raises(FileExistsError):
        operation = lifecycle.Initialization(tmp_path, 7, kickoff, {"session": "native"})
        lifecycle.initialize(context, operation)
    assert evidence.read(path) == other


@pytest.fixture
def unbound(world):
    root, _, _, worker, launch, cli = world
    process, workspace = worker("slopmeister-7-work", "claude")
    launched = launch(workspace.name, "claude", "--issue-id", "7")
    assert launched.returncode == 0, launched.stderr
    path = receipt(workspace)
    saved = evidence.read(path)
    del saved["delivery"]
    del saved["claim_attempted"]
    evidence.save(path, saved)
    return root, process, workspace, cli


def test_close_releases_unbound_claim_only_after_worker_exits(unbound):
    root, process, workspace, cli = unbound
    remote = root / "remote.json"
    issue = json.loads(remote.read_text())
    issue["state"] = "closed"
    remote.write_text(json.dumps(issue))
    path = receipt(workspace)
    before, recorded = writes(root), path.read_bytes()
    refused = cli("close", "--workspace", workspace)
    assert refused.returncode == 1 and "worker still occupies" in refused.stderr
    assert writes(root) == before and path.read_bytes() == recorded

    process.terminate()
    process.wait(timeout=5)
    result = cli("close", "--workspace", workspace)
    assert result.returncode == 0, result.stderr
    assert result.stdout.strip() == "issue closed: owner/project#7"
    assert evidence.read(path)["phase"] == "closed" and not json.loads(remote.read_text())["labels"]
    assert [call["method"] for call in writes(root)[len(before) :]] == ["DELETE"]
    claimed.refuse(workspace, "slopmeister")


@pytest.mark.parametrize(
    ("state", "fields", "expected"),
    [
        ("open", {}, "already closed"),
        ("closed", {"delivery": {}}, "no bound delivery"),
        ("closed", {"phase": "pending"}, "without this worker recording a claim attempt"),
    ],
    ids=["open-issue", "malformed-delivery", "unattributed-label"],
)
def test_unbound_recovery_requires_closed_issue_and_absent_delivery(
    unbound, state, fields, expected
):
    root, process, workspace, cli = unbound
    process.terminate()
    process.wait(timeout=5)
    path = receipt(workspace)
    evidence.save(path, {**evidence.read(path), **fields})
    remote = root / "remote.json"
    issue = {**json.loads(remote.read_text()), "state": state}
    assert github.CLAIM in github.labels(issue)
    remote.write_text(json.dumps(issue))
    before, recorded = writes(root), path.read_bytes()

    result = cli("close", "--workspace", workspace)
    assert result.returncode == 1 and expected in result.stderr
    assert json.loads(remote.read_text()) == issue
    assert writes(root) == before and path.read_bytes() == recorded
