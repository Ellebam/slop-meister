"""Observe the active roster and schedule a manager bot's stall wakes."""

from collections import defaultdict
from dataclasses import dataclass

from slopmeister.session import context_meter
from slopmeister.session import worker_status_read as status

MINUTE = 60_000
INTERVAL = 2 * MINUTE
ESCALATE = 15 * MINUTE
STALL = 15 * MINUTE
NOTICES = 2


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
            # A failed activity read shows neither progress nor idle time, so it is unread.
            read = exact and orphan == (not worker.session) and row["activityRead"]
            available[worker.key] = row if read else None
    return available


def ended_turn(row: dict | None, observed: Progress) -> tuple[str, int] | None:
    """A turn ended with no wait and not yet offered, the only time an owner may redispatch."""
    if not row or row["state"] != "done" or row["wait"] is not None or not row["responseAt"]:
        return None
    turn = row["orcaSessionId"], row["responseAt"]
    return None if turn == observed.offered else turn


def past_limit(workers: list[Worker], rows: dict, turns: dict) -> set[tuple[str, str, str]]:
    """Read the Context Meter once per host, and only for workers whose turn just ended."""
    meters: dict[str, dict | None] = {}
    found = set()
    for worker in (item for item in workers if item.key in turns):
        if worker.host not in meters:
            meters[worker.host] = context_meter.read(worker.host)
        row = rows[worker.key]
        count = status.compactions(meters[worker.host], row)
        if count is not None and count >= context_meter.COMPACTIONS:
            found.add(worker.key)
    return found


def redispatches(workers: list[Worker], rows: dict, progress: dict) -> list[dict]:
    """One offer per ended turn past the limit, recorded as offered once its reminder is out."""
    turns = {
        worker.key: turn
        for worker in workers
        if (turn := ended_turn(rows.get(worker.key), progress[worker.key]))
    }
    limited = past_limit(workers, rows, turns)
    due = []
    for worker in (item for item in workers if item.key in limited):
        progress[worker.key].turn = turns[worker.key]
        item = {"host": worker.host, "workspace": worker.workspace}
        due.append(item | {"orcaSessionId": worker.session, "review": "redispatch"})
    return due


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
    for worker in workers:
        observed = progress.get(worker.key)
        if observed is None or observed.since != worker.since:
            progress[worker.key] = Progress(since=worker.since)
    due = redispatches(workers, rows, progress)
    for worker in workers:
        found = progress[worker.key].next_notice(worker, rows.get(worker.key))
        if found is None:
            continue
        deadline, action = found
        if deadline <= now:
            due.append(
                {
                    "host": worker.host,
                    "workspace": worker.workspace,
                    "orcaSessionId": worker.session,
                    "review": action,
                }
            )
        else:
            next_check = min(next_check, deadline)
    return due, next_check
