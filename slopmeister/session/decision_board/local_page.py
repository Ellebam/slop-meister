"""The local board's one answer page, served on GET / when Ikarus is not used.

It reads and answers through the same JSON routes as Ikarus and draws every value as text.
"""

import base64
import hashlib

STYLE = """
body{font:16px/1.4 system-ui,sans-serif;margin:0 auto;max-width:44rem;padding:1rem}
form{border:1px solid #8888;border-radius:8px;margin:1rem 0;padding:1rem}
h2{font-size:1.1rem;margin:0 0 .5rem}.meta{color:#777;font-size:.85rem}
label{display:block;margin:.25rem 0}textarea{box-sizing:border-box;width:100%}
table{border-collapse:collapse;margin:.5rem 0}td,th{border:1px solid #8888;padding:.25rem .5rem}
pre{white-space:pre-wrap;word-break:break-word}button{margin:.5rem .5rem 0 0}
@media (prefers-color-scheme:dark){body{background:#111;color:#eee}}
"""

SCRIPT = """
"use strict";
const list = document.getElementById("questions");
const status = document.getElementById("status");
const OUTCOMES = {stored: "Saved.", taken: "Already answered.", removed: "Removed.",
  gone: "This question is gone."};
function el(tag, text, cls) {
  const node = document.createElement(tag);
  if (text !== undefined) node.textContent = text;
  if (cls) node.className = cls;
  return node;
}
function field(type, name, value, label) {
  const box = el("label");
  const input = el("input");
  Object.assign(input, {type, name, value: String(value)});
  box.append(input, " ", label);
  return box;
}
function table(spec) {
  const node = el("table");
  const head = el("tr");
  spec.headers.forEach((cell) => head.append(el("th", cell)));
  node.append(head);
  spec.rows.forEach((row) => {
    const line = el("tr");
    row.forEach((cell) => line.append(el("td", cell)));
    node.append(line);
  });
  return node;
}
function slider(spec, count) {
  const box = el("div");
  for (let i = 0; i < count; i++) {
    const shown = el("output");
    const input = el("input");
    Object.assign(input, {type: "range", name: "value", min: spec.min, max: spec.max,
      value: i ? spec.max : spec.min});
    shown.textContent = input.value;
    input.addEventListener("input", () => { shown.textContent = input.value; });
    box.append(input, " ", shown, el("br"));
  }
  box.append(field("checkbox", "use", "yes", "Use this selection"));
  return box;
}
function choices(q, form) {
  const kind = q.input.type;
  if (kind === "number" || kind === "range") {
    form.append(slider(q.input, kind === "number" ? 1 : 2));
  } else if (kind === "rank") {
    q.options.forEach((_, rank) => {
      const pick = el("select");
      pick.name = "value";
      pick.append(el("option", "Rank " + (rank + 1)));
      pick.firstChild.value = "";
      q.options.forEach((option, i) => {
        const item = el("option", option);
        item.value = String(i + 1);
        pick.append(item);
      });
      form.append(pick, el("br"));
    });
  } else {
    const multiple = kind === "multiple";
    q.options.forEach((option, i) => form.append(
      field(multiple ? "checkbox" : "radio", multiple ? "value" : "choice", i + 1, option)));
  }
}
function actions(q, form) {
  q.actions.forEach((action, i) => {
    form.append(el("h3", (i + 1) + ". " + action.kind));
    Object.entries(action.target).forEach(
      ([key, value]) => form.append(el("div", key + ": " + value)));
    if (action.text) form.append(el("pre", action.text));
    form.append(el("pre", action.command));
    const press = el("button", "Approve " + (i + 1));
    Object.assign(press, {name: "action", value: String(i + 1)});
    form.append(press);
  });
  if (q.approve_all) {
    const all = el("button", "Approve all");
    Object.assign(all, {name: "action", value: "all"});
    form.append(all);
  }
}
async function send(path, body, form) {
  const reply = await fetch(path, {method: "POST", body});
  const data = await reply.json();
  const said = data.error || OUTCOMES[data.outcome] || data.outcome;
  status.textContent = "Question " + data.number + ": " + said;
  // A refused answer keeps its form, and an accepted one leaves the other drafts alone.
  if (!reply.ok) return;
  form.remove();
  if (!list.children.length) list.append(el("p", "No open questions."));
}
function card(q) {
  const form = el("form");
  form.append(el("h2", q.number + ". " + q.title));
  form.append(el("div", [q.run, q.plot].filter(Boolean).join(" · "), "meta"));
  if (q.context) form.append(el("p", q.context));
  if (q.recommendation) form.append(el("p", "Recommendation: " + q.recommendation));
  if (q.table) form.append(table(q.table));
  if (q.actions) actions(q, form); else choices(q, form);
  const note = el("textarea");
  Object.assign(note, {name: "note", rows: 2, placeholder: "Answer or note"});
  form.append(note);
  form.append(el("button", q.actions ? "Send note" : "Send"));
  const remove = el("button", "Remove");
  remove.type = "button";
  remove.addEventListener("click", () => send("/api/remove/" + q.number,
    new URLSearchParams({token: q.token}), form));
  form.append(remove);
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    const body = new URLSearchParams(new FormData(form, event.submitter));
    body.append("token", q.token);
    send("/api/answer/" + q.number, body, form);
  });
  return form;
}
async function load() {
  try {
    const reply = await fetch("/api/questions", {cache: "no-store"});
    const data = await reply.json();
    if (data.error) throw new Error(data.error);
    list.replaceChildren(...data.questions.map(card));
    if (!data.questions.length) list.append(el("p", "No open questions."));
  } catch (error) {
    status.textContent = "The board did not answer: " + error.message;
  }
}
load();
"""


def _hash(text: str) -> str:
    return "'sha256-" + base64.b64encode(hashlib.sha256(text.encode()).digest()).decode() + "'"


BODY = (
    "<!doctype html><html lang=en><head><meta charset=utf-8>"
    '<meta name=viewport content="width=device-width,initial-scale=1">'
    f"<title>Decision board</title><style>{STYLE}</style></head><body>"
    "<h1>Decision board</h1><p id=status role=status></p><div id=questions></div>"
    f"<script>{SCRIPT}</script></body></html>"
)
HEADERS = {
    "Content-Type": "text/html; charset=utf-8",
    "Content-Security-Policy": (
        f"default-src 'none'; script-src {_hash(SCRIPT)}; style-src {_hash(STYLE)};"
        " connect-src 'self'; form-action 'none'; base-uri 'none'; frame-ancestors 'none'"
    ),
    "Cache-Control": "no-store",
    "X-Content-Type-Options": "nosniff",
    "Referrer-Policy": "no-referrer",
}
