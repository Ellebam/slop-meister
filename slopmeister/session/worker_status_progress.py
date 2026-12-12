"""Observe the active roster and schedule a manager bot's stall wakes."""

from collections import defaultdict
from dataclasses import dataclass

from slopmeister.session import context_meter
from slopmeister.session import worker_status_read as status
from slopmeister.session.worker_status_activity import HOST_OWNER

MINUTE = 60_000
INTERVAL = 2 * MINUTE
ESCALATE = 15 * MINUTE
STALL = 15 * MINUTE
NOTICES = 2
UNCOUNTED = 3 * INTERVAL


@dataclass(frozen=True)
class Worker:
    host: str
    workspace: str
    session: str
    nudged: int
    since: int

    @property
    def key(self) -> tuple[str, str, str]:
        return self.host, self.workspace, self.session


@dataclass
class Progress:
    latest: int = 0
    work: int = 0
    response: str | None = None
    notices: int = 0
    last_notice: int = 0
    # None until the first sample, so a first registration still counts old evidence.
    eligible: bool | None = None
    restart: int = 0
    # A verified wait or roster removal ends a stall. A failed or unclear read only pauses it.
    resumed: int = 0
    unread: bool = False
    quiet: int = 0
    # The roster's membership start, so a rejoin between two samples starts a fresh stall.
    since: int = 0
    # The read set of changes without a time: removed and executable files, the staged index and
    # the file names a rename changes. A change is work, dated when this watcher sees it.
    removed: str | None = None
    # The ended turn in the batch being sent, and the last one an owner was offered.
    turn: tuple[str, int] | None = None
    offered: tuple[str, int] | None = None
    # The owner was told that this session is past the compaction limit.
    limited: bool = False
    # Since when a working session has no count, 0 with one, and -1 once the owner was told.
    uncounted: int = 0

    def record_notice(self, now: int, action: str) -> None:
        # An escalation is the stall's last wake, also the first one of a re-armed watcher.
        self.notices = NOTICES if action == "escalate" else self.notices + 1
        self.last_notice = now

    def due(self, worker: Worker, row: dict | None) -> tuple[int, str] | None:
        """None means no stall can come due: the worker is not known to be working. A bot learns
        of waits, ended turns and identities through its workers' own mail."""
        state = row and row.get("state")
        if row is None or state == "unknown" or state == "working" and row.get("wait") == "unknown":
            # An unverified worker is not known to be working, so its window restarts on return.
            self.unread = self.unread or bool(self.eligible)
            self.eligible = False
            return None
        removed = row.get("removed")
        moved = status.now_ms() if self.removed and removed and removed != self.removed else 0
        self.removed = removed or self.removed
        self.work = max(self.work, row["workAt"] or 0, moved)
        response = row["response"]
        completed = row["responseAt"] if response and response != self.response else None
        if completed:
            self.response = response
        self.latest = max(
            self.latest, row["notesAt"] or 0, row["workAt"] or 0, completed or 0, moved
        )
        # A worker without an Orca agent has no state or wait to read, so its activity decides.
        working = row.get("state") == status.ORPHAN or (
            row.get("state") == "working" and row.get("wait") is None
        )
        if working and self.eligible is False:
            self.restart = status.now_ms()
            self.resumed = self.resumed if self.unread else self.restart
        self.unread = False
        self.eligible = working
        return self.stall(worker) if working else None

    def nudged(self, worker: Worker) -> int:
        """A nudge from before a verified resumption belongs to the stall that resumption ended."""
        return worker.nudged if worker.nudged > self.resumed else 0

    def stall(self, worker: Worker) -> tuple[int, str]:
        if nudged := self.nudged(worker):
            return (
                (max(self.work, self.restart) + STALL, "nudge")
                if self.work > nudged
                else (max(nudged + ESCALATE, self.restart + STALL), "escalate")
            )
        return (max(self.latest or worker.since, self.restart) + STALL, "nudge")

    def new_stall(self, worker: Worker) -> bool:
        """Two wakes cover one stall, through its nudge and escalation. After a nudge, also one the
        roster does not show yet, a notes write or a reply alone starts no new stall."""
        nudged = self.nudged(worker) or self.notices
        quiet = max(self.work, self.resumed, 0 if nudged else self.latest)
        if quiet <= self.quiet:
            return False
        self.quiet = quiet
        return True

    def next_notice(self, worker: Worker, row: dict | None) -> tuple[int, str] | None:
        found = self.due(worker, row)
        if found is None:
            return None
        deadline, action = found
        if self.new_stall(worker):
            self.notices = 0
        if self.notices >= NOTICES:
            return None
        if self.notices:
            # The second wake is the last, so it escalates, also before the roster shows the
            # nudge. Until the roster shows it, the delivered nudge and a restarted window set the
            # deadline, so a notes write cannot postpone the escalation.
            shown = deadline if self.nudged(worker) else self.restart + STALL
            deadline, action = max(shown, self.last_notice + ESCALATE), "escalate"
        return deadline, action


