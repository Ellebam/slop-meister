"""A manager bot's detached timer. It sets one bot reminder per due batch."""

import argparse
from contextlib import contextmanager, suppress
from dataclasses import asdict, dataclass, fields
import fcntl
import json
import os
from pathlib import Path
import stat
import subprocess
import sys
import time
import uuid

from slopmeister.session import launch_identity, prompt_record
from slopmeister.session import worker_status_read as status
from slopmeister.session import worker_status_reminder as reminder
from slopmeister.session.worker_status_progress import (
    INTERVAL,
    Progress,
    Worker,
    sample,
)

CONTROL_SECONDS = 5
BOTS = ".orca/bots"
STALLS = "stalls.json"


@dataclass(frozen=True)
class Owner:
    workspace: str
    # The Orca session of the bot chat that armed the watch, and the bot address.
    handle: str
    run: str

    @property
    def lease(self) -> str:
        return f"timer-{self.handle}"

    def current(self, binary: str) -> bool | None:
        """The one local bot of that name must own the record in this folder, because Orca can
        give a bot a suffixed folder and keep a removed bot's folder. Orca must also name it as
        the bot of the calling chat, so another chat cannot arm a reminder for it. None means the
        ownership check was unavailable."""
        name = self.run.removeprefix("bot:")
        try:
            response = status.read_json([binary, "bot", "list", "--environment", "local", "--json"])
            chats = status.read_json(
                [binary, "bot", "chats", "--environment", "local", "--all", "--json"]
            )
        except status.ReadError:
            return None
        result = response.get("result")
        bots = prompt_record.local_bots(result) if isinstance(result, dict) else None
        listing = chats.get("result")
        listing = listing if isinstance(listing, dict) else {}
        # Only a successful chat listing that names its bot can show that another bot owns it.
        chats_read = chats.get("ok") is True and isinstance(chat_rows := listing.get("chats"), list)
        chats_read = chats_read and _named(listing.get("bot")) and all(map(_chat, chat_rows))
        # A bot row without its name or ID cannot show which bot owns the folder record.
        listed = bots is not None and all(_complete(bot) for bot in bots)
        if response.get("ok") is not True or not listed or not chats_read:
            return None
        named = [bot.get("id") for bot in bots if bot.get("name") == name]
        record = reminder.bot_record(Path(self.workspace))
        # An unreadable record, such as one Orca is rewriting, shows no change of owner while
        # Orca still lists the bot.
        if record is None and named:
            return None
        owned = named == [record]
        return owned and reminder.own_chat(chats, name)


def _complete(bot: dict) -> bool:
    return _named(bot.get("name")) and _named(bot.get("id"))


def _chat(row: object) -> bool:
    """A chat row that can show whether it is the calling chat, absent `self` meaning not."""
    return isinstance(row, dict) and isinstance(row.get("self", False), bool)


def _named(value: object) -> bool:
    return isinstance(value, str) and value != ""


def member(values: list[str], now: int) -> Worker:
    host, workspace, session, nudged = values
    try:
        status.environment(host)
        status.workspace_path(workspace)
        # `none` arms a worker that Orca lists no agent for, by host and workspace.
        if session != "none" and str(uuid.UUID(session)) != session:
            raise ValueError
        session = "" if session == "none" else session
        if not nudged.isascii() or not nudged.isdecimal():
            raise ValueError
        stamp = int(nudged)
        if not 0 <= stamp <= now:
            raise ValueError
    except (argparse.ArgumentTypeError, ValueError) as error:
        raise status.ReadError("invalid watch member or nudge time") from error
    return Worker(host, workspace, session, stamp, now)


def attached_owner(binary: str, run: str, *, verify: bool = True) -> Owner:
    workspace = Path.cwd().resolve()
    if not prompt_record.BOT.fullmatch(run):
        raise status.ReadError("watch requires a bot address as its owner")
    # A bot has no terminal or Run, so its own folder and Orca's bot list bind it.
    if workspace.parent != (Path.home() / BOTS).resolve():
        raise status.ReadError("watch requires the bot's own folder")
    chat = os.environ.get(reminder.CHAT, "")
    if not reminder.ORCA_ID.fullmatch(chat):
        raise status.ReadError("watch requires the bot's own chat")
    owner = Owner(str(workspace), chat, run)
    # The armed timer verifies in its loop, which retries a lookup that Orca cannot answer yet.
    if verify and not owner.current(binary):
        raise status.ReadError("bot did not verify")
    return owner


def private_directory(workspace: Path) -> Path:
    directory = workspace / ".slopmeister-tmp/worker-watch"
    if directory.parent.resolve() != directory.parent:
        raise status.ReadError("watch directory is unsafe")
    directory.mkdir(mode=0o700, parents=True, exist_ok=True)
    prompt_record._private_directory(directory)
    return directory


