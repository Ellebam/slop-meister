"""Where spine worker sessions on this machine spent their time, by stage and by who waited."""

import argparse
from collections.abc import Callable, Iterator, Sequence
from functools import partial
import glob
import json
import os
from pathlib import Path
import socket
import sys
import time

from slopmeister import paths
from slopmeister.threads.timing import agy, claude, codex, history, live
from slopmeister.threads.timing.events import Command, Session, epoch
from slopmeister.threads.timing.records import ReadLimit, records
from slopmeister.threads.timing.report import PRIVATE_SESSION, row, summary, table
from slopmeister.threads.timing.stages import END_KINDS, stage_changes

LIMITS = """\
Each line carries timings, counts and the session name, never text from a log.
For several machines, run --since on each and pipe all lines into one --table.
Names matching the private rules appear as "private session" in --since output.
If the rules are unavailable, every nonempty session and repository name is masked.
A session record over the native read limit is left out, and stderr says how many.
The declared plot is a separate label. An unmatched or unsafe plot is null.

Idle gaps are grouped by the event that resumed the worker: direct input, a marked
operator relay, a recorded process or resource event, or unknown. A notice alone
leaves the source unknown. This describes the observed end of the gap. The record
cannot establish who was responsible for its whole duration. idle_waits gives gap
counts and seconds. These seconds are already in the stage totals. wait_operator
includes direct and relayed input. Earlier rows lack the source breakdown.

Stages follow actions: the first turn end, the plan review command, the first source
edit, the first full gate, the test guide file, a saved tester run, the deliver command,
the diff review command, the closing report or a mailed handoff whose subject says
ready, handoff, done or CI green, and the operator's harvest order, a successful `gh pr merge` or
workspace removal, or at accept a stopped harvest. After the tester stage, a merge or removal
with no marked handoff starts acceptance at the end of the worker's turn before the last message.

Each line is one spine task. Later sessions in its workspace, also a freeform
redispatch, join it until it reaches finalize. A task at accept whose workspace still
exists counts its wait up to this run and has accept_open true. Idle time at accept
that no message explains counts as operator wait.

Limits. The line between implement and proof is approximate. A review launched from a
script is not seen. A full gate is recognized as `task check` or `slopmeister check`
only. Lines changed come from Claude's own record, files from edits seen in the log, so
an edit made through the shell is in neither. An agy task belongs to the first workspace
agy's store binds its conversation to, and is left out when that store is unreadable.

Table columns: G full gates, T tester verdicts, M checksum commands as a sign of
mutation passes, A approval reviews, I interrupts, R operator replies, E replies before
go that ask for an explanation, H halts.
"""

