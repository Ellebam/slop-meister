"""Claim lifecycle writes remain recoverable and idempotent."""

from contextlib import contextmanager
import os

import pytest

from slopmeister.claims import cli, evidence, github, inventory, lifecycle, locks
from slopmeister.launch import issue
from slopmeister.launch.model import Launch, Stop


def test_claim_write_failure_preserves_pending_owner(service, monkeypatch):
    context, path, saved, remote, writes = service
    original = github.request

    def fail(ctx, call):
        if call.method != "GET":
            raise ValueError("write failed")
        return original(ctx, call)

    monkeypatch.setattr(github, "request", fail)
    with pytest.raises(ValueError, match="claim unconfirmed"):
        lifecycle.confirm(context, path, saved)
    row = inventory.classify(remote, inventory.Classification(owners=[evidence.read(path)]))
    assert row["category"] == "unknown" and not row["recommend"]
    assert path.exists()


def test_redispatch_owner_retains_claim_without_duplicate_transition(service):
    context, path, saved, remote, writes = service
    lifecycle.confirm(context, path, saved)
    assert len(writes) == 1
    lifecycle.confirm(context, path, evidence.read(path))
    assert len(writes) == 1


def test_harvest_closes_before_removing_claim_and_retries_idempotently(service):
    context, path, saved, remote, writes = service
    lifecycle.confirm(context, path, saved)
    lifecycle.close_issue(context, path, evidence.read(path))
    assert remote["state"] == "closed" and not remote["labels"]
    assert [value[0] for value in writes] == ["POST", "PATCH", "DELETE"]
    # Reopened and claimed by another worker since, a repeat must leave it alone.
    remote.update(state="open", labels=[{"name": github.CLAIM}])
    lifecycle.close_issue(context, path, evidence.read(path))
    assert [value[0] for value in writes] == ["POST", "PATCH", "DELETE"]


def test_pending_release_leaves_a_label_that_appears_after_its_check(service, monkeypatch):
    """Bug: the release deleted the claim another worker wrote between its two reads."""
    context, path, saved, remote, writes = service
    original = github.request

    def claimed_after_read(ctx, call):
        answer = original(ctx, call)
        remote["labels"] = [{"name": github.CLAIM}]
        return answer

    monkeypatch.setattr(github, "request", claimed_after_read)
    lifecycle.release(context, path, saved)
    assert not writes and evidence.read(path)["phase"] == "released"


def test_harvest_failure_keeps_claim_and_recovery_evidence(service, monkeypatch):
    context, path, saved, remote, writes = service
    lifecycle.confirm(context, path, saved)
    original = github.request

    def fail(ctx, call):
        if call.method == "PATCH":
            raise ValueError("close failed")
        return original(ctx, call)

    monkeypatch.setattr(github, "request", fail)
    with pytest.raises(ValueError):
        lifecycle.close_issue(context, path, evidence.read(path))
    assert remote["state"] == "open" and remote["labels"]
    assert evidence.read(path)["phase"] == "closing"


def test_an_unapplied_close_keeps_the_claim_label(service, monkeypatch):
    """Bug: GitHub accepts the close without applying it, and the open issue loses its claim."""
    context, path, saved, remote, writes = service
    lifecycle.confirm(context, path, saved)
    original = github.request
    monkeypatch.setattr(
        github, "request", lambda ctx, call: call.method != "PATCH" and original(ctx, call)
    )
    with pytest.raises(ValueError, match="issue close unconfirmed"):
        lifecycle.close_issue(context, path, evidence.read(path))
    assert remote["state"] == "open" and remote["labels"]


def test_applied_claim_with_lost_response_recovers_without_duplicate_write(service, monkeypatch):
    context, path, saved, remote, writes = service
    original = github.request

    def lost(ctx, call):
        result = original(ctx, call)
        if call.method == "POST":
            raise ValueError("response lost after apply")
        return result

    monkeypatch.setattr(github, "request", lost)
    with pytest.raises(ValueError, match="claim unconfirmed"):
        lifecycle.confirm(context, path, saved)
    values = inventory.Classification(owners=[evidence.read(path)])
    assert inventory.classify(remote, values)["category"] == "unknown"
    monkeypatch.setattr(github, "request", original)
    lifecycle.confirm(context, path, evidence.read(path))
    assert len(writes) == 1 and evidence.read(path)["phase"] == "claimed"


@pytest.mark.parametrize("phase", ["released", "closed", "abandoning", "closing"])
def test_reconcile_cannot_restart_a_finished_lifecycle(service, phase):
    context, path, saved, remote, writes = service
    saved["phase"] = phase
    with pytest.raises(ValueError, match="claim unconfirmed"):
        lifecycle.confirm(context, path, saved)
    assert not writes


def test_handoff_parent_traversal_cannot_select_outside_recovery_file(tmp_path):
    launch = Launch("example-app", "example-app-work", str(tmp_path))
    launch.wt = tmp_path / "worker"
    launch.wt.mkdir()
    handoff = tmp_path / "outside.md"
    handoff.write_text("Outside the workspace.\n")
    launch.handoff = str(launch.wt / "../outside.md")
    with pytest.raises(Stop):
        issue.abandon(launch, lambda _: pytest.fail("worker stopped"))
    assert handoff.exists()