def read_workers(binary: str, workers: list[Worker]) -> dict[tuple[str, str, str], dict | None]:
    hosts: dict[str, set[str]] = defaultdict(set)
    for worker in workers:
        hosts[worker.host].add(worker.workspace)
    available = {}
    for host, paths in hosts.items():
        try:
            rows, _ = status.observe(binary, host, paths)
        except status.ReadError:
            continue
        matches: dict[str, list[dict]] = defaultdict(list)
        for row in rows:
            if row["live"] or row["state"] == status.ORPHAN:
                matches[row["workspace"]].append(row)
        for worker in (item for item in workers if item.host == host):
            candidates = matches[worker.workspace]
            row = candidates[0] if len(candidates) == 1 else None
            # A member armed without an ID matches only a worker Orca lists no agent for.
            exact = row and row["orcaSessionId"] == worker.session
            orphan = row and row["state"] == status.ORPHAN
            available[worker.key] = row if exact and orphan == (not worker.session) else None
    return available


def ended_turn(row: dict | None, observed: Progress) -> tuple[str, int] | None:
    """A turn ended with no wait and not yet offered, the only time an owner may redispatch."""
    if not row or row["state"] != "done" or row["wait"] is not None or not row["responseAt"]:
        return None
    turn = row["orcaSessionId"], row["responseAt"]
    return None if turn == observed.offered else turn


def compaction_review(row: dict, observed: Progress) -> str | None:
    """The one compaction item this worker is due. A worker past the limit is told once for its
    session, because its running turn is never ended and `host:local` restarts its own workers.
    Any other owner restarts the worker itself, so it also gets each ended turn."""
    working = row["state"] == "working" and row["wait"] is None
    count = status.compactions(row) if row["wait"] is None else None
    if count is not None or not working:
        observed.uncounted = min(observed.uncounted, 0) if count is None else 0
    elif not observed.uncounted:
        observed.uncounted = status.now_ms()
    if count is None:
        # A single failed read is no news, so only a lasting gap is.
        lasting = 0 < observed.uncounted <= status.now_ms() - UNCOUNTED
        return "count-unknown" if lasting else None
    if count < context_meter.COMPACTIONS:
        return None
    ended = ended_turn(row, observed)
    if ended and row["owner"] != HOST_OWNER:
        observed.turn = ended
        return "redispatch"
    return "over-limit" if (working or ended) and not observed.limited else None


def register(worker: Worker, progress: dict) -> Progress:
    """A return starts a fresh stall, but the same session was already told of its count."""
    observed = progress.get(worker.key)
    if observed is None or observed.since != worker.since:
        fresh = Progress(since=worker.since)
        if observed:
            fresh.limited, fresh.uncounted = observed.limited, min(observed.uncounted, 0)
        progress[worker.key] = observed = fresh
    return observed


def sample(binary: str, workers: list[Worker], progress: dict) -> tuple[list[dict], int]:
    next_check = status.now_ms() + INTERVAL
    rows = read_workers(binary, workers)
    now = status.now_ms()
    current = {worker.key for worker in workers}
    for key, observed in progress.items():
        if key not in current:
            # A removal ends the stall, so a return starts a fresh window.
            observed.eligible = False
            observed.unread = False
    due = []
    for worker in workers:
        row, observed = rows.get(worker.key), register(worker, progress)
        item = {"host": worker.host, "workspace": worker.workspace, "orcaSessionId": worker.session}
        if row and (review := compaction_review(row, observed)):
            due.append(item | {"review": review, "owner": row["owner"]})
        # A failed activity read shows neither progress nor idle time, so it starts no stall.
        found = observed.next_notice(worker, row if row and row["activityRead"] else None)
        if found is None:
            continue
        deadline, action = found
        if deadline <= now:
            due.append(item | {"review": action})
        else:
            next_check = min(next_check, deadline)
    return due, next_check
