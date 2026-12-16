"""Which files are handwritten, generated or data. Everything else here works on this list."""

from dataclasses import dataclass
from fnmatch import fnmatch
from pathlib import Path
import subprocess

from slopmeister.errors import SlopmeisterError
from slopmeister.install.preflight import ROOTS

COMMAND_TIMEOUT = 30
PYTHON = (
    "slopmeister/**/*.py",
    "tests/**/*.py",
    "scripts/**/*.py",
    "src/**/*.py",
    "plots/**/*.py",
    "host/**/*.py",
    "bin/slopmeister",
)
BASH = ("scripts/**/*.sh", "src/**/*.sh", "plots/**/*.sh", "plots/*/bin/*", "host/**/*.sh")
SOURCE = (
    "slopmeister/**",
    "tests/**",
    "bin/**",
    "scripts/**",
    "src/**",
    "plots/**",
    "host/ansible/**",
    "host/home-assistant/config/**",
)
GENERATED = ("dist/**",)
DATA = ("tests/data/**", "plots/**/fixtures/**")
IGNORED = (".venv/**", "**/__pycache__/**", "**/node_modules/**", "tmp/**")


@dataclass(frozen=True)
class Source:
    path: Path
    language: str


def _matches(relative: str, patterns: tuple[str, ...]) -> bool:
    return any(
        fnmatch(relative, pattern) or fnmatch(relative, pattern.replace("**/", ""))
        for pattern in patterns
    )


def _listing(root: Path, *args: str) -> list[str]:
    command = ["git", "-C", str(root), "ls-files", "-z", *args]
    try:
        listing = subprocess.run(
            command, capture_output=True, text=True, check=False, timeout=COMMAND_TIMEOUT
        )
    except subprocess.TimeoutExpired as error:
        raise SlopmeisterError("git ls-files inventory timed out") from error
    if listing.returncode:
        raise SlopmeisterError(
            f"git ls-files failed: {listing.stderr.strip() or listing.returncode}"
        )
    return listing.stdout.split("\0")


def delivered(root: Path) -> set[str]:
    """Only marked paths under the launcher's configuration roots carry local copies."""
    if not (root / ".git").exists():
        return set()
    return {s[2:] for s in _listing(root, "-t", *ROOTS) if s.startswith("S ")}


def committable(root: Path) -> list[str]:
    """Tracked and untracked-but-not-ignored paths present in the tree, links included."""
    if not (root / ".git").exists():
        found = (p for p in root.rglob("*") if p.is_file() or p.is_symlink())
        return sorted(str(p.relative_to(root)) for p in found)
    # A tracked file deleted or moved in the working tree is not a source any more.
    names = _listing(root, "-co", "--exclude-standard")
    return sorted(n for n in names if n and ((root / n).is_file() or (root / n).is_symlink()))


def tracked(root: Path, *, paths: list[str] | None = None) -> list[str]:
    """Tracked and untracked-but-not-ignored files, so a new file is judged before commit."""
    listed = committable(root) if paths is None else paths
    return [n for n in listed if (root / n).is_file()]


KINDS = (
    ("ignored", IGNORED),
    ("generated", GENERATED),
    ("data", DATA),
    ("python", PYTHON),
    ("bash", BASH),
    ("source", SOURCE),
)


def classify(relative: str) -> str:
    """Data and generated files take precedence over runtime file patterns."""
    path = Path(relative)
    if (
        relative in ("README.md", "host/README.md")
        or path.parent == Path("docs")
        and path.suffix == ".md"
    ):
        return "document"
    return next((kind for kind, patterns in KINDS if _matches(relative, patterns)), "other")


def sources(root: Path, *, paths: list[str] | None = None) -> list[Source]:
    """Handwritten runtime code and executable instructions governed by the budgets."""
    found = []
    for relative in tracked(root, paths=paths):
        kind = classify(relative)
        if kind in ("python", "bash", "source", "document"):
            found.append(Source(root / relative, kind))
    return found


def summary(root: Path, *, paths: list[str] | None = None) -> dict[str, int]:
    counts: dict[str, int] = {}
    for relative in tracked(root, paths=paths):
        kind = classify(relative)
        counts[kind] = counts.get(kind, 0) + 1
    return dict(sorted(counts.items()))
