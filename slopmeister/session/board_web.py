"""The decision board's operator page, see docs/board.md."""

import hashlib
from html import escape
import json
import re
import sqlite3
import time
from urllib.parse import urlsplit

from slopmeister.session import board_actions, board_store
from slopmeister.session.board_style import HUE_SALT, HUES, SCRIPT, STYLE


def document(title: str, body: str, head: str = "") -> str:
    """One page. `head` is trusted markup that replaces the plain title heading."""
    return (
        '<!doctype html><html lang="en"><head><meta charset="utf-8">'
        '<meta name="viewport" content="width=device-width, initial-scale=1">'
        f"<title>{escape(title)}</title><style>{STYLE}</style></head>"
        f"<body><header>{head or f'<h1>{escape(title)}</h1>'}</header>"
        f"<main>{body}</main>" + (f"<script>{SCRIPT}</script>" if head else "") + "</body></html>"
    )


def message(title: str, text: str) -> str:
    """The one surface of every error page, with a button-sized way back."""
    return document(
        title,
        f'<div class="surface" role="alert"><p class="reason">{escape(text)}</p>'
        '<a class="button secondary" href="/">Back to the board</a></div>',
    )


def _age(posted: int) -> str:
    minutes = max(0, int(time.time()) - posted) // 60
    if minutes < 60:
        return f"{minutes} min ago"
    return f"{minutes // 60} h ago" if minutes < 2880 else f"{minutes // 1440} days ago"


def _block(label: str, text: str, kind: str = "block") -> str:
    if not text:
        return ""
    return (
        f'<div class="{kind}"><p class="label">{label}</p>'
        f'<div class="text">{escape(text)}</div></div>'
    )


def hue(plot: str) -> int:
    """The chip hue step of a plot, one of a fixed set from its name, see docs/board.md."""
    return int.from_bytes(hashlib.sha256(f"{HUE_SALT}:{plot}".encode()).digest()[:2]) % HUES


def _plot(row: sqlite3.Row) -> str:
    plot = json.loads(row["details"]).get("plot")
    if not plot:
        return ""
    return (
        f'<small class="plot h{hue(plot)}"><span aria-hidden="true">{escape(plot[:2].upper())}'
        f"</span>{escape(plot)}</small>"
    )


def _head(row: sqlite3.Row, tag: str = "h2", mark: str = "") -> str:
    return (
        f'<{tag}>{mark}<span class="number">{row["number"]}</span> '
        f'<span class="text">{escape(row["title"])}{_plot(row)}</span></{tag}>'
    )


def _rank(labels: list[str], chosen: list[str]) -> str:
    return "".join(
        f'<label class="rank">Rank {i}<select name="value"><option value="">Choose an option'
        "</option>"
        + "".join(
            f'<option value="{j}"{" selected" if chosen[i - 1 : i] == [str(j)] else ""}>{text}'
            "</option>"
            for j, text in enumerate(labels, 1)
        )
        + "</select></label>"
        for i in range(1, len(labels) + 1)
    )


def _choices(kind: str, options: list[str], draft: dict, recommend: bool) -> str:
    labels = [escape(option) for option in options]
    if kind == "rank":
        return _rank(labels, draft.get("value", []))
    control, name = ("checkbox", "value") if kind == "multiple" else ("radio", "choice")
    chosen = draft.get(name, [])
    return "".join(
        f'<label class="option"><input type="{control}" name="{name}" value="{index}"'
        f'{" checked" if str(index) in chosen else ""}><span class="text">{text}</span>'
        + ('<span class="tag">Recommended</span>' if recommend and index == 1 else "")
        + "</label>"
        for index, text in enumerate(labels, 1)
    )