@contextmanager
def locked(path: Path, *, wait: bool = True):
    flags = os.O_RDWR | os.O_CREAT | os.O_NONBLOCK
    with os.fdopen(os.open(path, flags | os.O_NOFOLLOW, 0o600), "rb+") as stream:
        info = os.fstat(stream.fileno())
        safe = launch_identity.regular_file(info, owned=True)
        if not safe or stat.S_IMODE(info.st_mode) != 0o600:
            raise status.ReadError("watch lock is unsafe")
        fcntl.flock(stream.fileno(), fcntl.LOCK_EX | (0 if wait else fcntl.LOCK_NB))
        yield stream.fileno()


def saved(path: Path) -> dict:
    try:
        return launch_identity.private_json(path, "watch roster")
    except FileNotFoundError:
        return {}


def stalls(directory: Path) -> dict[tuple[str, str, str], list]:
    """Each worker's stall, its delivered wakes, the last wake's time and the resumption that
    ended the previous stall, kept beside the roster so a restarted timer continues the stall."""
    rows = saved(directory / STALLS).get("workers", [])
    return {(row["host"], row["workspace"], row["session"]): row["stall"] for row in rows}


def keep_stalls(directory: Path, found: dict[tuple[str, str, str], list]) -> None:
    rows = [dict(host=h, workspace=w, session=s, stall=v) for (h, w, s), v in found.items()]
    data = json.dumps({"workers": rows}).encode()
    launch_identity.replace_bytes(directory / STALLS, data, mode=0o600)


# A restarted timer must compute every deadline as a timer that kept running would.
RECORD = tuple(field.name for field in fields(Progress))


def record(stall: Progress) -> list:
    """The whole stall state, observed work and a verified wait included. A turn is kept as its
    JSON list, so an unchanged record equals the saved one and is not written again."""
    return [
        list(value) if isinstance(value, tuple) else value
        for value in (getattr(stall, name) for name in RECORD)
    ]


def carried(directory: Path) -> dict[tuple[str, str, str], Progress]:
    """A restarted timer continues each stall from its saved record."""
    found = {}
    for key, saved_record in stalls(directory).items():
        # New fields join at the end, so an older record is shorter and the rest start fresh.
        stall = Progress(**dict(zip(RECORD, saved_record, strict=False)))
        # JSON keeps a turn as a list, and only a tuple equals the turn read from Orca.
        stall.turn, stall.offered = (
            tuple(turn) if turn else None for turn in (stall.turn, stall.offered)
        )
        found[key] = stall
    return found


def roster(previous: dict, owner: Owner, workers: list[Worker]) -> dict:
    unchanged = previous.get("owner") == asdict(owner)
    since = {
        (row["host"], row["workspace"], row["session"]): row["since"]
        for row in previous.get("workers", [])
        if unchanged
    }
    return {
        "owner": asdict(owner),
        "workers": [
            asdict(worker) | {"since": since.get(worker.key, worker.since)} for worker in workers
        ],
    }


def forget(directory: Path, keys: set[tuple[str, str, str]], unsent: list[dict]) -> None:
    """A removal ends the stall, so a returning worker starts a fresh one. Only what its owner was
    already told of its session's compactions stays, within the size of one roster."""
    past = carried(directory)
    for item in unsent:
        key = item["host"], item["workspace"], item["orcaSessionId"]
        if key in past and item["review"] not in reminder.STALLS:
            past[key].limited, past[key].uncounted = False, 0
    told = [k for k, p in past.items() if k not in keys and (p.limited or p.uncounted < 0)]
    kept = keys | set(told[-status.STATUS_LIMIT :])
    keep_stalls(directory, {key: record(stall) for key, stall in past.items() if key in kept})


def start(binary: str, directory: Path, worker_config: dict) -> None:
    config_path = directory / "roster.json"
    with locked(directory / "control"):
        old = saved(config_path)
        owner = Owner(**worker_config["owner"])
        workers = [Worker(**row) for row in worker_config["workers"]]
        if owner.workspace != str(directory.parent.parent):
            raise status.ReadError("watch workspace mismatch")
        current = roster(old, owner, workers)
        # A pending reminder wakes the chat that armed it, so a new owner or a stop removes it
        # before the roster changes, and a failed removal leaves both for a retry.
        ends = not workers or old.get("owner", current["owner"]) != current["owner"]
        unsent = reminder.cancel(binary, directory) if ends else []
        # The running timer reads the stalls again once it sees a changed roster, so they go first.
        forget(directory, {worker.key for worker in workers}, unsent)
        if current != old:
            launch_identity.replace_bytes(config_path, json.dumps(current).encode(), mode=0o600)
        if workers:
            launch(directory, owner)


