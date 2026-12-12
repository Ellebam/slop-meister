"""File length, document words, always-loaded words and nesting depth. Ruff owns complexity."""

import ast
from dataclasses import dataclass
from pathlib import Path

from slopmeister.errors import SlopmeisterError
from slopmeister.install.roles import BYPASS, TERMINAL_INPUT
from slopmeister.quality.inventory import Source

HARD_MAX_LINES = 400
DOCUMENT_WORDS = 2000
NESTING_DEPTH = 3
NESTING_NODES = (ast.If, ast.For, ast.While, ast.With, ast.Try, ast.Match)
SCOPE_NODES = (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef, ast.Lambda)
BODY_NODES = (
    ast.Module,
    ast.Interactive,
    ast.FunctionDef,
    ast.AsyncFunctionDef,
    ast.ClassDef,
    ast.With,
    ast.AsyncWith,
    ast.ExceptHandler,
    ast.match_case,
)
BRANCH_NODES = (ast.If, ast.For, ast.AsyncFor, ast.While)
TRY_NODES = (ast.Try, ast.TryStar)
PASSTHROUGH_NODES = (ast.AsyncFor, ast.AsyncWith, ast.TryStar, ast.ExceptHandler, ast.match_case)
# Every session and bot loads these renders on every turn. A launched session also receives the
# installer's role text after its plot, so a plot is counted with it.
TOOLS = ("claude", "codex")
GLOBAL_RENDERS = ("CLAUDE.md", "AGENTS.md")
BOTS = "dist/orca/bots"
ROLE_WORDS = len((TERMINAL_INPUT + "\n" + BYPASS).split())


@dataclass(frozen=True)
class Violation:
    path: str
    line: int
    metric: str
    symbol: str
    value: int
    limit: int

    def render(self) -> str:
        return f"{self.path}:{self.line}: {self.metric} {self.symbol} {self.value} > {self.limit}"


def block_children(node: ast.AST) -> list[ast.AST]:
    """Direct statement-block children of a compound AST node, skipping pure expressions."""
    if isinstance(node, BODY_NODES):
        return list(node.body)
    if isinstance(node, BRANCH_NODES):
        return [*node.body, *node.orelse]
    if isinstance(node, TRY_NODES):
        return [*node.body, *node.handlers, *node.orelse, *node.finalbody]
    return list(node.cases) if isinstance(node, ast.Match) else []


def depth_of(node: ast.AST, current: int = 0) -> int:
    deepest = current
    for child in block_children(node):
        if isinstance(child, SCOPE_NODES):
            continue
        step = 1 if isinstance(child, NESTING_NODES) else 0
        if step or isinstance(child, PASSTHROUGH_NODES):
            deepest = max(deepest, depth_of(child, current + step))
    return deepest


def _functions(tree: ast.AST) -> list[ast.FunctionDef | ast.AsyncFunctionDef]:
    found: list[ast.FunctionDef | ast.AsyncFunctionDef] = []
    stack = list(reversed(block_children(tree)))
    while stack:
        node = stack.pop()
        if isinstance(node, ast.FunctionDef | ast.AsyncFunctionDef):
            found.append(node)
        children = block_children(node)
        if children:
            stack.extend(reversed(children))
    return found


def python_violations(
    source: Source,
    relative: str,
    *,
    text: str | None = None,
    tree: ast.Module | None = None,
) -> list[Violation]:
    content = source.path.read_text() if text is None else text
    if tree is None:
        try:
            tree = ast.parse(content)
        except SyntaxError as error:
            return [Violation(relative, error.lineno or 1, "syntax", error.msg, 1, 0)]
    found = []
    lines = len(content.splitlines())
    if lines > HARD_MAX_LINES:
        found.append(Violation(relative, 1, "file_lines", "__file__", lines, HARD_MAX_LINES))
    for node in _functions(tree):
        depth = depth_of(node)
        if depth > NESTING_DEPTH:
            found.append(
                Violation(relative, node.lineno, "nesting_depth", node.name, depth, NESTING_DEPTH)
            )
    return found


def measure(source: Source, root: Path) -> list[Violation]:
    relative = str(source.path.relative_to(root))
    if source.language == "python":
        return python_violations(source, relative)
    text = source.path.read_text()
    lines = len(text.splitlines())
    found = []
    if source.language != "document" and lines > HARD_MAX_LINES:
        found.append(Violation(relative, 1, "file_lines", "__file__", lines, HARD_MAX_LINES))
    parts = Path(relative).parts
    skill = parts[-1] == "SKILL.md" and (
        len(parts) == 4
        and parts[:2] == ("src", "skills")
        or len(parts) == 5
        and parts[0] == "plots"
        and parts[2] == "skills"
    )
    if source.language == "document" or skill:
        words = len(text.split())
        if words > DOCUMENT_WORDS:
            found.append(
                Violation(relative, 1, "document_words", "__file__", words, DOCUMENT_WORDS)
            )
    return found


def _entries(root: Path, relative: str) -> list[Path]:
    """List one fixed render directory after refusing a link at or inside it.

    Errors name only this fixed directory. A name read inside a link can lie outside the checkout,
    where the identifier check never saw it.
    """
    path = root / relative
    if path.is_symlink() or path.exists() and not path.is_dir():
        raise SlopmeisterError(f"{relative}: always-loaded render directory is a link or a file")
    entries = sorted(path.iterdir()) if path.exists() else []
    if any(entry.is_symlink() for entry in entries):
        raise SlopmeisterError(f"{relative}: holds a symlinked always-loaded render")
    return entries


def _renders(root: Path) -> list[tuple[str, Path, int]]:
    """Each render with its fixed directory and the role words its session also loads."""
    _entries(root, "dist")
    found = []
    for tool in TOOLS:
        home, plots = f"dist/{tool}", f"dist/{tool}/plots"
        found += [(home, path, 0) for path in _entries(root, home) if path.name in GLOBAL_RENDERS]
        found += [(plots, md, ROLE_WORDS) for md in _entries(root, plots) if md.suffix == ".md"]
    _entries(root, "dist/orca")
    return found + [(BOTS, job / "SOUL.md", 0) for job in _entries(root, BOTS)]


def loaded_violations(root: Path) -> list[Violation]:
    found = []
    for directory, path, extra in sorted(_renders(root)):
        if path.is_symlink():
            raise SlopmeisterError(f"{directory}: holds a symlinked always-loaded render")
        if not path.is_file():
            raise SlopmeisterError(f"{directory}: holds a render that is not a regular file")
        words = len(path.read_text().split()) + extra
        if words > DOCUMENT_WORDS:
            relative = str(path.relative_to(root))
            found.append(Violation(relative, 1, "loaded_words", "__file__", words, DOCUMENT_WORDS))
    return found
