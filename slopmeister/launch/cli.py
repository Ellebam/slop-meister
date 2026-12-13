"""slopmeister plot-session: launch or recover a worker and confirm its kickoff was delivered."""

from __future__ import annotations

from collections.abc import Callable, Sequence
from concurrent.futures import ThreadPoolExecutor
import contextlib
import io
import os
from pathlib import Path
import shutil
import subprocess
import sys
import threading
import time
import traceback
import uuid

from slopmeister import repositories
from slopmeister.agy import launch as agy
from slopmeister.errors import SlopmeisterError
from slopmeister.launch import (
    account_resume,
    arguments,
    closure,
    command,
    confirm,
    confirm_late,
    issue,
    kickoff,
    native_check,
    override,
    remote,
    report,
    selection,
    target,
    terminal,
    tier,
    workspace,
)
from slopmeister.launch.model import Delivery, Launch, Stop, die, plain, shq
from slopmeister.opencode import launch as opencode
from slopmeister.session import codex_plugin_sync, launch_identity
from slopmeister.threads import occupants

Prepared = Callable[[Launch], None]
DISCOVERY_WAIT = 60
DISCOVERY_PAUSES = (0.75, 1.0)


def _validate(argv: Sequence[str], worktree_file: str = "") -> Launch:
    """Everything is validated before the target is touched."""
    launch = arguments.parse(list(argv))
    arguments.check_basics(launch)
    if launch.reload:
        return _reload_target(launch)
    if launch.confirm:
        return _confirm_target(launch)
    return _launch_target(launch, argv, worktree_file)


def _admit_tool(launch: Launch) -> None:
    """Local admission runs before the issue claim takes its lock or reads the tracker."""
    if launch.tool == "agy" and not launch.abandon:
        agy.require(launch)
    if launch.tool == "opencode" and not launch.abandon:
        opencode.require(launch)


def _validate_local_readonly(launch: Launch) -> None:
    target.declaration(launch)
    target.repository(launch)
    target.saved_tool(launch)
    repositories.preflight(launch)
    target.sources(launch)
    _admit_tool(launch)


def _validate_claim_and_kickoff(launch: Launch, argv: Sequence[str], worktree_file: str) -> None:
    issue.associate(launch)
    issue.claim(launch)
    issue.require_managed_abandon(launch)
    target.rendered(launch)
    if not (launch.redispatch or launch.abandon) and target.name_lookup(launch):
        raise die(
            f"a live session already carries the name {launch.name}, "
            "delivery polling would confirm the wrong session; pick a new session name, or pass "
            "--redispatch to replace that session"
        )
    target.staged_file(launch, worktree_file)
    target.binaries(launch)
    kickoff.resolve(launch)
    target.require_slot(launch, argv)
    selection.select(launch)


def _launch_target(launch: Launch, argv: Sequence[str], worktree_file: str) -> Launch:
    override.admit(launch)
    if not launch.abandon:
        confirm.wait_budget(launch, confirm.TRANSCRIPT_POLL)
    arguments.check_model(launch)
    target.policy(launch)
    arguments.check_tool_arguments(launch)
    arguments.check_sources(launch)
    arguments.check_proof(launch)
    tier.apply(launch)
    if launch.proof_for or launch.managed_by:
        with ThreadPoolExecutor(max_workers=1) as pool:
            owners_future = pool.submit(target.owners, launch)
            try:
                _validate_local_readonly(launch)
            except BaseException:
                # Preserve refusal precedence: target.owners precedes local read-only checks.
                owners_future.result()
                raise
            owners_future.result()
    else:
        _validate_local_readonly(launch)
    _validate_claim_and_kickoff(launch, argv, worktree_file)
    return launch


def _reload_target(launch: Launch) -> Launch:
    """A reload claims, reads and launches nothing, so it skips the launch checks for those."""
    arguments.check_reload(launch)
    target.policy(launch)
    target.declaration(launch)
    target.repository(launch)
    target.rendered(launch)
    return launch


def _confirm_target(launch: Launch) -> Launch:
    """Late confirmation launches, claims and modifies no workspace files."""
    arguments.check_confirm(launch)
    confirm.wait_budget(launch, confirm.TRANSCRIPT_POLL)
    target.policy(launch)
    target.declaration(launch)
    target.repository(launch)
    return launch


