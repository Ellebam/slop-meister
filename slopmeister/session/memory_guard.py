"""Refuse Codex `apply_patch` writes into private memory folders and `glab api` secret routes.

The home `PreToolUse` hook runs it with the private memory folders from src/permissions.toml as
arguments. Codex on Linux runs without a sandbox, so this refusal guards both private memory
folders (for `apply_patch` and shell `apply_patch`) and GitLab API credential endpoints (for
`Bash`, using the shared shell command scanner so pipes like `| jq 'keys'` do not false-deny
while `sh -c`, quotes and env prefixes stay blocked). `agy_guard` imports this scanner and the
memory-patch check directly so both tools share one implementation with no import cycle. An event
it cannot read is denied too. The `slopmeister-prompt` launcher turns any failure of this module
into a blocking exit, so a broken guard never allows the call.
"""

import fnmatch
import glob
import json
import os
from pathlib import Path
import re
import sys

# Codex's parser accepts leading whitespace before a hunk header, so this match does too.
TOOLS = ("apply_patch", "Bash")
# Codex applies a patch from a shell command only through one of these program names.
PATCH_PROGRAMS = ("apply_patch", "applypatch")
HEADERS = ("*** Add File:", "*** Update File:", "*** Delete File:", "*** Move to:")
# Kept in sync with `private_memory.paths` in src/permissions.toml (verified by unit test).
PRIVATE_MEMORY_PATHS = (
    "~/.claude/projects/*/memory",
    "~/.codex/memories",
    "~/.codex/memories_v2",
)
# Kept in sync with `glab api` `deny_tokens` in src/permissions.toml (verified by unit test).
GITLAB_SECRET_TOKENS = (
    "graphql",
    "variables",
    "triggers",
    "token",
    "secret",
    "secure_files",
    "keys",
    "pipeline_schedules",
    "terraform",
    "%4",
    "%5",
    "%6",
    "%7",
)
# Kept in sync with `glab ci/pipe/pipeline get` `deny_tokens` in src/permissions.toml.
GITLAB_CI_GET_PREFIXES = ("glab ci get", "glab pipe get", "glab pipeline get")
GITLAB_CI_GET_TOKENS = ("--with-variables",)
REASON = (
    "Slopmeister refuses writes into a client's private memory folder. The vault is the only "
    "memory, see the global instructions."
)
GITLAB_REASON = (
    "Slopmeister refuses GitLab API credential endpoints. Use op for secrets, see the global "
    "instructions."
)
DEFAULTS_REASON = (
    "Slopmeister refuses host-side defaults write or delete targeting macOS global preferences. "
    "Use xcrun simctl spawn <udid> defaults write -g for simulator locale changes."
)
SEPARATORS = "|;&\n"
BLANKS = " \t"
# Inside double quotes a backslash escapes only these. In backticks it escapes these but `"`.
ESCAPED = '$`"\\'
# A word that stands for a substitution's output, which prefix rules cannot know.
OUTPUT = "_"
SUBSTITUTIONS = ("$(", "<(", ">(")
# Shells whose `-c` argument runs as a line of its own.
SHELLS = ("sh", "bash", "zsh", "dash")
REDIRECTIONS = (">&", "<&", ">>", "<<", "<>", ">|")
# Leading variable assignments, a bare `env` and shell keywords do not change which program runs.
LEADING = frozenset(("env", "if", "then", "else", "elif", "do", "while", "until", "time", "!", "{"))
ASSIGNMENT = re.compile(r"[A-Za-z_][A-Za-z0-9_]*=")
# A single-dash option word that holds `c`, such as `-c`, `-lc` or `-ec`.
COMMAND_OPTION = re.compile(r"-[A-Za-z]*c[A-Za-z]*")


class _Command:
    """The words of one command as the scanner reads them."""

    def __init__(self, found: list[str]) -> None:
        self.found, self.words = found, []
        self.word: str | None = None
        self.skip = False

    def add(self, part: str) -> None:
        self.word = (self.word or "") + part

    def end_word(self) -> None:
        if self.word is not None:
            if not self.skip:
                self.words.append(self.word)
            self.word, self.skip = None, False

    def close(self) -> None:
        self.end_word()
        words = self.words
        while words and (words[0] in LEADING or ASSIGNMENT.match(words[0])):
            words = words[1:]
        if words:
            self.found.append(" ".join(words))
            self.found += _inline(words)
        self.words, self.skip = [], False


def _inline(words: list[str]) -> list[str]:
    """The commands of a `sh -c` argument. A shell name in any word counts, so a wrapper such as
    `sudo` is covered too. Options such as `--`, `-e` or `-o errexit` may stand around `-c`, so
    every later word is read as a line, which can only add denies."""
    for k, word in enumerate(words):
        rest = words[k + 1 :]
        if Path(word).name in SHELLS and any(COMMAND_OPTION.fullmatch(w) for w in rest):
            return [command for w in rest for command in _read(w)]
    return []


