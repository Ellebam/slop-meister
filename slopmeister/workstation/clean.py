"""`slopmeister workstation clean`: list agent leftovers with their sizes, remove them with --apply.

It never touches Docker volumes or images, repositories, the vault or other application data."""

from collections.abc import Callable
from contextlib import suppress
from dataclasses import dataclass
from functools import partial
import json
import os
from pathlib import Path
import subprocess
import time

from slopmeister import paths
from slopmeister.removal import remove_tree
from slopmeister.review import runs
from slopmeister.slots import allocation
from slopmeister.threads.occupants import printable

HOUR = 3600
# A check run without any record names no workspace. Its guide and evidence stay a week.
RECORDLESS_AGE = 7 * 24 * HOUR
# A failing launch may still write its logs, and the operator may still diagnose them.
FAILED_LAUNCH_AGE = 24 * HOUR
# Chromium creates its code-sign copy just before it starts the browser from it.
CHROME_COPY_AGE = HOUR
# The timing report still reads these two records of a retired spine-test run.
SPINE_RECORDS = {"run.json", "result.json"}
DOCKER_TIMEOUT = 600


@dataclass
class Leftover:
    kind: str
    where: str
    size: str
    remove: Callable[[], object] | None
    kept: str = ""


def clean(apply: bool) -> int:
    now, failed = time.time(), 0
    candidates, found = {}, []
    for run in sorted(runs.listing()):
        try:
            target = _check_target(run, now)
        except (OSError, ValueError) as error:
            unreadable = f"owner record unreadable: {error}"
            found.append(Leftover("check run", str(run), "", None, unreadable))
            continue
        if target is not None:
            candidates[run] = target
    with runs.held(list(candidates)) as (kept, census):
        for run, target in candidates.items():
            kind = "check run" if target == run else "check run checkout"
            remove = partial(remove_tree, target)
            found.append(Leftover(kind, str(target), _size(target), remove, kept.get(run, "")))
        found += [*_spine_tests(), *_failed_launches(now), *_chrome_copies(census, now), *_docker()]
        for item in found:
            failed += _settle(item, apply)
    marked = sum(1 for item in found if item.remove and not item.kept)
    if apply:
        print(f"Removed {marked - failed} leftover(s), {failed} failed.")
    else:
        print(f"Nothing removed. {marked} leftover(s) marked remove go with --apply.")
    return 1 if failed else 0


def _check_target(run: Path, now: float) -> Path | None:
    """The whole run once its workspace is gone, otherwise only its checkout."""
    named, checkout = runs.workspace(run), run / "checkout"
    if named:
        whole = not Path(os.fsdecode(named)).exists()
    else:
        whole = now - run.lstat().st_mtime > RECORDLESS_AGE
    return run if whole else checkout if os.path.lexists(checkout) else None


def _settle(item: Leftover, apply: bool) -> int:
    where = printable(item.where)
    line = f"{item.size:>10}  {item.kind}  {where}"
    if item.kept or item.remove is None:
        print(f"keep    {line}  ({printable(item.kept)})")
        return 0
    if not apply:
        print(f"remove  {line}")
        return 0
    try:
        item.remove()
    except (OSError, subprocess.SubprocessError) as error:
        print(f"failed  {line}  ({printable(str(error))})")
        return 1
    print(f"removed {line}")
    return 0


def _bytes(path: Path) -> int:
    """Bytes on disk, never following a link."""
    total = 0
    for directory, names, files in os.walk(path):
        for name in (*names, *files):
            with suppress(OSError):
                total += os.lstat(os.path.join(directory, name)).st_blocks * 512
    with suppress(OSError):
        total += path.lstat().st_blocks * 512
    return total


def _human(count: float) -> str:
    for unit in ("B", "kB", "MB", "GB"):
        if count < 1000:
            return f"{count:.0f} {unit}" if unit == "B" else f"{count:.1f} {unit}"
        count /= 1000
    return f"{count:.1f} TB"


