"""Refuse an agy shell command that a command deny of agy's global settings or of the session names.

agy 1.5 applies none of the permission lists in its settings, so the home `PreToolUse` hook runs
this module before each `run_command`. It reads the hook event on stdin and the deny list from
`~/.gemini/antigravity-cli/settings.json`, which the home install writes from the render. A launched
worker adds its plot's Git denies in `SLOPMEISTER_AGY_DENY`, a JSON list the hook inherits from the
agy process. A value it cannot read or that holds anything but `command(...)` rules is denied. It
reads the line as the shell does, with quotes, escapes and redirections removed, and checks each
command of a pipe, list, subshell or substitution at any quoting depth. A substitution is also one
word of its command, so a rule's `*` covers `git -C "$(pwd)" push`. It answers deny with the matched
rule or allow. It skips leading variable assignments, a bare `env`, `{` and shell keywords such as
`then` and `do`. Each physical line is also read on its own, because a heredoc body or a comment has
no quotes, and so is the line with each parenthesis as a separator, because a `case` pattern's `)`
ends a substitution for the scanner. A line nested too deep to read is denied. Each word after a
shell name and its `-c` option is read as a line too. Other indirection such as `eval`, a variable
or a script is not checked, like Claude and Codex prefix rules. An event or settings file it cannot
read is denied, and the `slopmeister-prompt` launcher prints a deny when this module fails. agy has
no role rules, so the render denies terminal input for every session. Only a bot, whose agent folder
from the event's `cwd` is an existing folder below `~/.orca/bots`, may send to or close a terminal
under the absolute Orca paths. A folder it cannot resolve keeps the denies.
"""

import fnmatch
import json
import os
from pathlib import Path
import re
import sys

SETTINGS = ".gemini/antigravity-cli/settings.json"
SESSION = "SLOPMEISTER_AGY_DENY"
SEPARATORS = "|;&\n"
BLANKS = " \t"
# Inside double quotes a backslash escapes only these. In backticks it escapes these but `"`.
ESCAPED = '$`"\\'
# A word that stands for a substitution's output, which agy rules cannot know.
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
REASON = "Slopmeister's deny list refuses {}, see the global instructions."
BOTS = ".orca/bots"
# The contract's Orca terminal_input prefixes. `slopmeister-prompt answer` stays denied.
TERMINAL_INPUT = tuple(
    f"{orca} terminal {action}"
    for orca in ("/usr/bin/orca-ide", "/Applications/Orca.app/Contents/Resources/bin/orca")
    for action in ("send", "close")
)


def _matches(rule: str, command: str) -> bool:
    """agy's rule syntax: `regex:` from the start, a glob or a prefix of whole words."""
    if rule.startswith("regex:"):
        return re.match(rule.removeprefix("regex:"), command) is not None
    if "*" in rule:
        return fnmatch.fnmatchcase(command, rule)
    return command == rule or command.startswith(rule + " ")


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
    """Every command of a line, read whole and again in parts that each can only add denies.

    The shell reads no quotes in a heredoc body or a comment, so an apostrophe there must not hide
    the next line's command, and each physical line is also read on its own. A `case` pattern's `)`
    inside `$(...)` ends the substitution for the scanner, so the line is also read with each
    parenthesis as a separator.
    """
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


def _commands(deny: object) -> list[str]:
    if not isinstance(deny, list) or any(not isinstance(rule, str) for rule in deny):
        raise ValueError("invalid deny list")
    return [r[len("command(") : -1] for r in deny if r.startswith("command(") and r.endswith(")")]


def _rules(home: str, session: str | None) -> list[str]:
    settings = json.loads(Path(home, SETTINGS).read_bytes())
    rules = _commands(settings["permissions"]["deny"])
    if session is None:
        return rules
    # The launcher writes only command rules, so any other entry means the list is not its own.
    listed = json.loads(session)
    extra = _commands(listed)
    if len(extra) != len(listed):
        raise ValueError("invalid session deny list")
    return rules + extra


def _in_bot_home(event: dict, home: str) -> bool:
    """The agent folder, not the hook's own, which agy sets to the folder of `hooks.json`."""
    cwd = event.get("cwd")
    if not isinstance(cwd, str) or not os.path.isabs(cwd):
        return False
    try:
        folder = Path(cwd).resolve(strict=True)
        bots = Path(home, BOTS).resolve(strict=True)
    except OSError:
        return False
    return folder.is_dir() and folder != bots and folder.is_relative_to(bots)


def decision(event: object, home: str, session: str | None = None) -> dict[str, str]:
    try:
        line = event["toolCall"]["args"]["CommandLine"]  # type: ignore[index]
        rules = _rules(home, session)
        if _in_bot_home(event, home):  # type: ignore[arg-type]
            rules = [rule for rule in rules if rule not in TERMINAL_INPUT]
        if not isinstance(line, str):
            raise TypeError("no command line")
        commands = _read(line)
    # A line nested deeper than Python's recursion limit is denied, not read in part.
    except (OSError, ValueError, TypeError, KeyError, RecursionError) as error:
        return {"decision": "deny", "reason": f"The Slopmeister guard cannot check this: {error!r}"}
    for command in commands:
        for rule in rules:
            if command and _matches(rule, command):
                return {"decision": "deny", "reason": REASON.format(f"command({rule})")}
    return {"decision": "allow"}


def main() -> None:
    home = os.environ.get("HOME", "")
    try:
        event = json.load(sys.stdin)
    except ValueError:
        event = None
    session = os.environ.get(SESSION)
    answer = decision(event, home, session) if os.path.isabs(home) else {"decision": "deny"}
    print(json.dumps(answer))


if __name__ == "__main__":
    main()