def _sliders(spec: dict, draft: dict) -> str:
    low, high = spec["min"], spec["max"]
    endpoints = (
        [("Value", (low + high) // 2)]
        if spec["type"] == "number"
        else [("Lower value", low), ("Upper value", high)]
    )
    sent = draft.get("value", [])
    sliders = ""
    for index, (label, start) in enumerate(endpoints):
        reading = (
            escape(sent[index])
            if re.fullmatch(r"-?[0-9]{1,7}", "".join(sent[index:][:1]))
            else start
        )
        sliders += (
            f'<label class="slider"><span class="row"><span>{label}</span>'
            f'<span class="reading">{reading}</span></span><input name="value" type="range"'
            f' min="{low}" max="{high}" value="{reading}"><span class="ends"><span>{low}</span>'
            f"<span>{high}</span></span></label>"
        )
    checked = " checked" if draft.get("use") == ["yes"] else ""
    return (
        sliders + '<label class="option"><input type="checkbox" name="use" value="yes"'
        f"{checked}>Use this selection</label>"
    )


def _comparison(table: dict) -> str:
    headers = "".join(f'<th scope="col">{escape(cell)}</th>' for cell in table["headers"])
    rows = "".join(
        "<tr>" + "".join(f"<td>{escape(cell)}</td>" for cell in row) + "</tr>"
        for row in table["rows"]
    )
    return (
        f'<div class="comparison"><table><thead><tr>{headers}</tr></thead>'
        f"<tbody>{rows}</tbody></table></div>"
    )


def _confirm(summary: str, confirm: str, value: str, solid: bool) -> str:
    """The first tap only opens the confirm button, so no approval is stored by one tap."""
    rank = "" if solid else " secondary"
    return (
        f'<details class="confirm"><summary class="button{rank}">{summary}</summary>'
        f'<button name="action" value="{value}">{confirm}</button>'
        '<p class="meta">Nothing is stored until you press confirm.</p></details>'
    )


STATE = {
    "base": ("Base commit", 12),
    "tree": ("Staged tree", 12),
    "updated_at": ("Last changed", None),
}


def _panels(listed: list[dict], every: bool = False) -> str:
    """One panel per action with its command, text and approval, then Approve all if offered."""
    only = " only" if every else ""
    blocks = []
    for index, action in enumerate(listed, 1):
        name = board_actions.NAMES[action["kind"]]
        target = action["target"]
        where = {"push": ("to", "remote"), "merge": ("into", "branch")}.get(action["kind"])
        to = f" {where[0]} {target[where[1]]}" if where else ""
        ref = ""
        if action["kind"] == "merge":
            # The branch is the merge's base, so its tip is the base commit below.
            ref = f'<p class="meta">Pull request head {target["head"][:12]}</p>'
        elif "branch" in target and "head" in target:
            ref = f'<p class="meta">Branch {escape(target["branch"])} at {target["head"][:12]}</p>'
        # Pickup compares these too, so two panels that approve different states differ.
        ref += "".join(
            f'<p class="meta">{label} {escape(target[field][:cut])}</p>'
            for field, (label, cut) in STATE.items()
            if field in target
        )
        text_name = board_actions.KINDS[action["kind"]][1]
        body = f'<p class="code">{escape(action["text"])}</p>' if action["text"] else ""
        if action["kind"] == "pr-update" and not body:
            # The file is empty, so the approved update also clears the description.
            body = '<p class="meta">Empty, the description becomes empty</p>'
        text = f'<p class="label">{text_name}</p>{body}' if body else ""
        approve = _confirm(
            f"Approve{only} {name} {index}",
            f"Confirm: approve {name} {index}",
            str(index),
            not every,
        )
        blocks.append(
            f'<div class="action"><p class="label">Approves{only} this {name} once{escape(to)}</p>'
            f'{ref}<pre class="code">{escape(action["command"])}</pre>{text}{approve}</div>'
        )
    if every:
        count = len(listed)
        blocks.append(
            '<div class="action"><p class="label">Approves each action above once, '
            "for its exact target and text</p>"
            + _confirm(
                f"Approve all {count} actions",
                f"Confirm: approve all {count} actions",
                board_actions.ALL,
                True,
            )
            + "</div>"
        )
    return "".join(blocks)


def _approved(listed: list[dict], answer: dict) -> str:
    """The approved commands of a stored press and its note, as markup for the answered item."""
    chosen = listed if answer.get("all") else []
    if answer.get("value") is not None:
        chosen = [listed[answer["value"] - 1]]
    lines = [
        f'<p class="text">Approved {board_actions.NAMES[action["kind"]]}</p>'
        f'<pre class="code">{escape(action["command"])}</pre>'
        for action in chosen
    ]
    if answer["note"]:
        lines.append(f'<p class="text">{escape(answer["note"])}</p>')
    return "".join(lines)


PROMPTS = {
    "single": "Choose one",
    "rank": "Rank the options",
    "multiple": "Choose one or more",
    "number": "Choose a number",
    "range": "Choose a range",
}


def _form(row: sqlite3.Row, draft: dict, error: str) -> str:
    number = row["number"]
    options = json.loads(row["options"])
    details = json.loads(row["details"])
    spec = details.get("input", {})
    kind = spec.get("type", "single")
    prompt = PROMPTS[kind]
    recommend = kind == "single" and bool(row["recommendation"])
    controls = (
        _sliders(spec, draft)
        if kind in ("number", "range")
        else _choices(kind, options, draft, recommend)
    )
    send, rank = f"Send answer to question {number}", ""
    if "actions" in details:
        every = bool(details.get("approve_all"))
        controls = _panels(details["actions"], every)
        prompt = (
            "Press one button to approve one action or all"
            if every
            else "Press one button to approve it"
        )
        send, rank = f"Send only the note to question {number}", ' class="ghost"'
    choices = (
        f'<fieldset><legend class="label">{prompt}</legend>{controls}</fieldset>'
        if controls
        else ""
    )
    prompt = "Write your own answer, or add a note" if controls else "Your answer"
    note = escape(draft.get("note", [""])[0])
    return (
        f'<form id="f{number}" method="post" action="/answer/{number}">'
        f'<input type="hidden" name="token" value="{escape(row["token"])}">'
        f"{choices}"
        f'<p class="error" role="alert"{"" if error else " hidden"}>{escape(error)}</p>'
        f'<label class="label" for="note{number}">{prompt}</label>'
        f'<textarea id="note{number}" name="note" maxlength="{board_store.MAX_ANSWER}"'
        f"{'' if controls else ' required'}>{note}</textarea>"
        f"<button{rank}>{send}</button></form>"
    )


def _agree(row: sqlite3.Row) -> str:
    """One tap for the usual case, the first option the agent recommends."""
    details = json.loads(row["details"])
    options = json.loads(row["options"])
    if details.get("input") or "actions" in details or not options or not row["recommendation"]:
        return ""
    return (
        f'<div class="agree"><button class="secondary" form="f{row["number"]}" name="agree" '
        f'value="1">Agree: {escape(options[0])}</button></div>'
    )


def _answer_html(row: sqlite3.Row) -> str:
    answer = json.loads(row["answer"])
    if answer.get("type") == "action":
        return _approved(json.loads(row["details"])["actions"], answer)
    text = answer.get("option", "")
    value = answer.get("value")
    if value is not None:
        if answer["type"] in ("multiple", "rank"):
            options = json.loads(row["options"])
            text = "\n".join(options[index - 1] for index in value)
        else:
            text = " to ".join(map(str, value)) if isinstance(value, list) else str(value)
    text = "\n".join(part for part in (text, answer["note"]) if part)
    return f'<div class="text">{escape(text)}</div>'


def _article(row: sqlite3.Row, draft: dict | None = None, error: str = "") -> str:
    """One question in full while it is open, and as its title and answer once answered."""
    if row["answer"] is not None:
        mark = '<span class="mark" role="img" aria-label="Answered">&#10003;</span>'
        answer = f'<div class="answer"><p class="label">Your answer</p>{_answer_html(row)}</div>'
        return f'<article id="q{row["number"]}">{_head(row, "h3", mark)}{answer}</article>'
    # The brief is what the operator reads, the form is what the operator does.
    brief = _block("Context", row["context"]) + _block(
        "Recommendation", row["recommendation"], "advice"
    )
    table = json.loads(row["details"]).get("table")
    if table:
        brief += _comparison(table)
    brief += _agree(row)
    back = '<a class="back" href="#queue">Back to the queue</a>'
    return (
        f'<article id="q{row["number"]}">{_head(row)}'
        f'<p class="meta"><span>Asked {_age(row["posted"])}</span>{back}</p><div class="split">'
        + (f'<div class="brief">{brief}</div>' if brief else "")
        + _form(row, draft or {}, error)
        + "</div></article>"
    )


def _index(rows: list[sqlite3.Row]) -> str:
    """Links to each open question, so a long queue can be read at a glance on a phone."""
    if len(rows) < 2:
        return ""
    items = "".join(
        f'<li><a href="#q{row["number"]}"><span class="title">{escape(row["title"])}</span>'
        f'<span class="meta"><span class="number">{row["number"]}</span>{_plot(row)}'
        f"<span>{_age(row['posted'])}</span></span></a></li>"
        for row in rows
    )
    return f'<nav id="queue" aria-label="Open questions"><ol>{items}</ol></nav>'


def _next_open(waiting: list[sqlite3.Row], saved: int) -> int | None:
    """The open question after the saved one in the board's order, else the newest."""
    after = [row["number"] for row in waiting if row["number"] < saved]
    return after[0] if after else waiting[0]["number"] if waiting else None


def saved_number(target: str) -> int | None | bool:
    """The answer number after a send, None for the plain page, False for any other request."""
    url = urlsplit(target)
    found = re.fullmatch(r"saved=([0-9]{1,9})", url.query)
    if url.path != "/" or (url.query and not found):
        return False
    return int(found[1]) if found else None


def board(
    rows: list[sqlite3.Row],
    saved: int | None = None,
    error: tuple[int, str] | None = None,
    draft: dict | None = None,
) -> str:
    """The page. `saved` names an answer just stored, `error` a refused one with its draft."""
    waiting = [row for row in rows if row["answer"] is None]
    done = [row for row in rows if row["answer"] is not None]
    line = ""
    if saved in {row["number"] for row in done}:
        line = f'<p class="notice" id="saved" role="status">Answer to {saved} saved</p>'
    after = _next_open(waiting, saved) if line else None
    body = ""
    for row in waiting:
        failed = error is not None and error[0] == row["number"]
        body += line if row["number"] == after else ""
        if failed:
            body += (
                '<p class="notice bad" role="alert">Question '
                f"{row['number']} was not saved. "
                f'<a href="#q{row["number"]}">Go to the question</a></p>'
            )
        body += _article(row, draft if failed else None, error[1] if failed and error else "")
    if not waiting:
        body = line + '<p class="empty">No open questions.</p>'
    if done:
        body += '<section class="done"><h2 class="label">Answered, waiting for the agent</h2>'
        body += "".join(map(_article, done)) + "</section>"
    head = (
        f'<h1><span>Decision board</span> <span class="figure">{len(waiting)}</span>'
        '<span class="label">open</span></h1>'
    )
    return document(f"Decision board: {len(waiting)} open", body, head + _index(waiting))