def _stopped(launch: Launch) -> None:
    """Only the launcher's own conversation, and only while it runs without its configuration
    or stays stopped, so a mail can never replace a configured worker."""
    try:
        identity = launch_identity.read(launch.wt, "claude")
        saved = identity["session_id"]
        state = account_resume.state(launch.wt)
    except (OSError, ValueError, KeyError, occupants.CensusError) as error:
        raise die(f"--resume cannot read the stopped session: {error}") from error
    if saved != launch.resume or state != account_resume.NEEDS:
        raise die(
            f"--resume refused: the workspace's session is {saved} and its launch configuration "
            f"is {state}, it must be {launch.resume} and {account_resume.NEEDS}"
        )
    # Written every time, so a worker prepared before the hook, or a stop left from an earlier
    # session, still keeps a failed start reported for the same retry.
    try:
        account_resume.write_stop(launch.wt, identity)
    except OSError as error:
        raise die(f"--resume cannot record the stop: {error}") from error


def _redispatch(launch: Launch) -> None:
    workspace.adopt(launch, private_scratch=True)
    target.saved_roles(launch)
    if launch.resume:
        _stopped(launch)
    if os.environ.get("PLOT_SESSION_NO_LAUNCH") != "1":
        # Every preflight runs before closure, so a failed one leaves the predecessor running.
        native_check.check(launch)
        closure.close(launch)
        if target.name_lookup(launch):
            raise die(
                "the session name remains occupied after closure; "
                "retry the same name with --redispatch"
            )
        if launch.tool == "codex":
            launch.codex_baseline = target.codex_clients()
    target.save_route(launch)
    launch.state_dir.mkdir(parents=True, exist_ok=True)
    workspace.trust_write(launch)
    print(f"plot-session: existing workspace adopted at {launch.wt} (plot {launch.plot})")


def _prepare(launch: Launch) -> None:
    if launch.redispatch:
        _redispatch(launch)
    elif launch.directory:
        workspace.prepare_directory(launch)
    else:
        workspace.prepare_worktree(launch)
        for repo in launch.repositories:
            push = launch.push_branches.get(str(Path(repo).expanduser().resolve()))
            repositories.add(launch.wt, Path(repo), push, launch.tool)
    if launch.wt_file:
        shutil.copyfile(launch.wt_file, launch.wt / launch.wt_file_name)
    kickoff.prune(launch)
    kickoff.write(launch)
    issue.initialize(launch)
    if launch.tool == "codex":
        for line in codex_plugin_sync.approve_known(
            Path.home(), [launch.codex_home], use_cache=True
        ):
            print(line)


def _skipped(launch: Launch) -> None:
    print("plot-session: launch skipped (PLOT_SESSION_NO_LAUNCH), launch line:")
    print(f"  {launch.line}")
    print(f"  kickoff file: {launch.kickoff_file}")
    print(f"  command file: {launch.command_file}")
    if launch.model_set:
        print(f"  model requested (prepared): {shq(launch.model)}")


def _name_workspace(launch: Launch) -> None:
    # Orca refuses an issue on a folder workspace.
    issue_id = "" if launch.directory else launch.issue_id
    if not terminal.name(launch.orca_workspace, launch.name, issue_id):
        print("plot-session: Orca did not take the workspace name, continuing", file=sys.stderr)


def _require_ready() -> None:
    if not terminal.ready():
        raise plain(
            "plot-session: Orca is unreachable, nothing opened; have the workstation skill "
            "diagnose Orca, then retry the same name with --redispatch"
        )


def _recover_create(launch: Launch, reason: str, registered: bool) -> bool | None:
    """Register once on explicit selector_not_found; never retry ambiguous create failures."""
    if reason != "selector_not_found":
        return None
    if not registered and launch.repo:
        terminal.register(launch.repo)
        return True
    return False


def _create_terminal(launch: Launch, registered: bool) -> tuple[str | None, str]:
    reason = "unreadable_reply"
    deadline = time.monotonic() + DISCOVERY_WAIT - terminal.TIMEOUT
    attempt = 0
    while time.monotonic() < deadline:
        try:
            handle = terminal.create(launch.orca_workspace, launch.name, launch.terminal_line)
            return handle, ""
        except SlopmeisterError as error:
            reason = str(error)
            recovered = _recover_create(launch, reason, registered)
            if recovered is None:
                break
            if recovered:
                registered = True
                continue
            pause = DISCOVERY_PAUSES[min(attempt, len(DISCOVERY_PAUSES) - 1)]
            attempt += 1
            if time.monotonic() + pause >= deadline:
                break
            time.sleep(pause)
    return None, reason