def test_lifecycle_rereads_receipt_after_acquiring_issue_lock(service, monkeypatch):
    context, path, saved, remote, writes = service

    @contextmanager
    def acquire(ctx, number, inherited):
        finished = evidence.read(path)
        finished["phase"] = "closed"
        evidence.save(path, finished)
        yield

    monkeypatch.setattr(evidence, "receipt_path", lambda workspace: path)
    monkeypatch.setattr(
        evidence, "workspace_record", lambda *args, **kwargs: (context, path, evidence.read(path))
    )
    monkeypatch.setattr(evidence, "_eligible_with", lambda *args: True)
    monkeypatch.setattr(inventory, "census", lambda *args: [])
    monkeypatch.setattr(locks, "locked", acquire)
    assert cli.main(["reconcile", "--workspace", str(path.parent)]) == 1
    assert not writes


@pytest.mark.parametrize(
    "reason, sent", [("completed", "completed"), ("not-planned", "not_planned")]
)
def test_close_reason_reaches_github_and_releases_the_claim(service, reason, sent):
    """Bug: a dropped task is recorded as completed, or the reason changes a normal close."""
    context, path, saved, remote, writes = service
    lifecycle.confirm(context, path, saved)
    lifecycle.close_issue(context, path, evidence.read(path), reason)
    assert writes[1][2] == {"state": "closed", "state_reason": sent}
    assert remote["state"] == "closed" and not remote["labels"]


def test_not_planned_close_still_requires_the_owning_worker(service, monkeypatch):
    """Bug: the not-planned reason skips the ownership check and closes another worker's issue."""
    context, path, saved, remote, writes = service
    lifecycle.confirm(context, path, saved)
    monkeypatch.setattr(lifecycle, "other_owners", lambda *args: [{"issue": 7}])
    with pytest.raises(ValueError, match="verified owning worker"):
        lifecycle.close_issue(context, path, evidence.read(path), "not-planned")
    assert remote["state"] == "open" and remote["labels"]


def _closed_issue(service, monkeypatch, number):
    """The issue is closed and the worker's receipt names `number`."""
    context, path, saved, remote, _ = service
    remote["state"] = "closed"
    (context.root / ".worktrees" / "worker").mkdir(parents=True)
    record = (context, path, saved | {"issue": number, "phase": "claimed"})
    monkeypatch.setattr(github, "context", lambda *args: context)
    monkeypatch.setattr(evidence, "_eligible_with", lambda *args: True)
    monkeypatch.setattr(evidence, "receipt_path", lambda workspace: path)
    monkeypatch.setattr(evidence, "workspace_record", lambda *args: record)


@pytest.mark.parametrize(
    "case",
    [(True, 7, None), (False, 7, "issue is closed"), (True, 8, "redispatch issue differs")],
)
def test_only_a_closed_issue_s_own_redispatch_launches_and_writes_nothing(
    service, monkeypatch, tmp_path, case
):
    """A redispatch on its own closed issue passes, a fresh launch still refuses."""
    redispatch, number, refusal = case
    _closed_issue(service, monkeypatch, number)
    launch = Launch(
        "slopmeister", "worker", str(tmp_path), repo=tmp_path, issue_id="7", model_set=True
    )
    launch.redispatch = redispatch
    try:
        if refusal:
            with pytest.raises(ValueError, match=refusal):
                issue.claim(launch)
        else:
            issue.claim(launch)
            issue.confirm(launch)
            assert launch.claim_managed and launch.claim_closed
    finally:
        if launch.lock_fd is not None:
            os.close(launch.lock_fd)
    assert service[4] == [] and service[3]["state"] == "closed"


def test_preflight_checks_single_issue_without_scanning_open_backlog(
    service, monkeypatch, tmp_path
):
    """Single-issue preflight must not fetch the whole repository's open issues."""
    context, _, _, remote, _ = service
    endpoints = []

    def request(ctx, call):
        endpoints.append(call.endpoint)
        if call.endpoint.startswith("issues/7/dependencies/blocked_by"):
            return []
        if call.endpoint == "issues/7":
            return dict(remote)
        raise AssertionError(f"unexpected endpoint: {call.endpoint}")

    monkeypatch.setattr(github, "request", request)
    monkeypatch.setattr(evidence, "receipts", lambda ctx: [])
    assert lifecycle.preflight(context, lifecycle.Preflight(7, tmp_path / "wt", False)) is False
    assert not any(ep.startswith("issues?state=open") for ep in endpoints)
    assert any(ep == "issues/7" for ep in endpoints)
    assert any(ep.startswith("issues/7/dependencies/blocked_by") for ep in endpoints)


