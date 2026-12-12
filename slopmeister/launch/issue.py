"""Issue lifecycle calls for a launch, with its issue lock held through delivery."""

from __future__ import annotations

from collections.abc import Callable
import os
from pathlib import Path
import subprocess

from slopmeister.claims import evidence, github, inventory, lifecycle, locks
from slopmeister.launch import arguments
from slopmeister.launch.model import Delivery, Launch, die


def _workspace(launch: Launch) -> Path:
    return Path(launch.repo or "") / ".worktrees" / launch.name


def associate(launch: Launch) -> None:
    workspace = _workspace(launch)
    if launch.repo is None or not (launch.redispatch or launch.abandon) or not workspace.is_dir():
        return
    path = evidence.receipt_path(workspace)
    saved = str(github.issue_number(evidence.read(path)["issue"])) if path.exists() else ""
    if launch.issue_id and saved and launch.issue_id != saved:
        raise die("explicit issue differs from saved worker association")
    launch.issue_id = launch.issue_id or saved


def claim(launch: Launch) -> None:
    """The open descriptor holds the OS lock until this launcher exits."""
    launch.claim_model = launch.model
    if not launch.issue_id:
        return
    workspace = _workspace(launch)
    try:
        allowed = evidence.eligible(launch.plot, workspace)
    except (ValueError, OSError, KeyError, TypeError) as error:
        raise die(f"issue permission inspection failed; preserve the worker: {error}") from error
    if not allowed:
        return
    launch.claim_managed = True
    assert launch.repo is not None
    ctx = github.context(launch.repo, launch.plot)
    number = github.issue_number(launch.issue_id)
    launch.claim_target = ctx.name
    launch.lock_fd = os.open(locks.lock_path(ctx, number), os.O_RDWR | os.O_NOFOLLOW)
    run = lifecycle.Run(ctx, None, None, number, False)
    with lifecycle.locked(run, workspace, launch.lock_fd):
        operation = lifecycle.Preflight(number, workspace, launch.redispatch)
        launch.claim_closed = not launch.abandon and lifecycle.preflight(ctx, operation)
    if not launch.model_set:
        launch.claim_model = arguments.claim_model(launch)


def require_managed_abandon(launch: Launch) -> None:
    if launch.abandon and launch.issue_id and not launch.claim_managed:
        raise die("abandon requires a saved issue in an eligible project")


def initialize(launch: Launch) -> None:
    if not launch.claim_managed:
        return
    assert launch.repo is not None
    ctx = github.context(launch.repo, launch.plot)
    number = github.issue_number(launch.issue_id)
    run = lifecycle.Run(ctx, None, None, number, False)
    with lifecycle.locked(run, launch.wt, launch.lock_fd):
        operation = lifecycle.Initialization(
            launch.wt, number, launch.kickoff_file, closed=launch.claim_closed
        )
        lifecycle.initialize(ctx, operation)


def abandon(launch: Launch, close: Callable[[Launch], None]) -> None:
    handoff = evidence.safe_path(launch.handoff).resolve()
    if not handoff.is_relative_to(launch.wt) or not handoff.read_text().strip():
        raise die("abandon requires a nonempty handoff inside the worker workspace")
    if not launch.claim_managed:
        close(launch)
        return
    run = lifecycle.resolve_for_lock(launch.wt)
    with lifecycle.locked(run, launch.wt, launch.lock_fd) as current:
        path, saved = current.receipt()
        if saved["phase"] == "released":
            print("already released")
            return
        # Every refusal comes before the stop, so a refused abandonment leaves the worker running.
        lifecycle.releasable(current.ctx, saved)
        lifecycle.verify_worker(saved, inventory.census(launch.wt))
        close(launch)
        lifecycle.release(current.ctx, path, saved)
    print("claim released")


def bind(launch: Launch, delivery: Delivery) -> None:
    if not launch.claim_managed:
        return
    try:
        run = lifecycle.resolve_for_lock(launch.wt)
        with lifecycle.locked(run, launch.wt, launch.lock_fd) as current:
            path, saved = current.receipt()
            saved["delivery"] = evidence.proof(
                launch.tool, delivery.session, delivery.pid, Path(delivery.evidence)
            )
            evidence.delivery_evidence(saved)
            evidence.save(path, saved)
    except (ValueError, OSError, KeyError, TypeError, subprocess.TimeoutExpired) as error:
        raise die(
            "worker delivered, claim unconfirmed; preserve the worker and inspect its evidence: "
            + str(error)
        ) from error


def confirm(launch: Launch) -> None:
    # A closed issue's own redispatch writes nothing to the tracker.
    if launch.claim_managed and not launch.claim_closed:
        run = lifecycle.resolve_for_lock(launch.wt)
        with lifecycle.locked(run, launch.wt, launch.lock_fd) as current:
            lifecycle.confirm(current.ctx, *current.receipt())
        print(f"issue claimed: {current.ctx.name}#{current.number}")
