"""Every Claude start resolves the account Orca selected, so a switch reaches each later start."""

import ast
from pathlib import Path
import re

import pytest

ROOT = Path(__file__).resolve().parents[3]
PYTHON = ("slopmeister", "tests/live", "src", "plots")
# Calls and attributes that carry the account the resolver in slopmeister/paths.py chose.
RESOLVED = {"claude_env", "claude_store", "claude_root", "claude_child_env", "claude_environment"}
TOOLS = {"claude", "codex", "opencode", "agy"}
# A command word or option, unlike a file name such as CLAUDE.md beside the tool name.
ARGUMENT = re.compile(r"-.*|[a-z][a-z-]*")
# Functions that start Claude without resolving the account, each with the function that runs
# their argv and must resolve it, or None for a probe that reads no account.
EXCEPTIONS = {
    "slopmeister/dispatch/command.py:_claude": "slopmeister/dispatch/cli.py:_trust",
    "slopmeister/launch/native_check.py:_argv": "slopmeister/launch/native_check.py:_environment",
    "slopmeister/launch/native_check.py:_version": None,
    "slopmeister/launch/target.py:binaries": "slopmeister/launch/command.py:line",
    "slopmeister/review/command.py:_claude_command": "slopmeister/review/run.py:_child_env",
    "slopmeister/review/council.py:member_command": "slopmeister/review/council.py:convene",
    "slopmeister/threads/census/questions.py:_version": None,
}
# Calls that take the argv first, so subprocess.run("claude") starts Claude.
PROCESS = {"run", "Popen", "call", "check_call", "check_output"}
SHELL = re.compile(r"(^|[\s;&|(`\"'])claude(\s|$)")


def _is_which(node: ast.AST) -> bool:
    return (
        isinstance(node, ast.Call)
        and getattr(node.func, "attr", getattr(node.func, "id", "")) == "which"
        and bool(node.args)
        and isinstance(node.args[0], ast.Constant)
        and node.args[0].value == "claude"
    )


def _bound(tree: ast.Module) -> set[str]:
    """Module names that hold the Claude command, such as CLAUDE = shutil.which("claude")."""
    names = set()
    for node in tree.body:
        if isinstance(node, ast.Assign) and (
            _is_which(node.value)
            or (isinstance(node.value, ast.Constant) and node.value.value == "claude")
        ):
            names |= {target.id for target in node.targets if isinstance(target, ast.Name)}
    return names


def _command(node: ast.AST, bound: set[str]) -> bool:
    """A reference that names the Claude executable rather than the tool."""
    if isinstance(node, ast.Name):
        return node.id in bound
    if isinstance(node, ast.Attribute):
        return node.attr == "claude_bin"
    return _is_which(node)


def _argument(second: ast.AST, listed: bool) -> bool:
    """Whether the element after the Claude command is an argument rather than another name."""
    # Arguments built at run time, such as ["claude", *argv], still start Claude. A call such as
    # trusted("claude", path) names the tool, not the command.
    if isinstance(second, ast.Starred) or (listed and not isinstance(second, ast.Constant)):
        return True
    return (
        isinstance(second, ast.Constant)
        and isinstance(second.value, str)
        and second.value not in TOOLS
        and bool(ARGUMENT.fullmatch(second.value))
    )


def _starts(node: ast.AST, bound: set[str]) -> bool:
    if _is_which(node) or (
        isinstance(node, ast.Attribute)
        and node.attr == "claude_bin"
        and isinstance(node.ctx, ast.Load)
    ):
        return True
    listed = isinstance(node, (ast.List, ast.Tuple))
    items = node.elts if listed else []
    if isinstance(node, ast.Call):
        items = node.args or [word.value for word in node.keywords if word.arg == "args"]
    if len(items) == 1:
        return isinstance(node, ast.Call) and _bare(node, items[0], bound)
    return len(items) > 1 and _named(items[0], bound) and _argument(items[1], listed)


def _bare(call: ast.Call, argv: ast.AST, bound: set[str]) -> bool:
    """A call whose argv is the bare command, such as subprocess.run(["claude"]) or
    subprocess.run("claude")."""
    if isinstance(argv, (ast.List, ast.Tuple)):
        return len(argv.elts) == 1 and _named(argv.elts[0], bound)
    callee = getattr(call.func, "attr", getattr(call.func, "id", ""))
    return callee in PROCESS and _named(argv, bound)


def _named(first: ast.AST, bound: set[str]) -> bool:
    return _command(first, bound) or (isinstance(first, ast.Constant) and first.value == "claude")


def _resolves(function: ast.AST) -> bool:
    return any(
        getattr(node, "id", getattr(node, "attr", None)) in RESOLVED for node in ast.walk(function)
    )