def _size(path: Path) -> str:
    return _human(_bytes(path))


def _spine_tests() -> list[Leftover]:
    found = []
    for run in sorted((runs.state() / "spine-tests").glob("run-*")):
        if run.is_symlink() or not run.is_dir():
            continue
        extra = [entry for entry in sorted(run.iterdir()) if entry.name not in SPINE_RECORDS]
        if extra:
            size = _human(sum(_bytes(entry) for entry in extra))
            found.append(Leftover("spine-test artifacts", str(run), size, partial(_remove, extra)))
    return found


def _remove(entries: list[Path]) -> None:
    for entry in entries:
        if entry.is_dir() and not entry.is_symlink():
            remove_tree(entry)
        else:
            entry.unlink()


def _failed_launches(now: float) -> list[Leftover]:
    found = []
    for folder in sorted(allocation.state_path().glob("*.failed-*")):
        if folder.is_symlink() or not folder.is_dir():
            continue
        young = now - folder.lstat().st_mtime < FAILED_LAUNCH_AGE
        kept = "younger than 24 hours" if young else ""
        remove = partial(remove_tree, folder)
        found.append(Leftover("failed slot launch logs", str(folder), _size(folder), remove, kept))
    return found


def _chrome_copies(census: runs.Census, now: float) -> list[Leftover]:
    if paths.platform() != "darwin":
        return []
    kind = "Chrome code-sign copy"
    try:
        temp = subprocess.run(
            ["getconf", "DARWIN_USER_TEMP_DIR"], capture_output=True, text=True, timeout=60,
            check=True,
        ).stdout.strip()  # fmt: skip
    except (OSError, subprocess.SubprocessError) as error:
        return [Leftover(kind, "", "", None, f"unknown: {error}")]
    # Chromium keeps its copies in the per-user folder that macOS clears at boot.
    root = (Path(temp).parent / "X").resolve()
    found = []
    for copy in sorted(root.glob("*.code_sign_clone/code_sign_clone.*")):
        if copy.is_symlink() or not copy.is_dir():
            continue
        young = now - copy.lstat().st_mtime < CHROME_COPY_AGE
        kept = "younger than 1 hour" if young else census.busy(copy)
        found.append(Leftover(kind, str(copy), _size(copy), partial(remove_tree, copy), kept))
    return found


def _docker() -> list[Leftover]:
    kind = "Docker build cache"
    try:
        endpoint = _run_docker("context", "inspect", "--format", "{{.Endpoints.docker.Host}}")
        local = (endpoint := endpoint.strip()).startswith("unix://")
        table = _run_docker("-H", endpoint, "system", "df", "--format", "json") if local else ""
        rows = [json.loads(line) for line in table.splitlines() if line.strip()]
    except FileNotFoundError:
        return []  # No Docker on this machine.
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        return [Leftover(kind, "", "", None, f"unknown: {error}")]
    if not local:
        return [Leftover(kind, endpoint, "", None, "remote Docker endpoint, not this machine")]
    cache = [row for row in rows if isinstance(row, dict) and row.get("Type") == "Build Cache"]
    size = str(cache[0].get("Reclaimable", "")).split(" ")[0] if cache else ""
    # --all matches the reclaimable size docker system df shows, plain prune keeps unused cache.
    # Without BuildKit the CLI prunes the Engine on this endpoint, never a selected buildx builder.
    prune = partial(
        _run_docker, "-H", endpoint, "builder", "prune", "--all", "--force", engine=True
    )
    return [] if size in {"", "0B"} else [Leftover(kind, endpoint, size, prune)]


def _run_docker(*args: str, engine: bool = False) -> str:
    env = {**os.environ, "DOCKER_BUILDKIT": "0"} if engine else None
    result = subprocess.run(
        ["docker", *args], capture_output=True, text=True, timeout=DOCKER_TIMEOUT, check=True,
        env=env,
    )  # fmt: skip
    return result.stdout
