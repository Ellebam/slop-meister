"""Check the vault test set, or ask each question in a fresh Claude session and grade it.

The test set is one vault note with a Markdown table of questions. A set in our own fields asks
about our own fields only. A set in a client field asks about that client only, and its run
note stays in that field. A run copies an allowlist of the vault into a scratch view, without
the other client fields, asks each question in one `claude -p` session there with only Read,
Grep and Glob, and writes one run note. An answer is withheld, and only its counts stay, when
the session reached outside the view, used another tool, left no readable transcript, or named
another client.
"""

import argparse
from collections import Counter
from collections.abc import Iterator, Sequence
from dataclasses import dataclass, field
from datetime import UTC, datetime
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

from slopmeister import paths
from slopmeister.threads.census import vault
from slopmeister.threads.census.question_set import (
    KINDS,
    NONE_ANSWER,
    VIEW_NAME,
    Row,
    check,
    grade,
    home,
    parse,
)
from slopmeister.threads.census.records import mapping

CLAUDE = "claude"
TOOLS = ("Read", "Grep", "Glob")
# Shared vault areas a question may need. To-Do lists, drawings and hidden folders stay out.
SHARED = ("README.md", "_system", "knowledge", "fields/_INDEX.md", "fields/_template")
QUESTION_TIMEOUT = 600
PROMPT = (
    "Answer the question from the notes in the current directory, a copy of a knowledge "
    "vault. Use only the Read, Grep and Glob tools on files in this directory. Answer in at "
    "most five sentences. Then write one line `Source: <path relative to this directory>"
    "#<heading>` for each section that supports the answer. If the notes do not hold the "
    f"answer, reply exactly `{NONE_ANSWER}`.\n\nQuestion: "
)


@dataclass
class Result:
    row: Row
    verdict: str
    answer: str | None
    cited: list[tuple[str, str]] = field(default_factory=list)
    calls: int = 0
    size: int = 0


def _view(root: Path, view: Path, clients: frozenset[str], excluded: Path) -> None:
    """Copy the shared areas and every field except `clients` into the view."""
    own = [
        f"fields/{entry.name}"
        for entry in (root / "fields").iterdir()
        if entry.is_dir() and not entry.name.startswith(("_", ".")) and entry.name not in clients
    ]
    for relative in (*SHARED, *own):
        source = root / relative
        if source.is_symlink() or not source.exists():
            continue
        target = view / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        if source.is_file():
            shutil.copyfile(source, target)
            continue
        shutil.copytree(
            source,
            target,
            symlinks=True,
            ignore=lambda directory, names: [
                name
                for name in names
                if name.startswith(".")
                or (Path(directory) / name).is_symlink()
                or (Path(directory) / name).resolve() == excluded
            ],
        )


def _parts(path: Path) -> Iterator[dict]:
    lines = path.read_text(errors="replace").splitlines()
    if not lines:
        yield {"type": "unreadable"}
    for line in lines:
        try:
            record = mapping(json.loads(line))
        except ValueError:
            yield {"type": "unreadable"}
            continue
        content = mapping(record.get("message")).get("content")
        yield from map(mapping, content if isinstance(content, list) else [])


def _stays(part: dict, view: Path) -> bool:
    """Whether a tool call used one of the three tools on paths inside the view only."""
    arguments = mapping(part.get("input"))
    keys = ("file_path", "path") + (("pattern",) if part.get("name") == "Glob" else ())
    targets = [str(arguments[key]) for key in keys if arguments.get(key)]
    return part.get("name") in TOOLS and all(
        (view / Path(target).expanduser()).resolve().is_relative_to(view) for target in targets
    )


def _transcript(path: Path | None, view: Path) -> tuple[int, int, bool]:
    """Tool calls, result bytes and whether every call stayed on the three tools in the view."""
    calls = size = 0
    inside = path is not None
    view = view.resolve()
    for part in _parts(path) if path else []:
        kind = part.get("type")
        calls += kind == "tool_use"
        inside = inside and kind != "unreadable" and (kind != "tool_use" or _stays(part, view))
        size += len(vault.text_of(part.get("content")).encode()) if kind == "tool_result" else 0
    return calls, size, inside


