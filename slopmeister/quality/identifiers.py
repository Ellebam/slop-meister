"""Field identifiers in the tree, branch range and pull request text. Never allowlisted."""

import os
from pathlib import Path
import re
import stat
import subprocess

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
        source = "|".join(f"(?:{line})" for line in patterns)
        return re.compile(source, re.IGNORECASE) if source else None
    except OSError, UnicodeError, re.error:
        raise SlopmeisterError("cannot read or compile private identifier patterns") from None


def _lines(path: Path) -> list[str]:
    if path.is_symlink():
        return [str(path.readlink())]
    return _decode(path.read_bytes())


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
    names = _git(root, "rev-list", "--objects", "--no-object-names", f"{base}..HEAD")
    batch = subprocess.run(
        ["git", "-C", str(root), "cat-file", "--batch"], input=names.encode(), capture_output=True
    )
    if batch.returncode:
        raise SlopmeisterError("git cat-file failed")
    out, at, found = batch.stdout, 0, []
    while at < len(out):
        end = out.index(b"\n", at)
        name, kind, size = out[at:end].split()
        data = out[end + 1 : end + 1 + int(size)]
        at = end + 2 + int(size)
        if kind != b"blob" or b"\0" not in data[:GIT_BINARY_PROBE]:
            continue
        if any(pattern.search(line) for line in _decode(data)):
            adds = f"--find-object={name.decode()}"
            short = _git(root, "log", "--reverse", "--format=%h", adds, f"{base}..HEAD").split()[0]
            found.append(f"commit:{short}: field identifier")
    return found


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


def findings(root: Path, pr_text: Path | None = None) -> list[str]:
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
    for position, relative in enumerate(inventory.committable(root), 1):
        where = relative
        if pattern.search(relative):
            where = f"committable path #{position}"
            found.append(f"{where}: field identifier, list with: {LISTING} | sed -n {position}p")
        for number, line in enumerate(_lines(root / relative), 1):
            if pattern.search(line):
                found.append(f"{where}:{number}: field identifier")
    return found + _range(root, pattern) + pull_request