def violations(source: str | ast.Module, relative: str) -> dict[str, bool]:
    """Each function with a Claude start, and whether it resolves the account for its one start."""
    tree = ast.parse(source) if isinstance(source, str) else source
    bound = _bound(tree)
    starts: dict[str, int] = {}
    found: dict[str, bool] = {}

    def visit(node: ast.AST, owner: ast.AST | None) -> None:
        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
            owner = node
        elif owner is None and node in tree.body:
            # A statement outside any function, such as an `if __name__ == "__main__"` block. A
            # module name bound to the command, such as CLAUDE = shutil.which("claude"), starts
            # nothing, its uses do.
            if isinstance(node, ast.Assign) and _is_which(node.value):
                return
            owner = node
        elif owner is not None and _starts(node, bound):
            name = f"{relative}:{getattr(owner, 'name', '<module>')}"
            starts[name] = starts.get(name, 0) + 1
            # One resolved environment proves nothing about a second start beside it.
            found[name] = starts[name] == 1 and _resolves(owner)
            return
        for child in ast.iter_child_nodes(node):
            # Decorators run at import, so a parametrize list there is no start.
            if (
                isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef))
                and child in node.decorator_list
            ):
                continue
            visit(child, owner)

    visit(tree, None)
    return found


def _files(folder: str, pattern: str = "*") -> list[Path]:
    # Unit tests start no process, so the tree is walked instead of listed through Git.
    return [
        path
        for path in sorted((ROOT / folder).rglob(pattern))
        if path.is_file() and "__pycache__" not in path.parts
    ]


def resolving(tree: ast.Module, relative: str) -> set[str]:
    """Every function in the module that resolves the account."""
    return {
        f"{relative}:{node.name}"
        for node in ast.walk(tree)
        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)) and _resolves(node)
    }


def _scan() -> tuple[dict[str, bool], set[str]]:
    found: dict[str, bool] = {}
    resolved: set[str] = set()
    for path in (path for folder in PYTHON for path in _files(folder, "*.py")):
        source, relative = path.read_text(), str(path.relative_to(ROOT))
        # Parsing every module is too slow for a unit test, and a module that never names
        # claude can neither start it nor resolve its account.
        if "claude" not in source:
            continue
        tree = ast.parse(source)
        found |= violations(tree, relative)
        resolved |= resolving(tree, relative)
    return found, resolved


def test_every_claude_start_resolves_the_selected_account():
    """Bug: a new Claude start inherits whatever account its parent had, not Orca's selection."""
    found, resolved = _scan()
    bypass = sorted(name for name, ok in found.items() if not ok and name not in EXCEPTIONS)
    assert bypass == [], "resolve the account with paths.claude_env, or list a reviewed exception"
    stale = sorted(name for name in EXCEPTIONS if name not in found)
    assert stale == [], "these exceptions no longer start Claude, remove them"
    runners = {runner for runner in EXCEPTIONS.values() if runner}
    assert sorted(runners - resolved) == [], "the function that runs an argv must resolve it"


def test_no_script_or_task_starts_claude():
    """Bug: a shell start skips the Python resolver and runs on the parent's account."""
    scripts = [ROOT / "Taskfile.yml", *_files("taskfiles", "*.yml")]
    for path in (path for folder in ("plots", "src") for path in _files(folder)):
        head = path.read_bytes()[:64]
        if path.suffix == ".sh" or (head.startswith(b"#!") and re.search(rb"sh\b", head)):
            scripts.append(path)
    assert scripts
    starts = [
        f"{path.relative_to(ROOT)}:{number}"
        for path in scripts
        for number, line in enumerate(path.read_text().splitlines(), 1)
        if SHELL.search(line.split("#", 1)[0])
    ]
    assert starts == []


BYPASS = """
import shutil
import subprocess
from slopmeister import paths

def resolved(cwd):
    subprocess.run(["claude", "-p", "x"], env=paths.claude_env(cwd))

def inherited():
    subprocess.run([shutil.which("claude"), "-p", "x"])

def second_start(cwd):
    subprocess.run(["claude", "-p", "x"], env=paths.claude_env(cwd))
    subprocess.run(["claude", "-p", "y"])

def starred(argv):
    subprocess.run(["claude", *argv])

def variable(prompt):
    subprocess.run(("claude", prompt))

def tool_call(path):
    return trusted("claude", path)

def tool_names():
    return [("claude", "CLAUDE.md"), ("claude", True), ["claude", "codex"]]

def bare():
    subprocess.run(["claude"])

def keyword():
    subprocess.run(args=["claude"])

def string():
    subprocess.run("claude", check=True)

if __name__ == "__main__":
    subprocess.run(["claude", "auth", "status"])
"""


def test_the_guard_flags_a_bypass_beside_a_resolved_start():
    """Bug: one resolved start in a module or function hides a second start beside it."""
    assert violations(BYPASS, "m.py") == {
        "m.py:resolved": True,
        "m.py:inherited": False,
        "m.py:second_start": False,
        "m.py:starred": False,
        "m.py:variable": False,
        "m.py:bare": False,
        "m.py:keyword": False,
        "m.py:string": False,
        "m.py:<module>": False,
    }


@pytest.mark.parametrize("tool", ["claude", "codex"])
def test_a_parametrized_tool_name_is_no_start(tool):
    """Bug: the guard reads a tool list in a decorator as a Claude command."""
    source = '@pytest.mark.parametrize("tool", ["claude", "codex"])\ndef t(tool): pass\n'
    assert violations(source, "t.py") == {}
    assert tool in TOOLS
