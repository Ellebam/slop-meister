"""Catalog schema validation and skill/task drift guard for src/workstation-tools.toml."""

import ast
from pathlib import Path
import re

import pytest
import yaml

from slopmeister import paths
from slopmeister.errors import SlopmeisterError
from slopmeister.workstation import doctor, host, tools

# POSIX shell syntax, builtins and standard coreutils that are not separate workstation tools.
SHELL_BUILTINS = frozenset({
    "if", "then", "else", "elif", "fi", "for", "do", "done", "while", "until", "case", "esac",
    "in", "function", "select", "time", "coproc", "break", "continue", "echo", "printf", "test",
    "[", "[[", "cd", "pwd", "export", "unset", "set", "trap", "local", "readonly", "declare",
    "typeset", "shift", "read", "source", ".", "exec", "eval", "exit", "return", "true", "false",
    "command", "builtin", "type", "hash", "umask", "wait", "sh", "bash", "env", "nohup", "mkdir",
    "rmdir", "cp", "mv", "rm", "ln", "ls", "cat", "head", "tail", "wc", "grep", "egrep", "fgrep",
    "awk", "sed", "sort", "uniq", "cut", "tr", "xargs", "find", "chmod", "chown", "touch", "tee",
    "mktemp", "date", "dirname", "basename", "realpath", "readlink", "stat", "du", "df", "diff",
    "cmp", "comm", "sleep", "kill", "pkill", "ps", "id", "uname", "which", "whoami", "hostname",
    "tar", "gzip", "gunzip",
})  # fmt: skip
# Repository-installed wrappers, internal subcommands and OS package/utility built-ins.
INTERNAL_AND_OS_HELPERS = frozenset({
    "slopmeister-vault", "slopmeister-drive-sync", "slopmeister-prompt", "notify-send",
    "osascript", "apt", "apt-get", "dpkg-query", "brew", "defaults", "launchctl", "screencapture",
    "account-resume", "candidate", "check", "claims", "click", "dialog-dismiss", "key", "list",
    "orchestration", "pickup", "post", "repo", "repository", "review", "run", "screenshot",
    "send", "start", "stop", "takeover", "terminal", "text", "type-text", "withdraw",
    "workspace-remove",
})  # fmt: skip
COMMAND_PREFIXES = ("sudo", "env", "xargs", "command", "!", "then", "do", "else")
ENV_ASSIGN = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*=")
COMMAND_NAME = re.compile(r"^[a-zA-Z][a-zA-Z0-9._-]*$")
HEREDOC = re.compile(r"""<<-?\s*["']?([A-Za-z_][A-Za-z0-9_]*)["']?""")
SUBSHELL_CMD = re.compile(r"\$\(([^()]+)\)")
INLINE_CUE = re.compile(r"(?:^|[\s(])(?:[Rr]un|[Uu]se|[Vv]ia|[Tt]hrough|[Uu]sing)\s+$")
RUN_CUE = re.compile(r"(?:^|[\s(])[Rr]un\s+$")
INLINE_BACKTICK = re.compile(r"(?:^|[\s(])`([^`\n]+)`")


def _strip_heredocs(block: str) -> str:
    kept: list[str] = []
    delimiter: str | None = None
    for line in block.splitlines():
        if delimiter is not None:
            if line.strip() == delimiter:
                delimiter = None
            continue
        if match := HEREDOC.search(line):
            delimiter = match.group(1)
        kept.append(line)
    return "\n".join(kept)


def _strip_prefixes(tokens: list[str]) -> list[str]:
    while tokens and (ENV_ASSIGN.match(tokens[0]) or tokens[0] in COMMAND_PREFIXES):
        token = tokens.pop(0)
        if token in ("sudo", "env", "xargs", "command"):
            while tokens and tokens[0].startswith("-"):
                tokens.pop(0)
    return tokens