# Reserve a full Orca call timeout before retrying an explicit unknown-selector refusal.
# A create without a handle may have started the command, so delivery polling decides.
def _open(launch: Launch) -> threading.Thread | None:
    _require_ready()
    launch.open_attempted = True
    registered = False
    if launch.directory:
        terminal.register(launch.orca_workspace, folder=True)
        registered = True
    handle, reason = _create_terminal(launch, registered)
    if not handle:
        print(
            f"plot-session: Orca terminal create failed ({reason}), polling for the session anyway",
            file=sys.stderr,
        )
        return None
    launch.orca_file.write_text(handle + "\n")
    print(f"plot-session: Orca terminal {handle} opened, confirming delivery by polling")
    naming = threading.Thread(target=_name_workspace, args=(launch,), daemon=True)
    naming.start()
    return naming


def _finish_delivery(launch: Launch, delivery: Delivery) -> None:
    report.confirm_identity(launch, delivery)
    report.delivered(launch, delivery)
    tier.save(launch)
    issue.bind(launch, delivery)
    report.observe_model(launch, delivery)
    issue.confirm(launch)


def _slot_setup(launch: Launch, prepared: Prepared) -> None:
    prepared(launch)
    if launch.tool == "claude":
        # A slot's stack setup can take minutes, so the worker starts on the account selected
        # after it, and that store trusts the worktree.
        workspace.claude_store(launch)
        workspace.trust_write(launch)


def _deliver_open(launch: Launch) -> None:
    marker = time.time()
    naming = _open(launch)
    try:
        delivery = confirm.deliver(launch, marker)
    finally:
        if naming is not None:
            naming.join()
    _finish_delivery(launch, delivery)


def _non_launch_mode(launch: Launch) -> bool:
    if launch.reload:
        workspace.reload(launch)
        return True
    if launch.confirm:
        delivery = confirm_late.late(launch)
        if delivery is not None:
            report.confirm_identity(launch, delivery)
            confirm_late.receipt(launch, delivery)
        return True
    if launch.abandon:
        launch.state_dir.mkdir(parents=True, exist_ok=True)
        workspace.adopt(launch)
        issue.abandon(launch, closure.close)
        return True
    return False


def _launch(launch: Launch, prepared: Prepared | None = None) -> None:
    if _non_launch_mode(launch):
        return
    if not launch.redispatch:
        launch.state_dir.mkdir(parents=True, exist_ok=True)
        # A launch that fails while it prepares must leave no earlier session's Run to adopt.
        launch.run_file.unlink(missing_ok=True)
    _prepare(launch)
    if prepared:
        _slot_setup(launch, prepared)
    # A resume keeps the confirmed identity, so a failed start leaves the stop visible.
    launch.session_id = launch.resume or str(uuid.uuid4())
    if not launch.resume:
        report.prepare_identity(launch)
    launch.line = command.line(launch)
    command.write(launch)
    if os.environ.get("PLOT_SESSION_NO_LAUNCH") == "1":
        _skipped(launch)
        return
    if not launch.redispatch:
        native_check.check(launch)
    _deliver_open(launch)


def run(
    argv: Sequence[str], *, prepared: Prepared | None = None, worktree_file: str = ""
) -> tuple[int, bool]:
    if isinstance(sys.stdout, io.TextIOWrapper):
        sys.stdout.reconfigure(line_buffering=True)
    launch = None
    try:
        launch = _validate(argv, worktree_file)
        _launch(launch, prepared)
    except Stop as stop:
        if stop.text:
            with contextlib.suppress(OSError):
                print(stop.text, file=sys.stderr)
        return stop.code, bool(launch and launch.open_attempted)
    except (ValueError, OSError, KeyError, TypeError, subprocess.TimeoutExpired) as error:
        with contextlib.suppress(OSError):
            if launch and launch.open_attempted:
                traceback.print_exception(error)
            else:
                print(f"plot-session: {error}", file=sys.stderr)
        return 1, bool(launch and launch.open_attempted)
    except Exception as error:
        if not launch or not launch.open_attempted:
            raise
        with contextlib.suppress(OSError):
            traceback.print_exception(error)
        return 1, bool(launch and launch.open_attempted)
    return 0, bool(launch and launch.open_attempted)


def main(argv: Sequence[str]) -> int:
    # Reload and confirm run on the session's own host, so their parser refuses --host before SSH.
    head = argv[: argv.index("--")] if "--" in argv else argv
    local_only = "--reload" in head or "--confirm" in head
    code = None if local_only else remote.launch(argv, ["plot-session"])
    return run(argv)[0] if code is None else code
