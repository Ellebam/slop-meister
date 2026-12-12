"""Issue claim lifecycle actions."""

from collections.abc import Iterator
from contextlib import contextmanager
from dataclasses import dataclass
from pathlib import Path
import subprocess
import sys
from urllib.parse import quote

from slopmeister.claims import evidence, github, inventory, locks
from slopmeister.paths import main_checkout
from slopmeister.slots import down


@dataclass
class Run:
    ctx: github.Repository
    path: Path | None
    saved: dict | None
    number: int
    legacy: bool

    def receipt(self) -> tuple[Path, dict]:
        if self.path is None or self.saved is None:
            raise ValueError("no saved worker association")
        return self.path, self.saved


def resolve(
    workspace: Path,
    plot: str | None = None,
    number: int | None = None,
    *,
    unassociated: bool = False,
) -> Run:
    ctx, path, saved = evidence.workspace_record(workspace, plot, unassociated=unassociated)
    observed = number if saved is None else saved["issue"]
    if number is not None and number != observed:
        raise ValueError("explicit issue differs from saved worker association")
    return Run(ctx, path, saved, observed, saved is None)


@contextmanager
def locked(run: Run, workspace: Path, inherited: int | None = None) -> Iterator[Run]:
    if not evidence.eligible(run.ctx.plot, workspace):
        raise ValueError("existing shipping permission does not allow issue management")
    with locks.locked(run.ctx, run.number, inherited):
        if run.saved is not None:
            run = resolve(workspace, run.ctx.plot, run.number)
        yield run


@dataclass
class Initialization:
    workspace: Path
    number: int
    kickoff: Path
    delivery: dict | None = None
    closed: bool = False


@dataclass
class Preflight:
    number: int
    workspace: Path
    redispatch: bool


def other_owners(ctx: github.Repository, number: int, workspace: Path | str) -> list[dict]:
    return [
        value
        for value in evidence.receipts(ctx)
        if value["issue"] == number
        and value["phase"] in github.ACTIVE
        and value["workspace"] != str(workspace)
    ]


def confirm(ctx: github.Repository, path: Path, saved: dict) -> None:
    try:
        _confirm(ctx, path, saved)
    except (ValueError, OSError, subprocess.TimeoutExpired) as error:
        raise ValueError("worker delivered, claim unconfirmed: " + str(error)) from error


def _confirm(ctx: github.Repository, path: Path, saved: dict) -> None:
    if saved["phase"] not in ("pending", "claimed"):
        raise ValueError("claim recovery cannot restart this lifecycle")
    evidence.delivery_evidence(saved)
    if other_owners(ctx, saved["issue"], saved["workspace"]):
        raise ValueError("another preserved worker owns this issue")
    item = github.remote_issue(ctx, saved["issue"])
    if item["state"] != "open":
        raise ValueError("issue is closed")
    _add_claim(ctx, (path, saved), item)
    if github.CLAIM not in github.labels(github.remote_issue(ctx, saved["issue"])):
        raise ValueError("claim readback disagrees")
    saved.update(phase="claimed")
    evidence.save(path, saved)


def _add_claim(ctx: github.Repository, receipt: tuple[Path, dict], item: dict) -> None:
    path, saved = receipt
    if github.CLAIM in github.labels(item):
        if saved["phase"] != "claimed" and not saved.get("claim_attempted"):
            raise ValueError("claim appeared without this worker recording a claim attempt")
        return
    available = github.pages(ctx, "labels")
    if not any(value.get("name") == github.CLAIM for value in available):
        payload = {
            "name": github.CLAIM,
            "color": "1d76db",
            "description": "A delivered agent worker owns this issue",
        }
        github.request(ctx, github.Request("labels", "POST", payload))
    saved["claim_attempted"] = True
    evidence.save(path, saved)
    github.request(
        ctx, github.Request(f"issues/{saved['issue']}/labels", "POST", {"labels": [github.CLAIM]})
    )


def _refuse_unproven_label(saved: dict, item: dict) -> None:
    """A pending claim never read its label back, so on an open issue it can be another worker's."""
    if saved["phase"] != "pending" or github.CLAIM not in github.labels(item):
        return
    if item["state"] == "open" or not saved.get("claim_attempted"):
        raise ValueError("claim label not proven to be this worker's, run claims reconcile")


def close_issue(ctx: github.Repository, path: Path, saved: dict, reason: str = "completed") -> None:
    if saved["phase"] == "closed":
        return
    bound = "delivery" in saved
    if saved["phase"] not in github.ACTIVE or other_owners(ctx, saved["issue"], saved["workspace"]):
        raise ValueError("harvest requires this verified owning worker")
    if bound:
        evidence.delivery_evidence(saved)
    verify_worker(saved, inventory.census(saved["workspace"]))
    item = github.remote_issue(ctx, saved["issue"])
    if not bound and item["state"] != "closed":
        raise ValueError("unbound claim requires an already closed issue")
    _refuse_unproven_label(saved, item)
    if item["state"] != "closed":
        saved.update(phase="closing")
        evidence.save(path, saved)
        payload = {"state": "closed", "state_reason": reason.replace("-", "_")}
        github.request(ctx, github.Request(f"issues/{saved['issue']}", "PATCH", payload))
        if github.remote_issue(ctx, saved["issue"])["state"] != "closed":
            raise ValueError("issue close unconfirmed")
    remove_label(ctx, saved["issue"])
    saved.update(phase="closed")
    evidence.save(path, saved)