def _read(line: str) -> list[str]:
    """Every command of a line, read whole and again in parts that each can only add denies."""
    line = line.replace("\\\n", "")
    texts = [line, *line.split("\n")]
    texts += [text.replace("(", ";").replace(")", ";") for text in texts]
    return [command for text in dict.fromkeys(texts) for command in _Line(text).commands()]


class _Line:
    """A shell line read as the shell reads it, with quotes, escapes and redirections removed, and
    each command of a pipe, list, subshell or substitution found at any quoting depth."""

    def __init__(self, text: str) -> None:
        self.text = text
        self.found: list[str] = []
        self.handlers = {
            '"': self.double,
            "'": self.single,
            "$": self.dollar,
            "\\": self.escape,
            "`": self.backtick,
            "(": self.subshell,
            **dict.fromkeys("<>", self.redirect),
            "&": self.ampersand,
            **dict.fromkeys(SEPARATORS.replace("&", "") + ")", self.separator),
            **dict.fromkeys(BLANKS, self.blank),
        }

    def commands(self) -> list[str]:
        self.scan(0, "")
        return self.found

    def scan(self, i: int, end: str) -> int:
        """Records the commands from i up to the unquoted `end` and returns the index after it."""
        command = _Command(self.found)
        while i < len(self.text) and self.text[i] != end:
            if self.text[i : i + 2] in SUBSTITUTIONS:
                command.add(OUTPUT)
                i = self.scan(i + 2, ")")
            else:
                i = self.handlers.get(self.text[i], self.plain)(command, i)
        command.close()
        return i + 1

    def inner(self, i: int, escaped: str) -> int:
        """Reads the backticks opened at i as a line of their own, after the escapes they remove."""
        j = i + 1
        while j < len(self.text) and self.text[j] != "`":
            j += 2 if self.text[j] == "\\" else 1
        text = re.sub(rf"\\([{re.escape(escaped)}])", r"\1", self.text[i + 1 : j])
        self.found += _Line(text).commands()
        return j + 1

    def double(self, command: _Command, i: int) -> int:
        command.add("")
        i += 1
        while i < len(self.text) and self.text[i] != '"':
            i = self.quoted(command, i)
        return i + 1

    def quoted(self, command: _Command, i: int) -> int:
        """Reads one part inside double quotes, where only substitutions and escapes act."""
        char, rest = self.text[i], self.text[i : i + 2]
        if rest == "$(":
            command.add(OUTPUT)
            return self.scan(i + 2, ")")
        if char == "`":
            command.add(OUTPUT)
            return self.inner(i, ESCAPED)
        if char == "\\" and rest[1:] and rest[1] in ESCAPED:
            command.add(rest[1])
            return i + 2
        command.add(char)
        return i + 1

    def single(self, command: _Command, i: int) -> int:
        close = self.text.find("'", i + 1)
        close = len(self.text) if close < 0 else close
        command.add(self.text[i + 1 : close])
        return close + 1

    def dollar(self, command: _Command, i: int) -> int:
        """`$"..."` reads as double quotes, and `$'...'` as single quotes in which a backslash
        escapes the next character, also a quote."""
        after = self.text[i + 1 : i + 2]
        if after == '"':
            return i + 1
        if after != "'":
            return self.plain(command, i)
        j = i + 2
        while j < len(self.text) and self.text[j] != "'":
            j += 2 if self.text[j] == "\\" else 1
        command.add(re.sub(r"\\(.)", r"\1", self.text[i + 2 : j]))
        return j + 1

    def escape(self, command: _Command, i: int) -> int:
        command.add(self.text[i + 1 : i + 2])
        return i + 2

    def backtick(self, command: _Command, i: int) -> int:
        command.add(OUTPUT)
        return self.inner(i, ESCAPED.replace('"', ""))

    def redirect(self, command: _Command, i: int) -> int:
        """A redirection and its target are no words of the command, also with a number before."""
        if command.word is not None and command.word.isdigit():
            command.word = None
        command.end_word()
        command.skip = True
        return i + (2 if self.text[i : i + 2] in REDIRECTIONS else 1)

    def ampersand(self, command: _Command, i: int) -> int:
        """`&>` and `&>>` redirect both outputs, every other `&` separates commands."""
        if self.text[i + 1 : i + 2] == ">":
            return self.redirect(command, i + 1)
        return self.separator(command, i)

    def subshell(self, command: _Command, i: int) -> int:
        command.close()
        return self.scan(i + 1, ")")

    def separator(self, command: _Command, i: int) -> int:
        command.close()
        return i + 1

    def blank(self, command: _Command, i: int) -> int:
        command.end_word()
        return i + 1

    def plain(self, command: _Command, i: int) -> int:
        command.add(self.text[i])
        return i + 1


def _patch_paths(patch: str) -> list[str]:
    paths = []
    for line in patch.splitlines():
        stripped = line.strip()
        for header in HEADERS:
            if stripped.startswith(header):
                paths.append(stripped.removeprefix(header).strip())
    return paths


