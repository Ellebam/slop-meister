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
from slopmeister.quality import identifier_content, inventory

LISTING = "git ls-files -co --exclude-standard | LC_ALL=C sort"
PATTERN_VARIABLE = "SLOPMEISTER_PRIVATE_PATTERNS"
RANGE_BASE = "origin/main"
LOG_FORMAT = "--format=%x00%H %h%n%an %ae%n%cn %ce%n%B%x00"
COMMIT = re.compile(r"(?m)^\0[0-9a-f]{40,64} ")
POSTIMAGE = re.compile(r"(?m)^index [0-9a-f,]+\.\.([0-9a-f]{40,64})(?: [0-7]+)?$")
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


def _blob(root: Path, name: str) -> str:
    what = "a launcher path from the Git index" if name.startswith(":") else "a Git blob"
    command = ["git", "-C", str(root), "cat-file", "blob", name]
    try:
        result = subprocess.run(command, capture_output=True, timeout=inventory.COMMAND_TIMEOUT)
    except subprocess.TimeoutExpired as error:
        raise SlopmeisterError(f"reading {what} timed out") from error
    if result.returncode:
        raise SlopmeisterError(f"cannot read {what}")
    return identifier_content.decode(result.stdout)


def _tree_hits(root: Path, path: str, delivered: bool, pattern: re.Pattern[str]) -> Iterator[int]:
    file = root / path
    if not delivered and file.is_symlink():
        if pattern.search(str(file.readlink())):
            yield 1
        return
    text = _blob(root, f":{path}") if delivered else identifier_content.decode(file.read_bytes())
    compact = identifier_content.compact_collisions(path, text, pattern)
    for number, line in enumerate(text.splitlines(), 1):
        if line not in compact and pattern.search(line):
            yield number


def _git(root: Path, *args: str) -> str:
    result = subprocess.run(
        ["git", "-C", str(root), *args], capture_output=True, text=True, errors="replace"
    )
    if result.returncode:
        raise SlopmeisterError(
            f"private identifier range check needs {RANGE_BASE} in a readable Git checkout"
        )
    return result.stdout


def _patch_hit(root: Path, header: str, patch: str, pattern: re.Pattern[str]) -> bool:
    # Read the full postimage only on a hit. A hunk can start inside a comment or literal.
    if any(pattern.search(line) for line in header.splitlines() if not line.startswith("-")):
        return True
    # Git quotes unchanged source in hunk headers. The partition consumed the first @@.
    hits = [
        line
        for line in patch.splitlines()[1:]
        if not line.startswith(("-", "@@")) and pattern.search(line)
    ]
    if not hits:
        return False
    index = POSTIMAGE.search(header)
    if not index or re.search(r"(?m) (?:120000|160000)$", header):
        return True
    path = header.rpartition("\n+++ ")[2].rstrip('\t"')
    text = _blob(root, index[1])
    compact = identifier_content.compact_collisions(path, text, pattern)
    return bool(text) and any(line.removeprefix("+") not in compact for line in hits)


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
        "-U0",
        "--full-index",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        LOG_FORMAT,
        f"{base}..HEAD",
    )
    found = []
    hidden: set[str] = set()
    for record in COMMIT.split(log)[1:]:
        header, _, patch = record.partition("\0")
        short, _, text = header.partition("\n")
        hit = bool(pattern.search(text))
        for diff in re.split(r"(?m)(?=^diff )", patch):
            header, _, hunks = diff.partition("\n@@")
            # Git can hide text with -diff and put mode lines after the index in a merge.
            if "\nBinary files " in header and (index := POSTIMAGE.search(header)):
                hidden.add(index[1])
            if not hit and _patch_hit(root, header, hunks, pattern):
                hit = True
        if hit:
            found.append(f"commit:{short}: field identifier")
    found += [hit for hit in _binary_blobs(root, base, pattern, hidden) if hit not in found]
    if pattern.search(_git(root, "branch", "--show-current")):
        found.append("branch: field identifier")
    return found


def _binary_blobs(root: Path, base: str, pattern: re.Pattern[str], hidden: set[str]) -> list[str]:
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
            names = list(_matching(batch.stdout, pattern, len(objects.split()), hidden))
        except MemoryError:
            raise SlopmeisterError(MEMORY_REFUSAL) from None
        feed.join()
    if batch.returncode:
        raise SlopmeisterError(BATCH_REFUSAL)
    hits = [f"commit:{_adding_commit(root, base, name)}: field identifier" for name in names]
    return list(dict.fromkeys(hits))


def _matching(
    stream: IO[bytes], pattern: re.Pattern[str], count: int, hidden: set[str]
) -> Iterator[str]:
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
        binary = kind == b"blob" and (
            name.decode() in hidden or b"\0" in data[: identifier_content.BINARY_PROBE]
        )
        if binary and any(
            pattern.search(line) for line in identifier_content.decode(data).splitlines()
        ):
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
        lines = identifier_content.decode(path.read_bytes(), text_only=True).splitlines()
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
        for number in _tree_hits(root, relative, relative in delivered, pattern):
            found.append(f"{where}:{number}: field identifier")
    return found + _range(root, pattern) + pull_request
