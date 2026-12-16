"""Field identifiers in the tree, branch range and pull request text. Never allowlisted."""

from collections.abc import Iterator
import contextlib
import os
from pathlib import Path
import re
import stat
import subprocess
import threading
from typing import IO

from slopmeister.errors import SlopmeisterError
from slopmeister.quality import inventory

LISTING = "git ls-files -co --exclude-standard | LC_ALL=C sort"
PATTERN_VARIABLE = "SLOPMEISTER_PRIVATE_PATTERNS"
RANGE_BASE = "origin/main"
# NUL cannot occur in a commit header or a text patch, so it splits the log unambiguously.
LOG_FORMAT = "--format=%x00%h%n%an %ae%n%cn %ce%n%B%x00"
# Git shows a file with NUL in its first 8000 bytes as binary and omits its text from a patch.
GIT_BINARY_PROBE = 8000
PR_TEXT_REFUSAL = "pull request text needs a pattern file and a readable file"
BATCH_REFUSAL = "git cat-file failed"
MEMORY_REFUSAL = "range check cannot read one Git object in the available memory"


def _pattern(root: Path) -> re.Pattern[str] | None:
    selected = os.environ.get(PATTERN_VARIABLE)
    default = Path.home() / ".config/slopmeister/private-patterns"
    path = Path(selected).expanduser() if selected else default
    if selected is None and not os.path.lexists(path):
        return None
    try:
        info = path.lstat()
        if (
            not stat.S_ISREG(info.st_mode)
            or info.st_uid != os.getuid()
            or info.st_mode & 0o077
            or not info.st_mode & stat.S_IRUSR
            or path.resolve().is_relative_to(root.resolve())
        ):
            raise SlopmeisterError(
                "private identifier patterns require an owner-only file outside the repository"
            )
        patterns = [line.strip() for line in path.read_text().splitlines()]
        patterns = [line for line in patterns if line and not line.startswith("#")]
        if selected and not patterns:
            raise SlopmeisterError("private identifier patterns file is empty")
        source = "|".join(f"(?:{line})" for line in patterns)
        return re.compile(source, re.IGNORECASE) if source else None
    except OSError, UnicodeError, re.error:
        raise SlopmeisterError("cannot read or compile private identifier patterns") from None


def _lines(path: Path) -> list[str]:
    if path.is_symlink():
        return [str(path.readlink())]
    return _decode(path.read_bytes())


def _index_lines(root: Path, relative: str) -> list[str]:
    command = ["git", "-C", str(root), "cat-file", "blob", f":{relative}"]
    try:
        result = subprocess.run(command, capture_output=True, timeout=inventory.COMMAND_TIMEOUT)
    except subprocess.TimeoutExpired as error:
        raise SlopmeisterError("reading a launcher path from the Git index timed out") from error
    if result.returncode:
        raise SlopmeisterError("cannot read a launcher path from the Git index")
    return _decode(result.stdout)


def _decode(data: bytes) -> list[str]:
    encoding = "utf-16" if data.startswith((b"\xff\xfe", b"\xfe\xff")) else "utf-8"
    return data.decode(encoding, errors="replace").splitlines()


def _git(root: Path, *args: str) -> str:
    result = subprocess.run(
        ["git", "-C", str(root), *args], capture_output=True, text=True, errors="replace"
    )
    if result.returncode:
        raise SlopmeisterError(
            f"private identifier range check needs {RANGE_BASE} in a readable Git checkout"
        )
    return result.stdout


def _range(root: Path, pattern: re.Pattern[str]) -> list[str]:
    """Each commit since `origin/main` whose header, added lines or added binary blob match.

    Removed lines are skipped, because the base already published them.
    """
    base = _git(root, "merge-base", RANGE_BASE, "HEAD").strip()
    log = _git(
        root,
        "log",
        "--cc",
        "-p",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        LOG_FORMAT,
        f"{base}..HEAD",
    )
    records = log.split("\0")[1:]
    found = []
    for header, patch in zip(records[::2], records[1::2], strict=True):
        short, _, text = header.partition("\n")
        added = [line for line in patch.splitlines() if not line.startswith("-")]
        if any(pattern.search(line) for line in (text, *added)):
            found.append(f"commit:{short}: field identifier")
    found += [hit for hit in _binary_blobs(root, base, pattern) if hit not in found]
    if pattern.search(_git(root, "branch", "--show-current")):
        found.append("branch: field identifier")
    return found