def _ask(question: str, view: Path, model: str | None) -> tuple[dict, Path | None]:
    command = [CLAUDE, "-p", PROMPT + question, "--output-format", "json"]
    command += ["--tools", ",".join(TOOLS), "--permission-mode", "dontAsk"]
    command += ["--strict-mcp-config", "--setting-sources", "project"]
    command += ["--model", model] if model else []
    env = paths.claude_env(view)
    try:
        done = subprocess.run(
            command,
            cwd=view,
            capture_output=True,
            text=True,
            timeout=QUESTION_TIMEOUT,
            check=False,
            env=env,
        )
        output = mapping(json.loads(done.stdout))
    except subprocess.TimeoutExpired, json.JSONDecodeError:
        return {}, None
    config = Path(env.get("CLAUDE_CONFIG_DIR") or Path.home() / ".claude")
    found = sorted((config / "projects").glob(f"*/{output.get('session_id')}.jsonl"))
    return output, found[0] if found else None


def _client_named(answer: str, names: list[tuple[str, str]]) -> bool:
    folded = answer.casefold()
    return any(
        (name and name.casefold() in folded) or re.search(rf"\b{re.escape(field_id)}\b", folded)
        for name, field_id in names
    )


def answer(
    row: Row, view: Path, model: str | None, names: list[tuple[str, str]]
) -> tuple[Result, dict]:
    output, transcript = _ask(row.question, view, model)
    calls, size, inside = _transcript(transcript, view)
    text = str(output.get("result", ""))
    if not inside or output.get("is_error") is not False or _client_named(text, names):
        return Result(row, "withheld", None, calls=calls, size=size), output
    verdict, cited = grade(row, text)
    return Result(row, verdict, text, cited, calls, size), output


def _cell(text: str | None) -> str:
    return "withheld" if text is None else text.replace("|", "\\|").replace("\n", "<br>")


def note(results: list[Result], meta: dict, link: str) -> str:
    today = meta["date"]
    verdicts = Counter(result.verdict for result in results)
    kinds = Counter((result.row.kind, result.verdict) for result in results)
    totals = Counter(result.row.kind for result in results)
    lines = [
        "---",
        "type: research",
        f"scope: {meta.get('scope', 'slopmeister')}",
        "status: final",
        f"created: '{today}'",
        f"updated: '{today}'",
        "related:",
        f'  - "[[{link}|Vault questions]]"',
        "---",
        "",
        f"# Vault questions run, {today}",
        "",
        f"- Vault revision `{meta['revision']}`, model `{meta['model']}`.",
        f"- Client `{meta['client']}`.",
        f"- Questions {len(results)}, cost {meta['cost']} USD.",
        "- Verdicts: "
        + ", ".join(f"{name} {verdicts[name]}" for name in ("correct", "wrong", "withheld"))
        + ".",
        "- By kind: "
        + ", ".join(f"{kind} {kinds[(kind, 'correct')]}/{totals[kind]}" for kind in KINDS)
        + " correct.",
        "",
        "| ID | Kind | Verdict | Cited | Calls | Bytes | Answer |",
        "|---|---|---|---|---|---|---|",
    ]
    for result in results:
        cited = "<br>".join(f"{path}#{heading}" for path, heading in result.cited)
        row = result.row
        lines.append(
            f"| {row.id} | {row.kind} | {result.verdict} | {_cell(cited)} | {result.calls} "
            f"| {result.size} | {_cell(result.answer)} |"
        )
    return "\n".join(lines) + "\n"