LIVE_LIMITS = """\
Live JSON contract (--live).
One line per workspace and tool with a connected local Claude Code, Codex or agy
session, including idle sessions waiting for an answer. tool is claude, codex or agy.
A terminal that names no agent stays in when its workspace has a launcher identity and no
other line, with that identity's tool, or tool null and state unknown when the identity
cannot be confirmed. A terminal without a workspace keeps its own line. Closed and
orphaned terminals are excluded. An agy line reads the conversation that agy's store
binds to the workspace. Inventory failure
exits nonzero with a generic diagnostic, never a successful empty reading.

session is an opaque identifier for one workspace and tool, stable while terminals
open and close.
name, host, plot and tool identify the session. --host keeps its existing label
meaning. manager_host and manager group workers by the Run or bot address in the first
sentence of a "- Manager" line of their kickoff, with the host it names or null. A
redispatch, also to the other tool, keeps an earlier kickoff's manager of the same
workspace. Missing or conflicting routes stay null. Rows sort by
manager then session. No relationship is inferred from similar session names.

state is known or unknown. stage is one of resume, frame, answer, plan-review,
implement, proof, test-guide, tester, ship, diff-review, fix-pass, accept, finalize.
Unreadable identities/records and non-spine sessions remain present with null stage.
started_at and total_seconds cover the earliest readable same-workspace/tool record
in the 30-day history window. step_started_at and step_seconds cover the current
stage. observed_at is this reading's time. last_activity_at is the native record's
last timestamp. Times are UTC epoch seconds. Durations are seconds.

extra_rounds counts repeated observed review and delivery rounds, retries after failed
checks, and resumptions after reported halts. Ordinary tool calls are not rounds.
It is null when records are unknown. Historical stage detection remains approximate.

expected_finish_at = step_started_at + median historical seconds from the same
plot/stage to the acceptance-ready delivery handoff. An overdue estimate is not
clamped. It is null with no samples or at/after handoff. estimate_sessions counts
distinct earlier workspace/tool tasks, excluding every live task. Redispatch
fragments count once. Only handoffs from the last 30 days contribute.

step_usual_seconds is the median seconds the same plot's earlier sessions spent in
the current stage, from entering it to entering a later stage, over those with a
handoff in the last 30 days. step_usual_sessions counts them. With no samples the
seconds are null and the count is 0. finalize has no later stage, so it has none.

History is preselected by declared plot, worker metadata and spine kickoff, read
newest first, then bounded to 10 seconds and 10,000 eligible worker records. A bound
that stops the read leaves the estimates on the records read so far. When it stops
before any sample, estimate_sessions, step_usual_sessions and the seconds are null
and state is unknown before handoff. Sessions at/after handoff
remain known. No usable completed samples gives zero. Native reads have a
10-second deadline and 8 MiB line limit. Finished records do not parse live call
starts or decode unused duplicate tool payloads. Their timestamps are retained.

ticket is the session's issue from its launcher receipt as owner/repository#number,
lowercase. It is null without a readable receipt, and then only the bot's rewrite of
lanes.json at launch keeps that ticket out of the queued rows.

Queued rows (--live --queued) follow the session rows. Each has kind "queued", which
session rows do not have, and host, manager, lane, position, ticket, plot, state,
expected_seconds, estimate_sessions and observed_at. They describe tickets that a bot
on this host plans and no live session here runs, one row per ticket in lane order.
manager is the bot address bot:<name> from Orca's local bot list. position counts from
1 in its lane. expected_seconds is the median seconds from start to the
acceptance-ready handoff of earlier same-plot sessions with a handoff in the last 30
days, excluding live tasks, and estimate_sessions counts them. With no samples the
seconds are null and the count is 0. A history bound that stops before any sample
makes both null and state unknown. A ticket that a live session's ticket names is not
listed. A bot on another host is not read, and a reader that joins hosts drops a queued
ticket that a live row of any host names. Queued rows sort by manager.

Lane form. A bot keeps lanes.json in its folder ~/.orca/bots/<folder>/, the folder whose
bot.json id is the bot's id. It lists the tickets not yet launched, in order, and the bot
rewrites it when it launches a ticket or changes its plan:
{"version": 1, "lanes": [{"lane": "<name>", "tickets":
  [{"ticket": "<owner>/<repository>#<number>", "plot": "<declared plot>"}]}]}
A missing, linked, unreadable, over 64 KiB or invalid file, an undeclared plot, a
repeated ticket, or no single folder for the bot gives one row for that bot with state
unknown, and lane, position, ticket, plot and both estimate fields null. Other bots and
the session rows are unaffected. A bot list that cannot be read prints a note on
stderr and gives no queued rows.

Names matching the local private identifier patterns are null. Missing or invalid
patterns withhold all free labels. A ticket is shown only for repositories of the
GitHub owner that SLOPMEISTER_GITHUB_OWNER names, otherwise it is null. Opaque session
identifiers still distinguish lines. No paths, note text, commands, customer names or
terminal content are emitted.
The command reads existing state only. It creates no cache and contacts no agent.
"""


def _tester_runs(root: Path) -> list[dict]:
    """Saved tester runs. A launch from a script leaves no trace in the worker's own log."""
    runs = []
    for path in sorted(root.glob("run-*/run.json")):
        try:
            run = json.loads(path.read_text())
            done = path.with_name("result.json")
            result = json.loads(done.read_text()) if done.exists() else {}
            start = float(run["started_at"])
        except OSError, ValueError, KeyError, TypeError:
            continue
        end = float(result.get("completed_at") or start)
        owner = (run.get("cwd"), run.get("worker_tool"))
        status = result.get("status") or "unfinished"
        runs.append({"owner": owner, "start": start, "end": end, "status": status})
    return sorted(runs, key=lambda run: run["start"])