def _binary_blobs(root: Path, base: str, pattern: re.Pattern[str]) -> list[str]:
    """The commit that adds each binary-shown blob of the range, read as the tree check reads."""
    objects = _git(root, "rev-list", "--objects", "--no-object-names", f"{base}..HEAD")
    argv = ["git", "-C", str(root), "cat-file", "--batch"]
    # Git diagnostics can quote a path that holds a term, so they never reach the output.
    with subprocess.Popen(
        argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL
    ) as batch:
        assert batch.stdout is not None
        feed = threading.Thread(target=_feed, args=(batch.stdin, objects.encode()))
        feed.start()
        try:
            names = list(_matching(batch.stdout, pattern, len(objects.split())))
        except MemoryError:
            raise SlopmeisterError(MEMORY_REFUSAL) from None
        feed.join()
    if batch.returncode:
        raise SlopmeisterError(BATCH_REFUSAL)
    hits = [f"commit:{_adding_commit(root, base, name)}: field identifier" for name in names]
    return list(dict.fromkeys(hits))


def _matching(stream: IO[bytes], pattern: re.Pattern[str], count: int) -> Iterator[str]:
    """Each blob Git shows as binary that holds a term, read one at a time, so one large file
    never shares memory with the next. A missing or short reply refuses, never passes."""
    for _ in range(count):
        header = stream.readline()
        parts = header.split()
        if len(parts) != 3:
            raise SlopmeisterError(BATCH_REFUSAL)
        name, kind, size = parts
        data = stream.read(int(size))
        if len(data) != int(size) or stream.read(1) != b"\n":
            raise SlopmeisterError(BATCH_REFUSAL)
        binary = kind == b"blob" and b"\0" in data[:GIT_BINARY_PROBE]
        if binary and any(pattern.search(line) for line in _decode(data)):
            yield name.decode()
        del data


def _feed(stream: IO[bytes], data: bytes) -> None:
    # Git that stopped early reports itself through its exit status.
    with contextlib.suppress(BrokenPipeError), stream:
        stream.write(data)


def _adding_commit(root: Path, base: str, name: str) -> str:
    """-m shows each parent's diff of a merge, so a blob first made by a merge is found too, and
    --topo-order lists the adding commit before a descendant that has an earlier date."""
    log = _git(
        root,
        "log",
        "-m",
        "--topo-order",
        "--reverse",
        "--format=%h",
        f"--find-object={name}",
        f"{base}..HEAD",
    )
    if not log.split():
        raise SlopmeisterError("range check found a private term in an object no commit adds")
    return log.split()[0]


def _pr_text(path: Path, pattern: re.Pattern[str] | None) -> list[str]:
    path = path.resolve()
    if pattern is None or not path.is_file():
        raise SlopmeisterError(PR_TEXT_REFUSAL)
    try:
        lines = _lines(path)
    except OSError:
        raise SlopmeisterError(PR_TEXT_REFUSAL) from None
    return [
        f"pr-text:{n}: field identifier" for n, line in enumerate(lines, 1) if pattern.search(line)
    ]


def findings(
    root: Path, pr_text: Path | None = None, *, paths: list[str] | None = None
) -> list[str]:
    """`path:line` for every hit, never the matched text, which would itself leak.

    The branch range, the branch name and the pull request text follow the tree.

    A path that matches is named by its position in the sorted listing instead, so the finding
    for its name or its contents never prints the name.
    """
    pattern = _pattern(root)
    pull_request = _pr_text(pr_text, pattern) if pr_text else []
    if pattern is None:
        return []
    found = []
    delivered = inventory.delivered(root)
    listed = inventory.committable(root) if paths is None else paths
    for position, relative in enumerate(sorted(delivered.union(listed)), 1):
        where = relative
        if pattern.search(relative):
            where = f"committable path #{position}"
            found.append(f"{where}: field identifier, list with: {LISTING} | sed -n {position}p")
        lines = _index_lines(root, relative) if relative in delivered else _lines(root / relative)
        for number, line in enumerate(lines, 1):
            if pattern.search(line):
                found.append(f"{where}:{number}: field identifier")
    return found + _range(root, pattern) + pull_request