def remove_label(ctx: github.Repository, number: int) -> None:
    if github.CLAIM in github.labels(github.remote_issue(ctx, number)):
        endpoint = f"issues/{number}/labels/{quote(github.CLAIM, safe='')}"
        github.request(ctx, github.Request(endpoint, "DELETE"))
    if github.CLAIM in github.labels(github.remote_issue(ctx, number)):
        raise ValueError("claim release unconfirmed")


def releasable(ctx: github.Repository, saved: dict) -> None:
    if saved["phase"] not in ("claimed", "pending", "abandoning") or other_owners(
        ctx, saved["issue"], saved["workspace"]
    ):
        raise ValueError("release requires the exact owning workspace")
    item = github.remote_issue(ctx, saved["issue"])
    if item["state"] != "open":
        raise ValueError("release will not reopen a closed issue, run claims close")
    _refuse_unproven_label(saved, item)


def verify_worker(saved: dict, processes: list) -> None:
    """An unbound receipt proves no worker, so it refuses every occupant."""
    proof = saved.get("delivery", {})
    if any(
        process.pid != proof.get("pid") or process.signature != proof.get("pid_start")
        for process in processes
    ):
        raise ValueError("an unverified worker still occupies the workspace; claim preserved")


def release(ctx: github.Repository, path: Path, saved: dict) -> None:
    """Give an open issue back, from its own worker or once nobody is left in the workspace."""
    if saved["phase"] == "released":
        return
    releasable(ctx, saved)
    workspace = saved["workspace"]
    if inventory.census(workspace):
        caller = down.calling_worker(Path(workspace), f"the claim on issue {saved['issue']}")
        verify_worker(saved, [caller])
    # A pending claim passed with no label, so one that appears now belongs to another worker.
    if saved["phase"] != "pending":
        remove_label(ctx, saved["issue"])
    saved.update(phase="released")
    evidence.save(path, saved)


def initialize(ctx: github.Repository, operation: Initialization) -> None:
    workspace = operation.workspace
    path = evidence.receipt_path(workspace)
    previous = evidence.read(path) if path.exists() else {}
    if previous and previous.get("issue") != operation.number:
        raise ValueError("workspace already belongs to a different issue")
    state = evidence.read(path.with_name("state.json"))
    if state["ship_target"]["remote"] != ctx.remote or not evidence.eligible(ctx.plot, workspace):
        raise ValueError("prepared workspace does not allow this issue association")
    saved = _new_receipt(ctx, operation, previous)
    if operation.delivery is not None:
        saved["delivery"] = operation.delivery
        evidence.delivery_evidence(saved)
    evidence.save(path, saved, exclusive=operation.delivery is not None)


def _new_receipt(ctx: github.Repository, operation: Initialization, previous: dict) -> dict:
    history = previous.get("previous_deliveries", [])
    if previous.get("delivery"):
        history += [
            {"delivery": previous["delivery"], "kickoff_sha256": previous["kickoff_sha256"]}
        ]
    saved = {
        "version": 1,
        "repository": ctx.name,
        "issue": operation.number,
        "workspace": str(operation.workspace.resolve()),
        "plot": ctx.plot,
        "tasks": "github",
        "slopmeister": str(main_checkout()),
        "kickoff": str(operation.kickoff.resolve()),
        "kickoff_sha256": evidence.digest(operation.kickoff, kickoff=True),
        "previous_deliveries": history,
        "phase": "claimed" if previous.get("phase") == "claimed" else "pending",
    }
    if operation.closed:
        # The close still has to clean up what this claim wrote before the issue closed.
        saved |= {key: previous[key] for key in ("phase", "claim_attempted") if key in previous}
    return saved


def preflight(ctx: github.Repository, operation: Preflight) -> bool:
    """True only for a closed issue's own redispatch, which writes nothing to the tracker."""
    number, workspace = operation.number, operation.workspace
    if other_owners(ctx, number, workspace):
        raise ValueError("issue already has another preserved worker")
    item = github.remote_issue(ctx, number)
    saved = _saved(ctx, operation)
    if item["state"] != "open":
        # The worker of a closed issue may still finish its handoff, but no fresh launch may start.
        if saved is not None:
            return True
        raise ValueError("issue is closed")
    if _known_redispatch(saved, item):
        return False
    if not operation.redispatch and github.CLAIM in github.labels(item):
        raise ValueError("issue is already claimed")
    row = next(
        (value for value in inventory.backlog(ctx)["issues"] if value["number"] == number), None
    )
    if row is None:
        raise ValueError("issue missing from complete backlog")
    if row["category"] in ("unknown", "claimed") and not _own_pending(row, operation):
        raise ValueError("issue ownership is unknown; inspect before dispatch")
    if row["blocked"]:
        print("issue is blocked; proceeding with explicitly requested dispatch", file=sys.stderr)
    return False


def _saved(ctx: github.Repository, operation: Preflight) -> dict | None:
    """The redispatched worker's own receipt, which must name this issue."""
    workspace = operation.workspace
    if (
        not operation.redispatch
        or not workspace.exists()
        or not evidence.receipt_path(workspace).exists()
    ):
        return None
    _, _, saved = evidence.workspace_record(workspace, ctx.plot)
    if saved["issue"] != operation.number:
        raise ValueError("redispatch issue differs from its saved association")
    return saved


def _known_redispatch(saved: dict | None, item: dict) -> bool:
    if saved is None:
        return False
    if saved["phase"] == "claimed" and github.CLAIM in github.labels(item):
        return True
    if github.CLAIM in github.labels(item):
        raise ValueError("claim identity is unknown; inspect and reconcile before redispatch")
    return False


def _own_pending(row: dict, operation: Preflight) -> bool:
    return (
        operation.redispatch
        and row["category"] == "unknown"
        and row["reasons"] == ["local worker and GitHub claim disagree"]
    )
