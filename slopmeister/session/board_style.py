"""The decision board's one style and one script, with the hashes its CSP pins, docs/board.md."""

import base64
import hashlib

# One hue per plot name, 24 steps. Two names can share a hue, and the card still shows the name.
HUES = 24
HUE_SALT = "661"
_CHIPS = " ".join(f".h{i} {{ --hue: {i * 360 // HUES}; }}" for i in range(HUES))

# The accent --go marks only what the operator can act on, --bad an error and --ok a done mark.
STYLE = (
    """
:root { color-scheme: light dark; --bg: #f3f2ee; --surface: #fbfaf8; --ink: #15171a;
  --dim: #5a5f64; --rule: #d5d3cc; --edge: #7a7e82; --go: #b4410e; --on-go: #fff;
  --tint: #b4410e17; --bad: #b3261e; --bad-tint: #b3261e14; --ok: #17703f; --off: #e7e5df;
  --off-ink: #6b6f73; --chip-ink: #fff; --chip-light: 28%; --chip-sat: 55%;
  --mono: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
  --s1: 4px; --s2: 8px; --s3: 12px; --s4: 16px; --s5: 24px; --s6: 32px; }
@media (prefers-color-scheme: dark) {
  :root { --bg: #101214; --surface: #181b1e; --ink: #ecebe6; --dim: #9ba1a6; --rule: #2b2f33;
    --edge: #747a80; --go: #ffa040; --on-go: #1c1002; --tint: #ffa04021; --bad: #ff8a80;
    --bad-tint: #ff8a8022; --ok: #5fd08f; --off: #1d2124; --off-ink: #868c92;
    --chip-ink: #101214; --chip-light: 72%; --chip-sat: 60%; } }
* { box-sizing: border-box; }
html { -webkit-text-size-adjust: 100%; text-size-adjust: 100%; }
body { background: var(--bg); color: var(--ink);
  font: 16px/24px ui-sans-serif, system-ui, -apple-system, "Segoe UI", Roboto, sans-serif;
  margin: 0 auto; max-width: 42rem; padding: var(--s5) var(--s4) 64px; }
h1, h2, h3, p, ol, fieldset, legend, pre { margin: 0; padding: 0; }
a { color: inherit; text-underline-offset: .2em; }
:focus-visible { outline: 3px solid var(--go); outline-offset: 2px; }
.label { color: var(--dim); font-size: 13px; font-weight: 600; line-height: 18px; }
.meta { color: var(--dim); font-size: 14px; line-height: 20px; }
.number { color: var(--dim); flex: none; font-variant-numeric: tabular-nums; font-weight: 400; }
.text { overflow-wrap: anywhere; white-space: pre-wrap; }
.label + .text { margin-top: var(--s1); }
.code { background: var(--surface); border: 1px solid var(--rule); border-radius: 6px;
  font: 14px/20px var(--mono); margin-top: var(--s2); overflow-wrap: anywhere; padding: var(--s2)
  var(--s3); white-space: pre-wrap; }
.plot { align-items: center; color: var(--dim); display: flex; font-size: 13px; gap: var(--s1);
  line-height: 18px; margin-top: var(--s1); min-width: 0; }
.plot span { background: hsl(var(--hue) var(--chip-sat) var(--chip-light)); border-radius: 4px;
  color: var(--chip-ink); flex: none; font-weight: 600; padding: 0 var(--s1); }
"""
    + _CHIPS
    + """
.notice { background: var(--surface); border-left: 4px solid var(--ok); border-radius: 4px;
  margin-bottom: var(--s5); padding: var(--s3) var(--s4); scroll-margin-top: var(--s4); }
.notice.bad, .surface { background: var(--bad-tint); border-color: var(--bad); }
.error { color: var(--bad); font-weight: 600; margin-top: var(--s3); overflow-wrap: anywhere; }
.error[hidden] { display: none; }
.surface { border-left: 4px solid var(--bad); border-radius: 4px; padding: var(--s4); }
.surface .reason { color: var(--bad); font-weight: 600; }
.toast { align-items: center; background: var(--ink); border-radius: 8px; bottom: var(--s4);
  box-shadow: 0 2px 12px #0006; color: var(--bg); display: flex; gap: var(--s3);
  justify-content: space-between; left: var(--s4); margin: 0 auto; max-width: 40rem;
  padding: var(--s1) var(--s1) var(--s1) var(--s4); position: fixed; right: var(--s4); }
.toast button { background: var(--bg); border-color: var(--bg); color: var(--ink); margin: 0;
  width: auto; }

button, .button { align-items: center; background: var(--go); border: 2px solid var(--go);
  border-radius: 6px; color: var(--on-go); cursor: pointer; display: flex; font: inherit;
  font-weight: 650; justify-content: center; margin-top: var(--s4); min-height: 48px;
  min-width: 44px; padding: var(--s2) var(--s5); text-align: center; text-decoration: none;
  width: 100%; }
.button.inline { display: inline-flex; width: auto; }
.secondary { background: transparent; color: var(--go); }
.ghost { background: transparent; border-color: transparent; color: var(--ink);
  text-decoration: underline; text-underline-offset: .2em; }
button:active, .button:active { filter: brightness(.92); }
button:disabled, [data-closed] summary.button { background: var(--off); border-color: var(--rule);
  color: var(--off-ink); cursor: not-allowed; filter: none; text-decoration: none; }
summary.button { list-style: none; }
summary.button::-webkit-details-marker { display: none; }
.confirm[open] > summary { margin-bottom: 0; }
.confirm .meta { margin-top: var(--s2); }
@media (hover: hover) {
  button:not(:disabled):hover, .button:hover { filter: brightness(1.1); }
  .secondary:not(:disabled):hover { background: var(--tint); filter: none; }
  .ghost:not(:disabled):hover { background: var(--tint); filter: none; }
  [data-closed] summary.button:hover { background: var(--off); }
  label.option:hover, textarea:hover, select:hover { border-color: var(--ink); }
  nav a:hover .title { text-decoration: underline; }
}

body > header { margin-bottom: var(--s5); }
h1 { align-items: baseline; display: flex; flex-wrap: wrap; font-size: 22px; font-weight: 650;
  gap: 0 var(--s3); letter-spacing: -.01em; line-height: 28px; }
.figure { font-size: 32px; font-variant-numeric: tabular-nums; font-weight: 650;
  line-height: 36px; }
nav { margin-top: var(--s4); }
nav ol { border-top: 1px solid var(--rule); list-style: none; max-height: 15rem;
  overflow-y: auto; overscroll-behavior: contain; }
nav a { border-bottom: 1px solid var(--rule); display: block; min-height: 48px;
  padding: var(--s2) 0; text-decoration: none; }
nav .title { -webkit-box-orient: vertical; display: -webkit-box; -webkit-line-clamp: 2;
  font-weight: 550; line-height: 20px; overflow: hidden; overflow-wrap: anywhere; }
nav .meta { align-items: center; display: flex; gap: var(--s2); min-width: 0; white-space: nowrap; }
nav .plot { margin: 0; overflow: hidden; text-overflow: ellipsis; }

main > p { font-size: 17px; }
main > .empty { color: var(--dim); font-size: 20px; line-height: 28px; }
article { border-top: 1px solid var(--rule); padding: var(--s6) 0; scroll-margin-top: var(--s4); }
main > article:first-child, main > .notice + article { border-top: 0; padding-top: 0; }
article > :is(h2, h3) { column-gap: var(--s3); display: flex; font-size: 22px; font-weight: 650;
  letter-spacing: -.01em; line-height: 28px; text-wrap: balance; }
article:target .number { color: var(--go); }
article > .meta { align-items: center; display: flex; justify-content: space-between;
  margin-top: var(--s1); }
.back { align-items: center; display: inline-flex; min-height: 44px; min-width: 44px;
  padding: 0 var(--s2); }
body:not(:has(#queue)) .back { display: none; }
.block, .advice, form { margin-top: var(--s5); }
.advice { background: var(--tint); border-left: 3px solid var(--go); border-radius: 4px;
  padding: var(--s3) var(--s4); }
.advice .text { font-size: 17px; font-weight: 500; line-height: 26px; }
.agree { margin-top: var(--s4); }
.agree button { margin-top: 0; }
.done { border-top: 1px solid var(--rule); padding-top: var(--s5); }
.done > .label { display: block; margin-bottom: var(--s2); }
.done article { border-top: 0; padding: var(--s3) 0 0; }
.done article > h3 { color: var(--dim); font-size: 16px; font-weight: 500; line-height: 24px; }
.done .mark { color: var(--ok); flex: none; font-weight: 700; }
.answer { margin-top: var(--s1); }
.answer .text { font-size: 14px; line-height: 20px; }

fieldset { border: 0; min-inline-size: 0; }
legend { padding: 0; }
label.option { align-items: center; background: var(--surface); border: 1px solid var(--edge);
  border-radius: 6px; cursor: pointer; display: flex; gap: var(--s3); margin-top: var(--s2);
  min-height: 48px; padding: var(--s2) var(--s3); }
label.option:has(:checked) { background: var(--tint); border-color: var(--go);
  box-shadow: inset 0 0 0 1px var(--go); }
label.option:has(:focus-visible) { outline: 3px solid var(--go); outline-offset: 2px; }
.tag { color: var(--go); flex: none; font-size: 13px; font-weight: 650; }
.action { background: var(--surface); border: 1px solid var(--edge); border-radius: 8px;
  margin-top: var(--s3); padding: var(--s4); }
.action .confirm, .action > button { margin-top: var(--s4); }
.comparison { border: 1px solid var(--rule); border-radius: 6px; margin-top: var(--s4);
  overflow-x: auto; }
table { border-collapse: collapse; font-size: 14px; line-height: 20px; min-width: 100%; }
th, td { border-bottom: 1px solid var(--rule); min-width: 8rem; overflow-wrap: normal;
  padding: var(--s2) var(--s3); text-align: start; vertical-align: top; word-break: normal; }
tr:last-child td { border-bottom: 0; }
select, textarea { background: var(--surface); border: 1px solid var(--edge); border-radius: 6px;
  color: var(--ink); display: block; font: inherit; padding: var(--s2) var(--s3); width: 100%; }
select { margin-top: var(--s1); min-height: 44px; }
label.rank { display: block; font-weight: 600; margin-top: var(--s3); }
label.slider { display: block; margin-top: var(--s4); }
.slider .row { display: flex; font-weight: 600; justify-content: space-between; }
.reading { font-variant-numeric: tabular-nums; font-weight: 700; }
.slider .ends { color: var(--dim); display: flex; font-size: 14px; justify-content: space-between; }
input[type=range] { accent-color: var(--go); display: block; height: 44px; margin: 0; width: 100%; }
input[type=checkbox], input[type=radio] { accent-color: var(--go); cursor: pointer; flex: none;
  height: 24px; margin: 0; outline: 0; width: 24px; }
label.label { display: block; margin-bottom: var(--s2); }
fieldset + label.label, .error + label.label { margin-top: var(--s5); }
textarea { min-height: 96px; resize: vertical; }
select:disabled, textarea:disabled, input:disabled, [data-closed] label.option {
  background: var(--off); color: var(--off-ink); cursor: not-allowed; }
[data-closed] label.option:hover, [data-closed] textarea:hover { border-color: var(--edge); }

@media (min-width: 62rem) {
  body { align-items: start; column-gap: 56px; display: grid;
    grid-template-columns: 15rem minmax(0, 1fr); max-width: 90rem; padding: 64px 48px 96px; }
  body > header:has(nav) { margin: 0 -8px; max-height: calc(100vh - 8rem); overflow-y: auto;
    padding: 0 var(--s2) var(--s2); position: sticky; top: 64px; }
  nav ol { max-height: none; overflow: visible; }
  main, .done article { max-width: 43.5rem; }
  article { display: grid; grid-template-columns: minmax(3.5rem, max-content) minmax(0, 1fr);
    scroll-margin-top: var(--s5); }
  article > :is(h2, h3) { column-gap: 0; display: grid; font-size: 24px; grid-column: 1 / -1;
    grid-template-columns: subgrid; line-height: 30px; }
  .done article > h3 { font-size: 16px; line-height: 24px; }
  article > :not(h2, h3) { grid-column: 2; }
  article .number { padding-right: var(--s3); }
  article .back { display: none; }
  button, .button { width: auto; }
  .agree button, .action button, .action summary { width: 100%; }
}
@media (min-width: 84rem) {
  main { max-width: none; }
  .split:has(.brief) { align-items: start; column-gap: 56px; display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr)); }
  form:only-child { max-width: 40rem; }
}
@media (min-width: 84rem) and (min-height: 50rem) {
  .split:has(.brief) form { position: sticky; top: 64px; }
}
"""
)
# Keep every open form node in place, with its focused field, selection and draft.
SCRIPT = """
const pending = new Map();
const find = (selector, root = document) => root.querySelector(selector);
const number = (card) => Number(card.id.slice(1));
function ranks(form) {
  const selects = [...form.querySelectorAll("select")];
  const taken = new Set(selects.map((select) => select.value).filter(Boolean));
  for (const select of selects) {
    for (const option of select.options) {
      const used = taken.has(option.value) && select.value !== option.value;
      option.disabled = option.value !== "" && used;
    }
  }
}
function closeCard(card, reason) {
  card.dataset.closed = "yes";
  for (const control of card.querySelectorAll("button, select, input")) control.disabled = true;
  for (const details of card.querySelectorAll("details")) details.open = false;
  const error = find(".error", card);
  if (error) { error.textContent = reason; error.hidden = false; }
}
document.addEventListener("input", ({target}) => {
  if (!target.form) return;
  target.form.dataset.edited = "yes";
  if (target.type === "range") {
    target.parentElement.querySelector(".reading").textContent = target.value;
    target.form.elements.use.checked = true;
  }
  if (target.tagName === "SELECT") ranks(target.form);
});
document.addEventListener("click", (event) => {
  if (event.target.closest("[data-closed] summary")) event.preventDefault();
  const link = event.target.closest("nav a");
  if (link && !document.getElementById(link.hash.slice(1))) showPending();
  if (event.target.closest(".toast button")) showPending();
});
function notice() {
  find(".toast")?.remove();
  if (!pending.size) return;
  const toast = document.createElement("div");
  toast.className = "toast";
  toast.setAttribute("role", "status");
  const text = document.createElement("span");
  text.textContent = pending.size + " new question" + (pending.size === 1 ? "" : "s");
  const button = document.createElement("button");
  button.type = "button";
  button.textContent = "Show";
  toast.append(text, button);
  document.body.append(toast);
}
function showPending() {
  const main = find("main");
  const cards = [...pending.values()].sort((a, b) => number(b) - number(a));
  pending.clear();
  find(".empty", main)?.remove();
  for (const card of cards) {
    const open = [...main.querySelectorAll(":scope > article")];
    const later = open.find((other) => number(other) < number(card));
    if (later) later.before(card);
    else if (open.length) open.at(-1).after(card);
    else main.prepend(card);
  }
  notice();
  cards[0]?.scrollIntoView();
}
async function fetchBoard() {
  const response = await fetch("/", {mode: "same-origin", redirect: "error"});
  if (!response.ok) throw new Error("board");
  return new DOMParser().parseFromString(await response.text(), "text/html");
}
function updateHeader(next) {
  find(".figure").textContent = find(".figure", next).textContent;
  document.title = next.title;
  const old = find("header nav"), fresh = find("header nav", next);
  if (old && fresh) {
    const top = find("ol", old).scrollTop;
    find("ol", old).replaceChildren(...find("ol", fresh).children);
    find("ol", old).scrollTop = top;
  } else if (old) old.remove();
  else if (fresh) find("header").append(fresh);
}
async function syncBoard() {
  const next = await fetchBoard();
  const main = find("main");
  const open = new Set([...next.querySelectorAll("main > article")].map((card) => card.id));
  const cards = [...main.querySelectorAll(":scope > article")];
  const anchor = cards.find((card) => open.has(card.id) && card.getBoundingClientRect().bottom > 0);
  const before = anchor?.getBoundingClientRect().top;
  updateHeader(next);
  for (const card of cards) {
    if (open.has(card.id)) continue;
    if (card.dataset.closed) continue;
    const edited = [...card.querySelectorAll("form")].some((form) => form.dataset.edited);
    if (edited || card.contains(document.activeElement)) {
      closeCard(card, "This question has closed. Your draft is still here.");
    } else {
      card.remove();
    }
  }
  main.querySelector(":scope > .empty")?.remove();
  main.querySelector(":scope > .done")?.remove();
  pending.clear();
  for (const card of next.querySelectorAll("main > article")) {
    if (!document.getElementById(card.id)) pending.set(card.id, document.importNode(card, true));
  }
  for (const section of next.querySelectorAll("main > .empty, main > .done")) {
    for (const card of section.querySelectorAll("article")) {
      if (document.getElementById(card.id)) card.removeAttribute("id");
    }
    main.append(document.importNode(section, true));
  }
  if (anchor?.isConnected) window.scrollBy(0, anchor.getBoundingClientRect().top - before);
  notice();
}
function saved(card) {
  const main = find("main");
  const cards = [...main.querySelectorAll(":scope > article")]
    .filter((other) => other === card || !other.dataset.closed);
  const at = cards.indexOf(card);
  const next = cards[at + 1] ?? cards[at - 1];
  const line = document.createElement("p");
  line.id = "saved";
  line.className = "notice";
  line.setAttribute("role", "status");
  line.textContent = "Answer to " + number(card) + " saved";
  document.getElementById("saved")?.remove();
  card.remove();
  if (next && next !== card) next.before(line); else main.prepend(line);
  line.scrollIntoView();
  syncBoard().catch(() => {});
}
async function refuse(card, response) {
  const page = new DOMParser().parseFromString(await response.text(), "text/html");
  const reason = find(`#${card.id} .error`, page)?.textContent || find(".reason", page)?.textContent
    || "The board did not save this answer.";
  if (response.status !== 404 && response.status !== 409) {
    const error = find(".error", card);
    error.textContent = reason;
    error.hidden = false;
    error.scrollIntoView({block: "nearest"});
  } else {
    closeCard(card, reason);
  }
}
document.addEventListener("submit", async (event) => {
  const form = event.target;
  const card = form.closest("article");
  if (!card || !form.action.includes("/answer/")) return;
  event.preventDefault();
  if (card.dataset.sending) return;
  card.dataset.sending = "yes";
  const body = new URLSearchParams(new FormData(form, event.submitter));
  const buttons = [...card.querySelectorAll("button")];
  for (const button of buttons) button.disabled = true;
  let response = null;
  try {
    response = await fetch(form.action, {method: "POST", body, redirect: "manual"});
  } catch {}
  delete card.dataset.sending;
  for (const button of buttons) button.disabled = false;
  if (response?.type === "opaqueredirect") saved(card);
  else if (response) await refuse(card, response);
  else {
    const error = find(".error", card);
    error.textContent = "The board could not be reached. Your draft is still here. Send it again.";
    error.hidden = false;
  }
});
async function refreshBoard() {
  try {
    await syncBoard();
  } finally {
    setTimeout(() => refreshBoard().catch(() => {}), 180000);
  }
}
for (const form of document.querySelectorAll("form")) if (find("select", form)) ranks(form);
setTimeout(() => refreshBoard().catch(() => {}), 180000);
"""
SCRIPT_HASH = base64.b64encode(hashlib.sha256(SCRIPT.encode()).digest()).decode()
STYLE_HASH = base64.b64encode(hashlib.sha256(STYLE.encode()).digest()).decode()
HEADERS = {
    "Content-Type": "text/html; charset=utf-8",
    "Content-Security-Policy": (
        f"default-src 'none'; style-src 'sha256-{STYLE_HASH}'; form-action 'self';"
        f" script-src 'sha256-{SCRIPT_HASH}'; connect-src 'self';"
        " base-uri 'none'; frame-ancestors 'none'"
    ),
    "Cache-Control": "no-store",
    # Not no-referrer: under that policy a browser sends "Origin: null" with the board's own form.
    "Referrer-Policy": "same-origin",
    "X-Content-Type-Options": "nosniff",
}