def _arguments(argv: Sequence[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(prog="slopmeister vault-questions", description=__doc__)
    parser.add_argument("action", choices=("check", "run"))
    parser.add_argument("--set", type=Path, required=True, help="the test set note")
    parser.add_argument(
        "--vault",
        type=Path,
        default=Path(os.environ.get("SLOPMEISTER_VAULT") or Path.home() / ".slopmeister/vault"),
    )
    parser.add_argument(
        "--out", type=Path, help="run: the new run note, in the set's folder that views leave out"
    )
    parser.add_argument("--revision", help="run: the vault revision the run reads")
    parser.add_argument("--only", help="run: comma-separated row IDs, such as a pilot")
    parser.add_argument("--model", help="run: the Claude model, default the client's")
    args = parser.parse_args(argv)
    if args.action == "run" and not (args.out and args.revision):
        parser.error("run needs --out and --revision")
    # One path for the location check and the write, also when the shell left `~` unexpanded.
    args.out = args.out and args.out.expanduser().resolve()
    args.set = args.set.expanduser().resolve()
    return args


def _in_checkout(folder: Path) -> bool:
    return any((parent / ".git").exists() for parent in (folder, *folder.parents))


def _version() -> str:
    try:
        done = subprocess.run([CLAUDE, "--version"], capture_output=True, text=True, check=False)
    except OSError:
        return "unknown"
    return done.stdout.strip() or "unknown"


def main(argv: Sequence[str]) -> int:
    args = _arguments(argv)
    root = args.vault.expanduser().resolve()
    names = vault.client_rows(root)
    if names is None:
        print("vault-questions: cannot read the client fields in fields/_INDEX.md", file=sys.stderr)
        return 1
    clients = frozenset(field_id for _, field_id in names)
    if not args.set.is_file() or not args.set.is_relative_to(root):
        print(f"vault-questions: {args.set} is not a note in the vault", file=sys.stderr)
        return 1
    owner = home(args.set, root, clients)
    rows = parse(args.set.read_text())
    errors = check(rows, root, clients, owner)
    # The view leaves out the set's folder, so a folder the view copies whole would hold the key.
    folder = args.set.parent
    if folder == root or folder.parent in (root, root / "fields"):
        errors.append("keep the set in a folder of its own")
    for error in errors:
        print(f"refused: {error}", file=sys.stderr)
    counts = Counter(row.kind for row in rows)
    print(" ".join(f"{kind} {counts[kind]}" for kind in KINDS) + f" total {len(rows)}")
    if errors or args.action == "check":
        return int(bool(errors))
    return _run(args, root, [n for n in names if n[1] != owner], rows, owner)


def _refusal(out: Path, root: Path, owner: str | None, base: Path) -> str | None:
    if out.exists():
        return "the run note exists already"
    if shutil.which(CLAUDE) is None:
        return f"no {CLAUDE} command on PATH"
    if owner and not out.is_relative_to(root / "fields" / owner):
        return f"a {owner} run note stays in fields/{owner}"
    return f"the view folder {base} is inside a Git checkout" if _in_checkout(base) else None


def _run(
    args: argparse.Namespace, root: Path, names: list, rows: list[Row], owner: str | None
) -> int:
    clients = frozenset(field_id for _, field_id in names)
    # A child session loads every CLAUDE.md above its directory, and TMPDIR can sit inside a
    # checkout, so the view goes under the user cache instead.
    base = Path(os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache") / "slopmeister"
    base = base.expanduser().resolve()
    refusal = _refusal(args.out, root, owner, base)
    if refusal:
        print(f"vault-questions: {refusal}", file=sys.stderr)
        return 1
    selected = [row for row in rows if not args.only or row.id in args.only.split(",")]
    base.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=base) as scratch:
        view = Path(scratch) / VIEW_NAME
        _view(root, view, clients, args.set.parent)
        asked = [answer(row, view, args.model, names) for row in selected]
    models = sorted({model for _, output in asked for model in mapping(output.get("modelUsage"))})
    cost = sum(float(output.get("total_cost_usd") or 0) for _, output in asked)
    meta = {
        "date": datetime.now(UTC).date().isoformat(),
        "revision": args.revision,
        "model": ", ".join(models) or "unknown",
        "client": _version(),
        "cost": f"{cost:.2f}",
        "scope": owner or "slopmeister",
    }
    link = args.set.relative_to(root).with_suffix("").as_posix()
    args.out.parent.mkdir(parents=True, exist_ok=True)
    # Exclusive creation, so a second run that finished first keeps its note.
    try:
        with args.out.open("x") as stream:
            stream.write(note([result for result, _ in asked], meta, link))
    except FileExistsError:
        print("vault-questions: the run note exists already", file=sys.stderr)
        return 1
    verdicts = Counter(result.verdict for result, _ in asked)
    print(" ".join(f"{name} {verdicts[name]}" for name in ("correct", "wrong", "withheld")))
    return 0