def launch(directory: Path, owner: Owner) -> None:
    try:
        with locked(directory / owner.lease, wait=False) as lease:
            # The child inherits the lock. The parent closes its copy without unlocking it.
            entry = str(Path(sys.argv[0]).resolve())
            bot = {key: value for key, value in os.environ.items() if key not in reminder.DROPPED}
            subprocess.Popen(
                [sys.executable, entry, "timer", "--run", owner.run, "--lease", str(lease)],
                cwd=owner.workspace,
                env=bot,
                pass_fds=(lease,),
                start_new_session=True,
                stdin=subprocess.DEVNULL,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
    except BlockingIOError:
        pass  # The running timer reads the changed roster before its next observation.


def notify(binary: str, owner: Owner, due: list[dict], directory: Path) -> None:
    reminder.remind(binary, owner.run, due, directory)


def complete(directory: Path, config: dict, lease: int) -> bool:
    with locked(directory / "control"):
        if saved(directory / "roster.json") != config:
            return False
        fcntl.flock(lease, fcntl.LOCK_UN)
        return True


def _deliver(binary: str, owner: Owner, due: list[dict], directory: Path, progress: dict) -> None:
    try:
        notify(binary, owner, due, directory)
    except status.ReadError:
        return
    for item in due:
        told = progress[item["host"], item["workspace"], item["orcaSessionId"]]
        review = item["review"]
        # An offer counts only once its reminder is out, so a failed one is offered again.
        if review == "redispatch":
            told.offered = told.turn
        if review == "over-limit":
            told.limited = True
        if review == "count-unknown":
            told.uncounted = -1
        if review in reminder.STALLS:
            told.record_notice(status.now_ms(), review)


def send_current(
    binary: str, directory: Path, config: dict, due: list[dict], progress: dict
) -> None:
    with locked(directory / "control"):
        if saved(directory / "roster.json") != config:
            return
        owner = Owner(**config["owner"])
        if due and owner.current(binary):
            _deliver(binary, owner, due, directory, progress)
        # A new stall or a resumption changes the record too, not only a delivered wake.
        found = stalls(directory)
        keys = [Worker(**row).key for row in config["workers"]]
        current = {key: record(progress[key]) for key in keys if key in progress}
        if any(found.get(key) != value for key, value in current.items()):
            # A failed save keeps the delivered wakes in memory, and the next pass saves again.
            with suppress(OSError):
                keep_stalls(directory, found | current)


def timer(binary: str, owner: Owner, directory: Path, lease: int) -> None:
    progress, previous, next_check = {}, {}, 0
    while True:
        config = saved(directory / "roster.json")
        if config.get("owner") != asdict(owner) or not config.get("workers"):
            if complete(directory, config, lease):
                return
            continue
        left = (next_check - status.now_ms()) / 1000
        if config == previous and left > 0:
            time.sleep(min(CONTROL_SECONDS, left))
            continue
        if config != previous:
            progress = carried(directory)
        previous = config
        verified = owner.current(binary)
        if verified is None:
            next_check = status.now_ms() + INTERVAL
            continue
        if not verified:
            if complete(directory, config, lease):
                return
            continue
        workers = [Worker(**row) for row in config["workers"]]
        due, next_check = sample(binary, workers, progress)
        send_current(binary, directory, config, due, progress)


def ensure() -> dict:
    """Restart a dead watch timer from saved roster.json with zero Orca CLI calls when alive."""
    workspace = Path.cwd().resolve()
    directory = workspace / ".slopmeister-tmp/worker-watch"
    config = saved(directory / "roster.json")
    workers = config.get("workers") if isinstance(config, dict) else None
    raw_owner = config.get("owner") if isinstance(config, dict) else None
    if not workers or not isinstance(raw_owner, dict):
        return {"watch": "idle", "active": 0}
    owner = Owner(**raw_owner)
    chat = os.environ.get(reminder.CHAT, "")
    if owner.workspace != str(workspace) or (chat and chat != owner.handle):
        return {"watch": "skipped", "active": 0}
    try:
        with locked(directory / owner.lease, wait=False):
            pass
    except BlockingIOError:
        return {"watch": "alive", "active": len(workers)}
    launch(directory, owner)
    return {"watch": "restarted", "active": len(workers)}


def command(args: argparse.Namespace) -> dict:
    if args.operation == "watch-ensure":
        return ensure()
    binary = prompt_record.orca()
    if not binary:
        raise status.ReadError("Orca CLI unavailable")
    owner = attached_owner(binary, args.run, verify=args.operation != "timer")
    directory = private_directory(Path(owner.workspace))
    if args.operation == "timer":
        if os.fstat(args.lease) != (directory / owner.lease).stat():
            raise status.ReadError("timer lease did not verify")
        timer(binary, owner, directory, args.lease)
        return {}
    workers = [member(values, status.now_ms()) for values in args.member]
    if len(workers) > status.STATUS_LIMIT or len({w.key[:2] for w in workers}) != len(workers):
        raise status.ReadError("watch roster must contain unique workspaces per host")
    start(
        binary,
        directory,
        {"owner": asdict(owner), "workers": [asdict(worker) for worker in workers]},
    )
    return {"watch": "armed" if workers else "stopped", "active": len(workers)}


def arguments(operations) -> None:
    watcher = operations.add_parser("watch")
    watcher.add_argument("--run", required=True)
    watcher.add_argument(
        "--member",
        nargs=4,
        metavar=("HOST", "WORKSPACE", "ID", "NUDGED_MS"),
        action="append",
        default=[],
    )
    operations.add_parser("watch-ensure", help=argparse.SUPPRESS)
    child = operations.add_parser("timer", help=argparse.SUPPRESS)
    child.add_argument("--run", required=True)
    child.add_argument("--lease", required=True, type=int)