def _folders(patterns: list[str], home: str) -> list[tuple[str, ...]]:
    """Each folder as path parts, once as written and once with its fixed part's links resolved."""
    folders = []
    for pattern in patterns:
        written = Path(home + pattern.removeprefix("~") if pattern.startswith("~/") else pattern)
        parts = written.parts
        fixed = next((i for i, part in enumerate(parts) if any(c in part for c in "*?[")), None)
        fixed = len(parts) if fixed is None else fixed
        resolved = Path(os.path.realpath(Path(*parts[:fixed]))).parts + parts[fixed:]
        # A matching folder that is itself a link is also guarded at the place it points to.
        linked = [Path(os.path.realpath(match)).parts for match in glob.glob(str(written))]
        folders.extend(dict.fromkeys((parts, resolved, *linked)))
    return folders


def _inside(target: tuple[str, ...], folder: tuple[str, ...]) -> bool:
    # macOS folders ignore case by default, so a differently cased path is the same folder there.
    return len(target) > len(folder) and all(
        fnmatch.fnmatchcase(part.casefold(), pattern.casefold())
        for part, pattern in zip(target, folder, strict=False)
    )


def defaults_global_target(parsed: str) -> bool:
    """True when a parsed shell command writes or deletes macOS global preferences on the host."""
    words = parsed.split()
    if not words or Path(words[0]).name != "defaults":
        return False
    it = iter(words[1:])
    for token in it:
        if token == "-currentHost":
            continue
        if token == "-host":
            next(it, None)
            continue
        if token not in ("write", "delete"):
            return False
        rest = list(it)
        return bool(rest) and (
            rest[0] == "-g"
            or rest[0].lower() in ("-globaldomain", "nsglobaldomain")
            or any(a.lower().removesuffix(".plist").endswith(".globalpreferences") for a in rest)
        )
    return False


def _matches_gitlab_secret(parsed: str) -> bool:
    checks = (
        ("glab api ", GITLAB_SECRET_TOKENS),
        *((f"{prefix} ", GITLAB_CI_GET_TOKENS) for prefix in GITLAB_CI_GET_PREFIXES),
    )
    for prefix, tokens in checks:
        if parsed.startswith(prefix):
            rest = parsed[len(prefix) :].casefold()
            return any(token.casefold() in rest for token in tokens)
    return False


def _gitlab_secret(command: str) -> bool:
    """True when any parsed shell command calls `glab api` or `glab ci get` with a secret token."""
    try:
        commands = _read(command)
    except RecursionError:
        return True
    return any(_matches_gitlab_secret(parsed) for parsed in commands)


def _paths_inside_memory(
    patch: str, cwd: object, home: str, patterns: list[str] | tuple[str, ...]
) -> bool:
    if not isinstance(cwd, str) or not os.path.isabs(cwd):
        return True
    folders = _folders(list(patterns), home)
    absolute = [os.path.normpath(os.path.join(cwd, path)) for path in _patch_paths(patch)]
    targets = [Path(p).parts for p in absolute] + [
        Path(os.path.realpath(p)).parts for p in absolute
    ]
    return any(_inside(target, folder) for target in targets for folder in folders)


def memory_patch_denied(
    command: str,
    cwd: object,
    home: str,
    patterns: list[str] | tuple[str, ...] = PRIVATE_MEMORY_PATHS,
) -> bool:
    """True when a shell command runs `apply_patch` targeting a private memory folder."""
    if not any(name in command for name in PATCH_PROGRAMS):
        return False
    return _paths_inside_memory(command, cwd, home, patterns)


def _bash_reason(patch: str, cwd: object, home: str, patterns: list[str]) -> str | None:
    try:
        if any(defaults_global_target(parsed) for parsed in _read(patch)):
            return DEFAULTS_REASON
    except RecursionError:
        return DEFAULTS_REASON
    if _gitlab_secret(patch):
        return GITLAB_REASON
    return REASON if memory_patch_denied(patch, cwd, home, patterns) else None


def _reason(event: object, patterns: list[str], home: str) -> str | None:
    if not isinstance(event, dict):
        return REASON
    tool, tool_input, cwd = event.get("tool_name"), event.get("tool_input"), event.get("cwd")
    if tool not in TOOLS:
        return None
    patch = tool_input.get("command") if isinstance(tool_input, dict) else None
    if not isinstance(patch, str):
        return REASON
    return (
        _bash_reason(patch, cwd, home, patterns)
        if tool == "Bash"
        else (REASON if _paths_inside_memory(patch, cwd, home, patterns) else None)
    )


def main(patterns: list[str]) -> None:
    home = os.environ.get("HOME", "")
    if not patterns or not os.path.isabs(home):
        raise SystemExit("memory guard needs its folders and an absolute HOME")
    try:
        event = json.load(sys.stdin)
    except ValueError:
        event = None
    reason = _reason(event, patterns, home)
    if reason is not None:
        decision = {"permissionDecision": "deny", "permissionDecisionReason": reason}
        print(json.dumps({"hookSpecificOutput": {"hookEventName": "PreToolUse", **decision}}))


if __name__ == "__main__":
    main(sys.argv[1:])