def _attach(sessions: list[Session], runs: list[dict]) -> None:
    """Give each run to the one session that launched it, the latest that was open then."""
    for run in runs:
        owners = [
            session
            for session in sessions
            if (session.cwd.rstrip("/"), session.tool) == run["owner"]
            and min(session.activity) <= run["start"] <= max(session.activity)
        ]
        if owners:
            owner = max(owners, key=lambda session: min(session.activity))
            failed = run["status"] != "pass"
            owner.commands.append(Command(run["start"], run["end"], "tester-run", failed))
            owner.tester_runs.append(run["status"])


def _earlier_guardians(
    paths_with_mtime: list[tuple[str, float]], crossing: dict[str, float], left_out: list[str]
) -> Iterator[tuple[str, Session]]:
    if not crossing:
        return
    earliest = min(crossing.values())
    for path, modified in paths_with_mtime:
        if modified < earliest:
            continue
        # Only older guardian logs for selected workers need a full read.
        try:
            first = next(records(path), {})
        except OSError, ValueError:
            continue
        meta = first.get("payload") if first.get("type") == "session_meta" else None
        if isinstance(meta, dict) and meta.get("thread_source") == "guardian_review":
            parent = meta.get("parent_thread_id")
            fresh = isinstance(parent, str) and parent in crossing and modified >= crossing[parent]
            if fresh and (read := _readable(codex.read, path, left_out)):
                yield parent, read[0]


def _readable(read: Callable, path: str, left_out: list[str], skipped: tuple = ()):
    """One record over the native read limit is left out and counted, never fatal."""
    try:
        return read(path)
    except ReadLimit:
        left_out.append(path)
    except skipped:
        pass
    return None


def _codex_workers(root: Path, since: float, left_out: list[str]) -> list[Session]:
    """Interactive Codex sessions, each with the approval reviews of its guardian thread."""
    workers, guardians, older = [], [], []
    for path in glob.glob(str(root / "**" / "*.jsonl"), recursive=True):
        modified = os.path.getmtime(path)
        if modified < since:
            older.append((path, modified))
            continue
        if not (read := _readable(codex.read, path, left_out)):
            continue
        session, meta = read
        if meta.get("thread_source") == "guardian_review":
            guardians.append((meta.get("parent_thread_id"), session))
        elif meta.get("originator") != "codex_exec":
            workers.append(session)

    crossing = {
        session.session_id: min(session.activity)
        for session in workers
        if session.mode == "spine"
        and session.activity
        and min(session.activity) < since
        and max(session.activity) >= since
    }
    guardians.extend(_earlier_guardians(older, crossing, left_out))

    reviews = {}
    for parent, review in guardians:
        spans = [(turn.end - turn.seconds, turn.end) for turn in review.turns]
        reviews.setdefault(parent, []).extend(spans)
    for session in workers:
        session.approvals = reviews.get(session.session_id, [])
    return workers


def scan(home: Path, since: float, runs: Path) -> list[Session]:
    """Spine tasks of every tool with activity at or after `since`."""
    logs = glob.glob(str(home / ".claude/projects/*/*.jsonl"))
    left_out: list[str] = []
    sessions = [
        session
        for path in logs
        if os.path.getmtime(path) >= since and (session := _readable(claude.read, path, left_out))
    ]
    sessions += _codex_workers(home / ".codex/sessions", since, left_out)
    sessions += [
        session
        for path, workspace in agy.conversations(home, since)
        if (
            session := _readable(
                partial(agy.read, workspace=workspace), path, left_out, agy.SHAPE_ERRORS
            )
        )
    ]
    if left_out:
        print(
            f"left out {len(left_out)} session records over the native read limit", file=sys.stderr
        )
    active = [session for session in sessions if session.activity]
    _attach(active, _tester_runs(runs))
    return [task for task in _tasks(active) if max(task.activity) >= since]


