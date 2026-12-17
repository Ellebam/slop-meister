"""Read text from blobs and distinguish compact JavaScript names from carried text."""

from bisect import bisect_right
from collections.abc import Iterator
from dataclasses import dataclass, field
import re

BINARY_PROBE = 8000
MINIFIED_LINE_LENGTH = 1000
SUFFIXES = (".js", ".cjs", ".mjs")
SHORT_NAME = re.compile(r"[a-zA-Z]{1,3}")
MEMBER = re.compile(r"(?:\.[a-zA-Z]{1,3}){2}")
TOKEN = re.compile(r"""(?P<comment>//[^\n]*|/\*[\s\S]*?(?:\*/|\Z))|[\w$]+|[^\s]""")
QUOTES = {
    "'": re.compile(r"'(?:[^'\\\r\n]|\\[\s\S])*'"),
    '"': re.compile(r'"(?:[^"\\\r\n]|\\[\s\S])*"'),
}
TEMPLATE_END = re.compile(r"`|\$\{|\\[\s\S]")
REGEX_LITERAL = re.compile(r"/(?:[^\\/[\r\n]|\\.|\[(?:[^\]\\\r\n]|\\.)*\])+/[a-z]*")
REGEX_AFTER = frozenset("=(,:;[!&|?{~+-*%^><") | {
    "return",
    "case",
    "throw",
    "yield",
    "await",
    "void",
    "typeof",
    "delete",
    "in",
    "of",
    "else",
    "do",
}


def decode(data: bytes, *, text_only: bool = False) -> str:
    # Git can label BOM-marked notes as binary. They still carry readable text.
    if data.startswith((b"\xff\xfe", b"\xfe\xff")):
        return data.decode("utf-16", errors="replace")
    if not text_only and b"\0" in data[:BINARY_PROBE]:
        return ""
    return data.decode(errors="replace")


@dataclass
class _Templates:
    depths: list[int] = field(default_factory=list)
    in_text: bool = False

    def raw(self, text: str, index: int) -> tuple[str, int]:
        for match in TEMPLATE_END.finditer(text, index):
            if match[0] == "${":
                self.depths.append(0)
                return "{", match.end()
            if match[0] == "`":
                return "literal", match.end()
        return "literal", len(text)

    def advance(self, token: str) -> None:
        if token == "`":
            self.in_text = True
        elif self.depths and token in ("{", "}"):
            self.depths[-1] += 1 if token == "{" else -1
            if self.depths[-1] < 0:
                self.depths.pop()
                self.in_text = True


def _text_spans(text: str) -> Iterator[tuple[int, int]]:
    """Locate comments and literals without evaluating code. Keep unclosed text visible."""
    index, previous, templates = 0, "", _Templates()
    while token := TOKEN.search(text, index):
        start, index = token.span()
        value = token[0]
        if token.lastgroup == "comment":
            yield start, index
            continue
        literal_pattern = QUOTES.get(value)
        if value == "/" and previous in REGEX_AFTER:
            literal_pattern = REGEX_LITERAL
        if literal_pattern and (literal := literal_pattern.match(text, start)):
            index, previous = literal.end(), "literal"
            yield start, index
            continue
        if value in QUOTES:
            yield start, len(text)
            return
        templates.advance(value)
        previous = value
        if templates.in_text:
            previous, index = templates.raw(text, index)
            yield start, index
            templates.in_text = False


def _symbol(line: str, match: re.Match[str]) -> bool:
    before = line[match.start() - 1 : match.start()] if match.start() else ""
    after = line[match.end() : match.end() + 1]
    if before and after and before in ",:(" and after in ",=()" and SHORT_NAME.fullmatch(match[0]):
        return True
    return bool(MEMBER.fullmatch(match[0]) and before and after == "(")


def _candidate_spans(text: str, pattern: re.Pattern[str]) -> dict[str, list[tuple[int, int]]]:
    candidates: dict[str, list[tuple[int, int]]] = {}
    offset = 0
    for part in text.splitlines(keepends=True):
        if len(part) >= MINIFIED_LINE_LENGTH:
            line = part.splitlines()[0]
            matches = list(pattern.finditer(line))
            if matches and all(_symbol(line, match) for match in matches):
                spans = [(offset + match.start(), offset + match.end()) for match in matches]
                candidates.setdefault(line, []).extend(spans)
        offset += len(part)
    return candidates


def compact_collisions(path: str, text: str, pattern: re.Pattern[str]) -> set[str]:
    """Suppress a line only if every match in every occurrence is a compact code symbol."""
    if not path.endswith(SUFFIXES):
        return set()
    candidates = _candidate_spans(text, pattern)
    if not candidates:
        return set()
    spans = list(_text_spans(text))
    ends = [end for _, end in spans]

    def in_code(start: int, end: int) -> bool:
        index = bisect_right(ends, start)
        return index == len(spans) or spans[index][0] >= end

    return {line for line, hits in candidates.items() if all(in_code(*hit) for hit in hits)}