def _commands_from_fragment(fragment: str, local_funcs: set[str]) -> set[str]:
    found: set[str] = set()
    for part in re.split(r"\|\||&&|[|;]", fragment):
        tokens = _strip_prefixes(part.strip().lstrip("(").strip().split())
        if not tokens:
            continue
        first = tokens[0].strip("\"'();")
        if not first or "/" in first or not COMMAND_NAME.match(first):
            continue
        if first not in SHELL_BUILTINS and first not in local_funcs:
            found.add(first)
    return found


def extract_shell_commands(block: str) -> set[str]:
    """Return external command names invoked in a shell snippet."""
    cleaned = _strip_heredocs(block)
    cleaned = "\n".join(line for line in cleaned.splitlines() if not line.lstrip().startswith("#"))
    cleaned = re.sub(r"'[^']*'", " '' ", cleaned)
    cleaned = re.sub(r"\\\n\s*", " ", cleaned)
    cleaned = re.sub(r"\{\{[^}]*\}\}", " ", cleaned)
    local_funcs = set(re.findall(r"(?m)^\s*([a-zA-Z_][a-zA-Z0-9_-]*)\s*\(\)\s*\{", cleaned))
    found: set[str] = set()
    for raw in cleaned.splitlines():
        line = re.sub(r"(?:^|\s)#.*$", "", raw.strip()).strip()
        if not line or line.startswith("}"):
            continue
        if re.match(r"^[^()]+?\)\s*", line):
            line = re.sub(r"^[^()]+?\)\s*", "", line).strip()
        while match := SUBSHELL_CMD.search(line):
            found.update(_commands_from_fragment(match.group(1), local_funcs))
            line = line[: match.start()] + "''" + line[match.end() :]
        found.update(_commands_from_fragment(line, local_funcs))
    return found


def fenced_shell_blocks(markdown: str) -> list[str]:
    blocks: list[str] = []
    current: list[str] | None = None
    for line in markdown.splitlines():
        stripped = line.strip()
        if current is None:
            if stripped in ("```bash", "```sh", "```zsh"):
                current = []
        elif stripped == "```":
            blocks.append("\n".join(current))
            current = None
        else:
            current.append(line)
    return blocks


def inline_skill_commands(markdown: str) -> set[str]:
    """Extract executable inline backtick commands from Markdown outside fenced blocks."""
    without_fences = re.sub(r"```.*?```", "", markdown, flags=re.S)
    found: set[str] = set()
    for match in INLINE_BACKTICK.finditer(without_fences):
        span = match.group(1).strip()
        if " = " in span or "|" in span.split()[-1]:
            continue
        tokens = span.split()
        first = tokens[0]
        if not re.match(r"^[a-z][a-z0-9._-]*$", first) or first.endswith(".py"):
            continue
        prefix = without_fences[max(0, match.start() - 16) : match.start() + 1]
        if len(tokens) == 1:
            if (
                RUN_CUE.search(prefix)
                and "." not in first
                and not first.startswith(("task", "bin"))
            ):
                found.update(extract_shell_commands(span))
            continue
        has_flag = any(tok.startswith("-") and not tok.startswith("[") for tok in tokens[1:])
        if not has_flag and not INLINE_CUE.search(prefix):
            continue
        if "|" in span and " | " not in span:
            continue
        found.update(extract_shell_commands(re.sub(r"\[[^\]]*\]", " ", span)))
    return found


def _task_entries(task_def: object) -> list[str]:
    if isinstance(task_def, str):
        return [task_def]
    if not isinstance(task_def, dict):
        return []
    commands: list[str] = []
    if isinstance(task_def.get("cmd"), str):
        commands.append(task_def["cmd"])
    for entry in task_def.get("cmds") or []:
        if isinstance(entry, str):
            commands.append(entry)
        elif isinstance(entry, dict) and isinstance(entry.get("cmd"), str):
            commands.append(entry["cmd"])
    return commands


def taskfile_commands(text: str) -> set[str]:
    found: set[str] = set()
    data = yaml.safe_load(text) or {}
    tasks = data.get("tasks") if isinstance(data, dict) else None
    if not isinstance(tasks, dict):
        return found
    for task_def in tasks.values():
        for command in _task_entries(task_def):
            found.update(extract_shell_commands(command))
    return found


