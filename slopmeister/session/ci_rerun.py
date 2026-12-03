"""Rerun a task's initially failed CI jobs once, then report the actual result."""

import argparse
import fcntl
import json
import os
from pathlib import Path
import shlex
import subprocess
import sys
import time

from slopmeister.session import ci_rerun_azure as azure
from slopmeister.session import ci_rerun_common as common
from slopmeister.session import ci_rerun_github as github
from slopmeister.session import ci_rerun_gitlab as gitlab
from slopmeister.session.launch_identity import open_nofollow, regular_file

POLL_SECONDS = 2
PASSED = ("success", "succeeded")


def provider(name: str):
    if name == "github":
        return github
    if name == "gitlab":
        return gitlab
    return azure


def report(run: common.Run, initial: common.Run) -> None:
    previous = {job.id: job for job in initial.jobs}
    # GitHub copies successful jobs into a new attempt with new IDs but their original times.
    completed = {
        (j.name, j.native.get("started_at"), j.native.get("completed_at"), j.result)
        for j in initial.jobs
        if j.native.get("started_at") and j.native.get("completed_at")
    }
    jobs = [
        dict(id=j.id, name=j.name, result=j.result, attempt=j.attempt)
        for j in run.jobs
        if (
            j.id not in previous
            or j.attempt > previous[j.id].attempt
            or j.result != previous[j.id].result
        )
        and (j.name, j.native.get("started_at"), j.native.get("completed_at"), j.result)
        not in completed
    ]
    print(json.dumps(dict(run=run.url, result=run.result, jobs=jobs)), flush=True)


def flakes(ctx: common.Context, run_id: int, run: common.Run) -> None:
    """Print one line per test that failed in the first attempt and passed after the retry."""
    # Two jobs can share a name, so a name passed only when every job of that name passed.
    passed = {job.name for job in run.jobs} - {
        job.name for job in run.jobs if job.result not in PASSED
    }
    if not run.complete or run.generation < 2 or not passed:
        return
    unread: set[str] = set()
    try:
        if ctx.provider == "github":
            first, unread = github.failed_tests(ctx, run_id)
            runs = [f"{run.url}/attempts/1", f"{run.url}/attempts/{run.generation}"]
        else:
            # GitLab and Azure count a job's attempts, so a retried job that passed is the record.
            first = {job.name: [] for job in run.jobs if job.attempt > 1}
            runs = [run.url]
    except (ValueError, KeyError) as error:  # A missing field must not block a passed result.
        print(json.dumps(dict(flaky_unread=str(error))), flush=True)
        return
    for name in sorted(first.keys() & passed):
        job = name[: common.MAX_NAME]  # A job name is text of the tested branch.
        marks = [(test, {}) for test in first[name]]
        # An unread log leaves its test names unknown, which differs from a log that names none.
        marks += [(job, dict(tests="unread"))] if name in unread else []
        for flaky, mark in marks or [(job, {})]:
            print(json.dumps(dict(flaky=flaky, job=job, runs=runs, **mark)), flush=True)


def status(ctx: common.Context, run_id: int) -> int:
    """The read-only path for a run that ended after the deadline."""
    run = provider(ctx.provider).read(ctx, run_id)
    print(json.dumps(dict(run=run.url, result=run.result, complete=run.complete)), flush=True)
    flakes(ctx, run_id, run)
    return 0 if run.result in PASSED else 1


def execute(ctx: common.Context, run_id: int) -> int:
    service = provider(ctx.provider)
    run = initial = service.read(ctx, run_id)
    print(
        json.dumps(dict(run=run.url, status_command=shlex.join(service.status(ctx, run_id)))),
        flush=True,
    )
    print(
        json.dumps(
            dict(
                requested_jobs=[
                    j.name for j in initial.jobs if j.result in ("failure", "failed", "timed_out")
                ]
            )
        ),
        flush=True,
    )
    service.retry(ctx, run_id, initial)
    while time.monotonic() + POLL_SECONDS < ctx.deadline:
        run = service.read(ctx, run_id)
        if run.complete and run.generation > initial.generation:
            report(run, initial)
            flakes(ctx, run_id, run)
            return 0 if run.result in PASSED else 1
        time.sleep(POLL_SECONDS)
    report(run, initial)
    raise ValueError(
        "CI result is incomplete; use the printed read-only status command, then --status; "
        "do not retry"
    )


def locked(ctx: common.Context, directory: Path, run_id: int) -> int:
    descriptor = open_nofollow(directory / "ci-rerun.lock", os.O_WRONLY | os.O_CREAT, dir_fd=None)
    with os.fdopen(descriptor, "w") as stream:
        os.fchmod(stream.fileno(), 0o600)
        if not regular_file(os.fstat(stream.fileno()), owned=True):
            raise ValueError("unsafe CI rerun lock")
        try:
            fcntl.flock(stream, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise ValueError("another CI rerun command is active in this task") from None
        return execute(ctx, run_id)


def main(argv) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run", type=int, required=True)
    parser.add_argument("--cwd", type=Path)
    parser.add_argument("--status", action="store_true", help="read the result, retry nothing")
    args = parser.parse_args(argv)
    try:
        common.number(args.run)
        ctx, directory = common.context(args.cwd)
        return status(ctx, args.run) if args.status else locked(ctx, directory, args.run)
    except (ValueError, OSError, KeyError, TypeError, subprocess.SubprocessError) as error:
        print(f"CI RERUN BLOCKED: {error}", file=sys.stderr)
        return 1
