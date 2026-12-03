"""The vault question set: read its table, refuse unsafe rows and grade one answer."""

from dataclasses import dataclass
from pathlib import Path
import re

from slopmeister.threads.census import vault

COLUMNS = ("id", "field", "kind", "question", "expect", "reject", "sources")
KINDS = ("one", "two", "none", "superseded")
NONE_ANSWER = "NOT IN VAULT"
VIEW_NAME = "vault-questions-view"
HEADING = re.compile(r"^#{1,6}\s+(.+?)\s*#*\s*$", re.M)
SOURCE = re.compile(r"^\W*Source:\s*([^#\n]+?)#(.+?)\s*$", re.M | re.I)


@dataclass
class Row:
    id: str
    field: str
    kind: str
    question: str
    expect: list[str]
    reject: list[str]
    sources: list[tuple[str, str]]


def _terms(cell: str) -> list[str]:
    return [term.strip() for term in cell.split(";") if term.strip()]


def _row(values: dict[str, str]) -> Row:
    sources = [source.split("#", 1) for source in _terms(values["sources"]) if "#" in source]
    return Row(
        values["id"],
        values["field"],
        values["kind"],
        values["question"],
        _terms(values["expect"]),
        _terms(values["reject"]),
        [(path.strip(), heading.strip()) for path, heading in sources],
    )


def parse(text: str) -> list[Row]:
    """The rows of the first table whose header is COLUMNS."""
    rows, table = [], False
    for line in text.splitlines():
        cells = [cell.strip() for cell in line.strip().strip("|").split("|")]
        if not line.startswith("|"):
            table = False
            continue
        if not table:
            table = tuple(cell.lower() for cell in cells) == COLUMNS
            continue
        if not set(line) <= set("|-: ") and len(cells) == len(COLUMNS):
            rows.append(_row(dict(zip(COLUMNS, cells, strict=True))))
    return rows


RULES = (
    (lambda row: row.kind not in KINDS, "unknown kind"),
    (lambda row: not row.question, "a question is required"),
    (lambda row: row.kind != "none" and not row.expect, "expect terms are required"),
    (lambda row: row.kind != "none" and not row.sources, "sources are required"),
    (lambda row: row.kind == "none" and bool(row.sources), "a none row has no sources"),
    (
        lambda row: row.kind == "superseded" and not row.reject,
        "a superseded row needs reject terms",
    ),
    (
        lambda row: row.kind == "two" and len({p for p, _ in row.sources}) < 2,
        "a two row needs two notes",
    ),
)


def home(set_note: Path, root: Path, clients: frozenset[str]) -> str | None:
    """The client field that holds the set, or None for a set outside the client fields."""
    note = set_note.expanduser().resolve()
    if not note.is_relative_to(root):
        return None
    return next(iter(vault.fields(note.relative_to(root).as_posix()) & clients), None)


def _source_error(
    path: str, heading: str, root: Path, clients: frozenset[str], owner: str | None
) -> str | None:
    note = (root / path).resolve()
    # The resolved path counts, so `..` or a link cannot step into another field.
    inside = note.relative_to(root).as_posix() if note.is_relative_to(root) else None
    if inside is None or vault.fields(inside) & clients or inside.startswith("_archived/"):
        return "client or outside source"
    if owner and not inside.startswith(f"fields/{owner}/"):
        return f"source outside fields/{owner}"
    try:
        headings = set(HEADING.findall(note.read_text()))
    except OSError, UnicodeDecodeError:
        return f"missing note {path}"
    return None if heading in headings else f"missing heading in {path}"


def check(
    rows: list[Row], root: Path, clients: frozenset[str], owner: str | None = None
) -> list[str]:
    """Refusals for the set. An empty list means it is usable. Only `owner` may be a client."""
    errors = [] if rows else ["no question table"]
    others = clients - {owner}
    if len({row.id for row in rows}) != len(rows):
        errors.append("duplicate row IDs")
    for row in rows:
        found = [message for rule, message in RULES if rule(row)]
        wrong = row.field != owner if owner else row.field in clients
        found += [f"field must be {owner}" if owner else "client field"] if wrong else []
        found += filter(None, (_source_error(p, h, root, others, owner) for p, h in row.sources))
        errors += [f"row {row.id}: {message}" for message in found]
    return errors


def _normal(path: str) -> str:
    path = path.split(".slopmeister/vault/", 1)[-1].split(VIEW_NAME + "/", 1)[-1]
    return path.removeprefix("./").lstrip("/")


def _key(path: str, heading: str) -> tuple[str, str]:
    # Sessions may drop or add code quotes around a heading, so they do not count.
    return _normal(path), heading.replace("`", "").strip("# ").casefold()


def grade(row: Row, answer: str) -> tuple[str, list[tuple[str, str]]]:
    cited = [(_normal(path), heading.strip("# ")) for path, heading in SOURCE.findall(answer)]
    # A cited heading can name the old value, so terms count in the answer text only.
    folded = SOURCE.sub("", answer).casefold()
    if row.kind == "none":
        # Any other text may carry a guess, so only the bare line is a `none` answer.
        return ("correct" if answer.strip().strip("`") == NONE_ANSWER else "wrong"), cited
    keys = {_key(path, heading) for path, heading in cited}
    supported = all(_key(p, h) in keys for p, h in row.sources)
    terms = all(term.casefold() in folded for term in row.expect)
    rejected = any(term.casefold() in folded for term in row.reject)
    return ("correct" if supported and terms and not rejected else "wrong"), cited