def python_commands(source: str) -> set[str]:
    found: set[str] = set()
    for node in ast.walk(ast.parse(source)):
        if not isinstance(node, ast.Call) or not node.args:
            continue
        func = node.func
        name = func.attr if isinstance(func, ast.Attribute) else getattr(func, "id", "")
        arg0 = node.args[0]
        if name == "which" and isinstance(arg0, ast.Constant) and isinstance(arg0.value, str):
            found.add(arg0.value)
        if (
            name in ("run", "Popen", "check_call", "check_output")
            and isinstance(arg0, (ast.List, ast.Tuple))
            and arg0.elts
            and isinstance(arg0.elts[0], ast.Constant)
        ):
            value = arg0.elts[0].value
            if isinstance(value, str) and "/" not in value:
                found.add(value)
    return found


def _known_commands() -> frozenset[str]:
    names: set[str] = set()
    for spec in tools.load():
        names.add(spec.id)
        names.update(spec.commands)
        if spec.binary:
            names.add(spec.binary)
    return frozenset(names)


def _scan_repo_commands() -> dict[str, set[str]]:
    by_cmd: dict[str, set[str]] = {}
    sources: list[tuple[Path, set[str]]] = []
    for path in sorted([paths.ROOT / "Taskfile.yml", *(paths.ROOT / "taskfiles").glob("*.yml")]):
        sources.append((path, taskfile_commands(path.read_text(encoding="utf-8"))))
    for path in sorted((paths.ROOT / "src/skills").rglob("*.md")):
        text = path.read_text(encoding="utf-8")
        cmds = {cmd for block in fenced_shell_blocks(text) for cmd in extract_shell_commands(block)}
        cmds.update(inline_skill_commands(text))
        sources.append((path, cmds))
    for path in sorted((paths.ROOT / "src/skills").rglob("*.py")):
        sources.append((path, python_commands(path.read_text(encoding="utf-8"))))
    scripts = [
        *(paths.ROOT / "plots/home").rglob("*.sh"),
        *(paths.ROOT / "plots/vault/bin").glob("*.sh"),
    ]
    for path in sorted(scripts):
        sources.append((path, extract_shell_commands(path.read_text(encoding="utf-8"))))
    for path, cmds in sources:
        rel = str(path.relative_to(paths.ROOT))
        for cmd in cmds:
            by_cmd.setdefault(cmd, set()).add(rel)
    return by_cmd


def test_catalog_loads_and_separates_required_and_optional():
    specs = tools.load()
    ids = {spec.id for spec in specs}
    assert {"git", "task", "uv", "python3.14", "claude", "codex", "gh", "rg", "jq", "op"} <= ids
    assert {"agy", "opencode", "glab", "docker", "tailscale", "npm", "obsidian", "rclone"} <= ids
    assert tools.by_id("jq").is_required("darwin") and tools.by_id("jq").is_required("linux")
    assert not tools.by_id("glab").is_required("darwin")
    assert not tools.by_id("agy").is_required("linux")
    assert not tools.by_id("rclone").is_required("darwin")
    assert not tools.by_id("rclone").is_required("linux")
    assert all(not spec.private for spec in specs)
    with pytest.raises(SlopmeisterError):
        tools.by_id("no-such-tool")