@pytest.mark.parametrize(
    "case",
    [
        ([{"name": "blocked"}], []),
        ([], [{"state": "open", "html_url": "https://github.com/owner/project/issues/1"}]),
    ],
    ids=["blocked-label", "open-blocked-by"],
)
def test_preflight_warns_on_blocked_issue_and_proceeds(
    service, monkeypatch, tmp_path, capsys, case
):
    labels, deps = case
    context, _, _, remote, _ = service
    remote["labels"] = labels

    def request(ctx, call):
        if call.endpoint.startswith("issues/7/dependencies/blocked_by"):
            return deps
        return dict(remote)

    monkeypatch.setattr(github, "request", request)
    monkeypatch.setattr(evidence, "receipts", lambda ctx: [])
    assert lifecycle.preflight(context, lifecycle.Preflight(7, tmp_path / "wt", False)) is False
    assert "issue is blocked; proceeding" in capsys.readouterr().err


@pytest.mark.parametrize(
    "setup, match",
    [
        ("dep-fail", "issue ownership is unknown"),
        ("dep-invalid", "issue ownership is unknown"),
        ("receipt-unreadable", "receipt corrupt"),
        ("other-owner", "another preserved worker"),
        ("already-claimed", "already claimed"),
        ("local-disagree", "issue ownership is unknown"),
    ],
)
def test_preflight_refuses_every_unsafe_backlog_condition(
    service, monkeypatch, tmp_path, setup, match
):
    context, _, saved, remote, _ = service

    def request(ctx, call):
        if call.endpoint.startswith("issues/7/dependencies/blocked_by"):
            if setup == "dep-fail":
                raise ValueError("dependency API error")
            if setup == "dep-invalid":
                return [{"state": "weird"}]
            return []
        if setup == "already-claimed":
            return {**remote, "labels": [{"name": github.CLAIM}]}
        return dict(remote)

    monkeypatch.setattr(github, "request", request)
    if setup == "receipt-unreadable":
        monkeypatch.setattr(
            lifecycle,
            "other_owners",
            lambda *args: (_ for _ in ()).throw(ValueError("receipt corrupt")),
        )
    elif setup == "other-owner":
        monkeypatch.setattr(lifecycle, "other_owners", lambda *args: [{"issue": 7}])
    elif setup == "local-disagree":
        monkeypatch.setattr(
            evidence, "receipts", lambda ctx: [{**saved, "phase": "pending", "delivery": None}]
        )
    else:
        monkeypatch.setattr(evidence, "receipts", lambda ctx: [])
    with pytest.raises(ValueError, match=match):
        lifecycle.preflight(context, lifecycle.Preflight(7, tmp_path / "wt", False))


def test_backlog_parallel_dependencies_preserve_order_and_isolate_failures(service, monkeypatch):
    context, _, _, _, _ = service
    issues = [
        {"number": 2, "state": "open", "title": "Two", "labels": []},
        {"number": 1, "state": "open", "title": "One", "labels": [{"name": "priority:high"}]},
        {"number": 3, "state": "open", "title": "Three", "labels": []},
    ]

    def request(ctx, call):
        if call.endpoint.startswith("issues?state=open"):
            return list(issues)
        if call.endpoint.startswith("issues/2/dependencies/blocked_by"):
            raise ValueError("transient error on 2")
        if call.endpoint.startswith("issues/3/dependencies/blocked_by"):
            return [{"state": "open", "html_url": "https://github.com/owner/project/issues/9"}]
        return []

    monkeypatch.setattr(github, "request", request)
    monkeypatch.setattr(inventory, "_workspace_inventory", lambda ctx: ([], []))
    result = inventory.backlog(context)
    assert [row["number"] for row in result["issues"]] == [1, 2, 3]
    by_num = {row["number"]: row for row in result["issues"]}
    assert by_num[1]["category"] == "available"
    assert by_num[2]["category"] == "unknown"
    assert by_num[3]["category"] == "blocked"
    assert result["recommend"] == [1]


def test_confirm_skips_readback_when_post_returns_claim_and_falls_back_when_empty(
    service, monkeypatch
):
    context, path, saved, remote, writes = service
    reads = []
    original = github.request

    def track(ctx, call):
        if call.method == "GET":
            reads.append(call.endpoint)
        res = original(ctx, call)
        if call.method == "POST" and call.endpoint == "issues/7/labels":
            return [{"name": github.CLAIM}]
        return res

    monkeypatch.setattr(github, "request", track)
    lifecycle.confirm(context, path, saved)
    assert reads.count("issues/7") == 1

    # Fallback: if POST returns None, confirm reads back remote_issue to verify.
    reads.clear()
    remote["labels"] = []
    saved["phase"] = "pending"
    saved.pop("claim_attempted", None)
    evidence.save(path, saved)

    def empty_post(ctx, call):
        if call.method == "GET":
            reads.append(call.endpoint)
        res = original(ctx, call)
        if call.method == "POST" and call.endpoint == "issues/7/labels":
            return None
        return res

    monkeypatch.setattr(github, "request", empty_post)
    lifecycle.confirm(context, path, saved)
    assert reads.count("issues/7") == 2