def _tasks(sessions: list[Session]) -> list[Session]:
    """One spine task per workspace from its kickoff until it finalized, redispatches included."""
    groups: list[list[Session]] = []
    open_groups: dict[str, list[Session]] = {}
    for session in sorted(sessions, key=lambda session: min(session.activity)):
        workspace = session.cwd.rstrip("/")
        group = open_groups.get(workspace) if workspace else None
        if group is not None and _finished(group):
            group = None
        if group is None and session.mode != "spine":
            continue
        if group is None:
            group = []
            groups.append(group)
            if workspace:
                open_groups[workspace] = group
        group.append(session)
    return [history.merge(group) if len(group) > 1 else group[0] for group in groups]


def _finished(group: list[Session]) -> bool:
    """A cheap look for an end order or command first, the stage pass only where one exists."""
    ended = any(user.kind == "finalize" for session in group for user in session.users) or any(
        command.kind in END_KINDS for session in group for command in session.commands
    )
    if not ended:
        return False
    merged = history.merge(group) if len(group) > 1 else group[0]
    return any(stage == "finalize" for _, stage in stage_changes(merged))


def _arguments(argv: Sequence[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        prog="slopmeister spine-timing",
        description=__doc__,
        epilog=LIMITS + LIVE_LIMITS,
        formatter_class=argparse.RawDescriptionHelpFormatter,
    )
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument(
        "--since", help="print one JSON line per session active at this ISO time or later"
    )
    mode.add_argument(
        "--table", action="store_true", help="read such lines on stdin, print table and summary"
    )
    mode.add_argument(
        "--live", action="store_true", help="print local running session progress as JSON lines"
    )
    queue = "with --live, also print the queued tickets of this host's bot managers"
    parser.add_argument("--queued", action="store_true", help=queue)
    show = "with --table, a repository whose session names are printed, repeatable"
    parser.add_argument("--show", action="append", default=[], metavar="REPOSITORY", help=show)
    host = socket.gethostname().split(".")[0]
    parser.add_argument("--host", default=host, help="the machine name written into each line")
    return parser.parse_args(argv)


def _tester_runs_home() -> Path:
    """Where the retired separate tester saved its runs, read for sessions before the diff check."""
    state = Path(os.environ.get("XDG_STATE_HOME", ""))
    if not state.is_absolute():
        state = Path.home() / ".local/state"
    return (state / "slopmeister/spine-tests").resolve()


def main(argv: Sequence[str]) -> int:
    arguments = _arguments(argv)
    if arguments.live:
        for measured in live.rows(arguments.host, arguments.queued):
            print(json.dumps(measured, sort_keys=True))
        return 0
    if arguments.table:
        rows = [json.loads(line) for line in sys.stdin if line.strip()]
        sys.stdout.write(table(rows, set(arguments.show)) + "\n" + summary(rows))
        return 0
    runs = _tester_runs_home()
    pattern = live.label_pattern()
    plots = {p.parent.name for p in paths.plot_declarations().glob("*/plot.toml")}
    for session in scan(Path.home(), epoch(arguments.since), runs):
        measured = row(session, arguments.host)
        entered = measured["entered"]
        # Only a workspace that still exists can still wait, a removed one ended unrecorded.
        if (
            "accept" in entered
            and "finalize" not in entered
            and os.path.isabs(session.cwd)
            and os.path.isdir(session.cwd)
        ):
            accept = measured["stages"].setdefault("accept", {})
            waiting = max(0, round(time.time()) - measured["end"])
            accept["wait_operator"] = accept.get("wait_operator", 0) + waiting
            measured["accept_open"] = True
        measured["plot"] = live._label(history.plot_for(session.cwd, plots), pattern)
        for key in ("name", "repo"):
            name = measured[key]
            if name and (pattern is None or pattern.search(name)):
                measured[key] = PRIVATE_SESSION
        print(json.dumps(measured, sort_keys=True))
    return 0