@pytest.mark.parametrize(
    "snippet",
    [
        '[[tool]]\nid = "a"\npurpose = "p"\ninstall_macos = "m"\ninstall_linux = "l"\ndoc = "d"\n',
        (
            '[[tool]]\nid = "a"\nrequired = true\npurpose = "p"\ninstall_macos = "m"\n'
            'install_linux = "l"\ndoc = "d"\ncheck = "external"\n'
        ),
        (
            '[[tool]]\nid = "a"\nrequired = true\npurpose = "p"\ninstall_macos = "m"\n'
            'install_linux = "l"\ndoc = "d"\nlogin_check = "gh"\n'
        ),
        (
            '[[tool]]\nid = "a"\nrequired = true\npurpose = "p"\ninstall_macos = "m"\n'
            'install_linux = "l"\ndoc = "d"\nlogin = "run a login"\n'
        ),
        (
            '[[tool]]\nid = "a"\nrequired = true\npurpose = "p"\ninstall_macos = "m"\n'
            'install_linux = "l"\ndoc = "d"\nunknown = 1\n'
        ),
        (
            '[[tool]]\nid = "a"\nrequired = true\npurpose = "p"\ninstall_macos = "m"\n'
            'install_linux = "l"\ndoc = "d"\n'
            '[[tool]]\nid = "a"\nrequired = true\npurpose = "p"\ninstall_macos = "m"\n'
            'install_linux = "l"\ndoc = "d"\n'
        ),
    ],
)
def test_catalog_validation_rejects_broken_entries(tmp_path: Path, snippet: str):
    path = tmp_path / "tools.toml"
    path.write_text(snippet, encoding="utf-8")
    with pytest.raises(SlopmeisterError):
        tools.load(path)


def test_skills_and_taskfiles_use_only_cataloged_tools():
    """Guard: fails when a skill, taskfile or home script starts using an unlisted external tool."""
    skill_names = {p.name for p in (paths.ROOT / "src/skills").iterdir() if p.is_dir()}
    allowed = _known_commands() | INTERNAL_AND_OS_HELPERS | skill_names
    unlisted = {cmd: files for cmd, files in _scan_repo_commands().items() if cmd not in allowed}
    assert unlisted == {}, f"Unlisted tools used by skills/tasks: {unlisted}"


@pytest.mark.parametrize("platform", ["darwin", "linux"])
def test_every_catalog_entry_and_declared_login_has_a_doctor_row(tmp_path, monkeypatch, platform):
    monkeypatch.setenv(paths.PLATFORM_VARIABLE, platform)
    monkeypatch.setenv("PATH", str(tmp_path))
    monkeypatch.setattr(tools, "macos_app", lambda _path: None)
    monkeypatch.setattr(host, "run", lambda *_args, **_kw: (1, ""))
    monkeypatch.setattr(doctor.runtime, "missing", list)
    monkeypatch.setattr(doctor.orca, "health", lambda: {"runtime": "missing", "hooks": "off"})
    monkeypatch.setattr(doctor.state, "items", lambda _home: [])
    rows = {item.name: item for item in doctor.doctor(tmp_path)}
    for spec in tools.load():
        if not spec.applies_to(platform):
            continue
        expected_tool = spec.doctor_check if spec.check == "external" else f"tool:{spec.id}"
        assert expected_tool in rows, f"missing doctor row {expected_tool} on {platform}"
        if not spec.is_required(platform) and expected_tool != "git:signing":
            assert rows[expected_tool].status != "problem", rows[expected_tool]
        if spec.login:
            expected_login = (
                spec.login_check.removeprefix("external:")
                if spec.login_check.startswith("external:")
                else f"login:{spec.id}"
            )
            assert expected_login in rows, f"missing login row {expected_login} on {platform}"
            if not spec.is_required(platform):
                assert rows[expected_login].status != "problem", rows[expected_login]


def test_drift_guard_fails_when_a_skill_or_task_uses_an_unlisted_tool():
    """Catches unlisted tools in fenced blocks, inline skill text and multiline tasks."""
    allowed = _known_commands() | INTERNAL_AND_OS_HELPERS
    skill_md = "Run this:\n\n```bash\nresult=$(kubectl get pods)\n```\n"
    found_fenced = {
        cmd
        for block in fenced_shell_blocks(skill_md)
        for cmd in extract_shell_commands(block) - allowed
    }
    assert found_fenced == {"kubectl"}

    inline_md = "Use `kubectl get pods` to check the cluster. Run `htop`.\n"
    assert inline_skill_commands(inline_md) - allowed == {"kubectl", "htop"}

    for task_yml in (
        "tasks:\n  deploy:\n    cmds:\n      - |\n        helm list --all-namespaces\n",
        "tasks:\n  audit: helm list\n",
        "tasks:\n  audit:\n    cmd: helm list\n",
    ):
        assert taskfile_commands(task_yml) - allowed == {"helm"}
