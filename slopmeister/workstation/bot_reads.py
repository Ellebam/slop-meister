"""A plot bot's read service actions in its Orca folder, see docs/service-actions.md.

The trees are the ones a worker gets for the same machine-local profiles. A profile removed
later or an action the plot dropped leaves the expected tree smaller, so install retires it. Every
bot keeps its item, so a plot that drops its last read retires that tree too. Claude ignores an
untrusted folder's settings and with them the read grants and the deny list, so install trusts
every bot's folder.
"""

from functools import cache
import os
from pathlib import Path
import shutil
import stat
import tempfile

from slopmeister.errors import SlopmeisterError
from slopmeister.install.service_actions import ActionContext, action_payload
from slopmeister.install.trust import TrustRequest, trust, trusted
from slopmeister.install.workspace import write_file
from slopmeister.paths import ACCESS_PROFILES, ROOT, claude_store
from slopmeister.plots.declaration import load_all
from slopmeister.render.bots import NAMES, READS, reads

BOTS = ".orca/bots"
STAGING = "service-actions.new."
LOCKED, OPEN = 0o555, 0o700


@cache
def _bots() -> dict[str, tuple[tuple[str, str], ...]]:
    found = reads(load_all(ROOT / "plots"))
    return {f"{BOTS}/{bot}/{READS}": tuple(found.get(bot, ())) for bot in NAMES}


def names() -> tuple[str, ...]:
    return tuple(_bots())


def _folder(home: Path, name: str) -> Path:
    return home / name.removesuffix("/" + READS)


def trust_request(home: Path, name: str) -> TrustRequest:
    """The trust of the bot's folder in the Claude store Orca starts its bots with."""
    root, _ = claude_store(_folder(home, name), env={**os.environ, "HOME": str(home)})
    return TrustRequest("write", (root or home) / ".claude.json", str(_folder(home, name)))


def folder_trusted(home: Path, name: str) -> bool:
    """False also for a store or selection it cannot read, so install names that refusal."""
    try:
        request = trust_request(home, name)
        return trusted("claude", request.path, request.workspace)
    except SlopmeisterError, SystemExit, OSError:
        return False


def expected(home: Path, name: str) -> dict[str, tuple[bytes, int]]:
    """Raises ValueError for a present profile that a worker launch would refuse too."""
    tree, prefix = {}, READS + "/"
    for plot, action in _bots()[name]:
        profile = home / ACCESS_PROFILES / plot / f"{action}.json"
        try:
            kind = profile.lstat().st_mode
        except FileNotFoundError, NotADirectoryError:
            continue
        # read_profile opens the path before it checks its type, and a named pipe blocks there.
        if not stat.S_ISREG(kind):
            raise ValueError(f"action profile is not a regular file: {action}")
        context = ActionContext(
            ROOT,
            plot,
            {"service_actions": [action]},
            _folder(home, name),
            profile_root=home / ACCESS_PROFILES,
            native=False,
        )
        entries, _, _ = action_payload(context)
        tree.update({k.removeprefix(prefix): v for k, v in entries.items() if k.startswith(prefix)})
    return tree


def live(root: Path) -> dict[str, tuple[bytes, int]] | None:
    """The tree's files, None when a folder is open or anything is unreadable or not plain."""
    found = {}
    try:
        for path in [root, *root.rglob("*")]:
            mode = path.lstat().st_mode & 0o7777
            if path.is_symlink() or (path.is_dir() and mode != LOCKED):
                return None
            if path.is_file():
                found[str(path.relative_to(root))] = (path.read_bytes(), mode)
    except OSError:
        return None
    return found


def linked(home: Path, name: str) -> bool:
    """Check only components below the selected home, not its own ancestors."""
    path = home
    for part in Path(name).parts:
        path /= part
        if path.is_symlink():
            return True
    return False


def change(home: Path, name: str) -> str:
    """Names the actions only, the files hold provider origins and profile references."""
    wanted, root = expected(home, name), home / name
    current = (live(root) or {}) if root.is_dir() else {}

    def actions(tree: dict) -> set[str]:
        return {path.split("/")[0] for path in tree}

    def same(action: str) -> bool:
        return all(
            current.get(path) == value
            for path, value in wanted.items()
            if path.startswith(action + "/")
        )

    write = sorted(action for action in actions(wanted) if not same(action))
    remove = sorted(actions(current) - actions(wanted))
    missing = sorted(action for _, action in _bots()[name] if action not in actions(wanted))
    lines = [f"  would write: {', '.join(write)}"] * bool(write)
    lines += [f"  would remove: {', '.join(remove)}"] * bool(remove)
    lines += ["  would trust its folder for Claude"] * (not folder_trusted(home, name))
    lines += [f"  missing profile: {', '.join(missing)}"] * bool(missing)
    return f"--- {name} ---\n" + "\n".join(lines or ["  would lock its folders"])


def _lock(root: Path, mode: int) -> None:
    for path in sorted([root, *root.rglob("*")], reverse=True):
        if path.is_dir() and not path.is_symlink():
            path.chmod(mode)


def install(home: Path, backups: Path, name: str) -> None:
    """Build the tree beside the live one, keep the old one as the backup, restore it on failure."""
    if linked(home, name):
        raise ValueError(f"symlink refused: {name}")
    root, wanted, saved = home / name, expected(home, name), backups / name
    # A trust-only change keeps the live tree, which a running bot may be reading.
    if live(root) != wanted:
        _replace(root, wanted, saved)
    trust(trust_request(home, name), "claude")


def _replace(root: Path, wanted: dict[str, tuple[bytes, int]], saved: Path) -> None:
    if root.exists():
        saved.parent.mkdir(parents=True, exist_ok=True, mode=OPEN)
    root.parent.mkdir(parents=True, exist_ok=True)
    # A fresh 0700 folder of this run's own, so no one reads the profile copy before it is locked.
    staging = Path(tempfile.mkdtemp(prefix=STAGING, dir=root.parent))
    try:
        for path, value in wanted.items():
            write_file(staging / path, value)
        _lock(staging, LOCKED)
        _swap(root, staging, saved, publish=bool(wanted))
    finally:
        if staging.exists():
            _lock(staging, OPEN)
            shutil.rmtree(staging)


def _swap(root: Path, staging: Path, saved: Path, *, publish: bool) -> None:
    if root.exists():
        _lock(root, OPEN)
        try:
            os.rename(root, saved)
        except OSError:
            _lock(root, LOCKED)
            raise
    if not publish:
        return
    try:
        os.rename(staging, root)
    except OSError:
        if saved.exists():
            os.rename(saved, root)
            _lock(root, LOCKED)
        raise
