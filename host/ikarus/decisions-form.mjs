// The controls of one question, the fields they send to the board, and the buttons at the lower edge of the question.
// Positions in the page count from zero. The board counts options and actions from one.
import {esc, inline, linkify, quote} from './decisions-md.mjs';

export const LIMIT = 4000; // the board's limit for a written answer and a note
export const KIND = {action: 'approval', rank: 'rank', one: 'one choice', many: 'several choices', number: 'number', range: 'range', text: 'written answer', none: 'not for this page'};
export const EMPTY = {note: '', one: null, many: [], rank: [], num: null, lo: null, hi: null, text: ''};
// The board skill puts the recommended option first when the question carries a recommendation. Only one choice has a button that sends it.
const recOf = q => !q.document && q.kind === 'one' && q.rec ? 0 : -1;

const key = i => i < 9 ? `<kbd>${i + 1}</kbd>` : '';
export const count = (len, cut, always) => `<p class="cnt${len >= LIMIT * .9 ? ' warn' : ''}" data-cnt${always || cut || len >= LIMIT * .75 ? '' : ' hidden'}>${len.toLocaleString('en')} of ${LIMIT.toLocaleString('en')} characters${len >= LIMIT ? ' · the limit' : ''}${cut && len >= LIMIT ? ' · the pasted text was cut' : ''}</p>`;
// the exact target of an action in one line, for the place beside its button
const targetLine = a => { const t = Object.fromEntries(a.target), head = t.head ? ` · head ${t.head.slice(0, 12)}` : '', pr = `${t.repository ?? ''} #${t.pull_request ?? ''}`;
  return a.kind === 'merge' ? `${pr} into ${t.branch}${head}` : a.kind === 'push' ? `${t.branch} to ${t.remote}${head}` : a.kind === 'commit' ? `${t.branch} in ${t.directory}${head}` : a.kind === 'review' ? `${t.task} · ${t.stage} review after ${t.used}` : pr; };

export function form(q, d, cut, raw) {
  if (q.document) return '<output data-answer>' + esc((q.kind === 'text' ? d.text : ansOf(q,d)) || 'Complete your answer above.') + '</output>';
  if (q.kind === 'one') return `<div class="opts" role="radiogroup" aria-label="Choose one">${q.opts.map((o, i) => `<label class="opt"><input type="radio" name="one${q.n}" data-one="${i}" ${d.one === i ? 'checked' : ''}><span>${inline(o)}</span>${recOf(q) === i ? '<em>recommended</em>' : ''}${key(i)}</label>`).join('')}</div>`;
  if (q.kind === 'many') return `<div class="opts" role="group" aria-label="Choose one or more">${q.opts.map((o, i) => `<label class="opt"><input type="checkbox" data-many="${i}" ${d.many.includes(i) ? 'checked' : ''}><span>${inline(o)}</span>${key(i)}</label>`).join('')}</div>`;
  if (q.kind === 'rank') return `<div class="opts rks" role="group" aria-label="Rank the options">${q.opts.map((o, i) => { const at = d.rank.indexOf(i); return `<button type="button" class="opt rk ${at >= 0 ? 'on' : ''}" data-rank="${i}" aria-pressed="${at >= 0}"><i>${at >= 0 ? at + 1 : ''}</i><span>${inline(o, false)}</span>${key(i)}</button>`; }).join('')}</div><p class="sub">Press the options in your order. Press one again to take it out.</p>`;
  if (q.kind === 'number') { const v = d.num, p = v === null ? 0 : (v - q.min) / (q.max - q.min) * 100;
    return `<div class="num"><div class="read"><button type="button" class="step" data-step="-1" aria-label="One less">−</button><b class="${v === null ? 'unset' : ''}">${v === null ? 'not set' : v}</b><button type="button" class="step" data-step="1" aria-label="One more">+</button><span class="cap"></span>${v === null ? '' : '<button type="button" class="pill" data-clear>Clear</button>'}</div>
<input type="range" aria-label="Value" class="${v === null ? 'unset' : ''}" min="${q.min}" max="${q.max}" value="${v ?? q.min}" data-num data-css="--p:${p}"><div class="ends"><span>${q.min}</span><span>${q.max}</span></div></div>`; }
  if (q.kind === 'range') { const set = d.lo !== null, lo = d.lo ?? q.min, hi = d.hi ?? q.max, w = q.max - q.min;
    const end = (k, cap, v) => `<div class="read"><span class="cap">${cap}</span><button type="button" class="step" data-rstep="${k},-1" aria-label="${cap}, one less">−</button><b class="${set ? '' : 'unset'}">${set ? v : 'not set'}</b><button type="button" class="step" data-rstep="${k},1" aria-label="${cap}, one more">+</button></div>`;
    return `<div class="num">${end('lo', 'Lower value', lo)}${end('hi', 'Upper value', hi)}
<div class="dual" data-css="--a:${(lo - q.min) / w * 100};--b:${(hi - q.min) / w * 100}"><input type="range" aria-label="Lower value" class="${set ? '' : 'unset'}" min="${q.min}" max="${q.max}" value="${lo}" data-r="lo" data-css="z-index:${lo - q.min > w / 2 ? 2 : 0}"><input type="range" aria-label="Upper value" class="${set ? '' : 'unset'}" min="${q.min}" max="${q.max}" value="${hi}" data-r="hi"></div>
<div class="ends"><span>${q.min}</span>${set ? '<button type="button" class="pill" data-clear>Clear</button>' : ''}<span>${q.max}</span></div></div>`; }
  if (q.kind === 'text') return `<textarea aria-label="Your answer" rows="4" maxlength="${LIMIT}" placeholder="Write your answer" data-text>${esc(d.text)}</textarea>${count(d.text.length, cut, true)}`;
  if (q.kind === 'none') return '<p class="sub">Decisions cannot answer this kind of question. Answer in the chat of the agent.</p>';
  // every stored action with its whole target, its exact command and its text
  const only = q.all ? ' only' : '';
  return q.acts.map(a => `<div class="act md"><p>Approves${only} this ${esc(a.name)} once</p><h4>Target</h4><div class="facts">${a.target.map(([k, v]) => `<div class="kv"><span class="k">${esc(k.replace(/_/g, ' '))}</span><span class="v">${linkify(v)}</span></div>`).join('')}</div><h4>Command</h4><code class="cmd">${esc(a.command)}</code>${a.text ? `<h4>${a.label}</h4>${a.kind === 'commit' ? `<p class="ans txt">${linkify(a.text)}</p>` : quote(a.text, raw)}` : ''}</div>`).join('')
    + `<p class="sub">${q.acts.length > 1 ? 'Each approval runs its command once.' : 'The approval runs this command once.'} A note alone approves nothing.</p>`;
}

// the answer of a draft as text, or nothing while the draft is not complete
export const ansOf = (q, d) => q.kind === 'one' ? (d.one !== null ? q.opts[d.one] : '') : q.kind === 'many' ? d.many.map(i => q.opts[i]).join('; ') : q.kind === 'rank' ? (d.rank.length === q.opts.length ? d.rank.map((i, at) => `${at + 1}. ${q.opts[i]}`).join('  ') : '')
  : q.kind === 'number' ? (d.num !== null ? String(d.num) : '') : q.kind === 'range' ? (d.lo !== null && d.hi !== null && d.lo <= d.hi ? `${d.lo} to ${d.hi}` : '') : '';
export const recDraft = q => ({...EMPTY, one: recOf(q)}); // the recommended answer as a draft
// what an approval says in the receipt. `what` is the position of one action from one, or `all`.
export const approval = (q, what) => what === 'all' ? `Approved all ${q.acts.length} actions` : `Approved the ${q.acts[what - 1].name}: ${targetLine(q.acts[what - 1])}`;

// The form fields of one send. `what` is `send`, `rec`, `only` for the note alone, or the value of an approval. A slider counts only with `use`.
// The board parses slider values before checking `use`, so a note alone on a slider still carries valid bounds without `use=yes`.
export function fields(q, d, what) { const note = [['note', (q.kind === 'text' ? d.text : d.note).trim()]], pos = list => list.map(i => ['value', String(i + 1)]);
  if (what === 'only') return [...(q.kind === 'number' ? [['value', String(q.min)]] : q.kind === 'range' ? [['value', String(q.min)], ['value', String(q.max)]] : []), ...note];
  if (q.kind === 'action') return [['action', what], ...note];
  if (what === 'rec') return [['choice', String(recOf(q) + 1)], ...note];
  return [...(q.kind === 'one' ? [['choice', String(d.one + 1)]] : q.kind === 'many' ? pos(d.many) : q.kind === 'rank' ? pos(d.rank) : q.kind === 'number' ? [['value', String(d.num)], ['use', 'yes']] : q.kind === 'range' ? [['value', String(d.lo)], ['value', String(d.hi)], ['use', 'yes']] : []), ...note]; }

// The actions stay at the lower edge of the pane. Each button says what it sends. A note never takes the place of an answer: it goes with it, or alone on its own button.
const WANT = {one: 'Choose an option', many: 'Choose one or more options', number: 'Set a number', range: 'Set both values'};
const verb = l => l.replace(/^([A-Z][^:<]*:) /, '<span class="v">$1</span> '); // the words before the answer are lighter than the answer
export function foot(D, q) { const S = D.S;
  if (S.sent[q.n]) { const nx = D.order()[0]; return nx ? `<div class="acts"><button type="button" class="da go one" data-q="${nx.n}">${verb(`Next: ${inline(nx.title, false)}`)}</button></div>` : ''; }
  if (q.documentError || q.closed || q.kind === 'none') return '';
  const hold = D.armed() ? '' : ' data-hold';
  // the Remove question stands in place of the send buttons: both of its answers are in view, and nothing else can send
  if (S.confirm === q.n) return `<p class="why" role="status">Remove question ${q.n} from the board? ${esc(D.nameOf(q))} gets a notice and no answer.</p><div class="acts"><button type="button" class="da need" data-remove="2"${hold && ' aria-disabled="true"' + hold}>Remove question ${q.n}</button><button type="button" class="da" data-remove="0">Keep question ${q.n}</button></div><p class="keys"></p>`;
  const d = D.draft(q), a = ansOf(q, d), note = d.note.trim(), plus = note ? ' and your note' : '', lk = D.locked(q) ? ' data-lock' : '', dim = hold || lk ? ` aria-disabled="true"${hold}${lk}` : '', n = q.acts?.length;
  const B = (cls, attr, label, off) => `<button type="button" class="da ${cls}" ${attr}${off ? ' disabled' : dim} title="${label.replace(/<[^>]+>/g, '')}">${verb(label)}</button>`, only = note ? B('', 'data-only', 'Send only your note') : '', withNote = note ? ' with your note' : '';
  const cryptic = B('', 'data-cryptic', 'Super cryptic');
  const acts = q.kind === 'action' ? only + q.acts.map((x, i) => B('need', `data-approve="${i + 1}"`, n > 1 ? `Approve${q.all ? ' only' : ''} ${esc(x.name)} ${i + 1}${withNote}` : `Approve this ${esc(x.name)}${withNote}`)).join('') + (q.all ? B('need', 'data-approve="all"', `Approve all ${n} actions${withNote}`) : '')
    : q.kind === 'text' ? B('go', 'data-send', d.text.trim() ? 'Send your written answer' : 'Write your answer to send', !d.text.trim())
    : a ? only + B('go one', 'data-send', `Send: ${inline(a, false)}${plus}`)
    : recOf(q) >= 0 ? only + B('go one', 'data-rec', `Send recommended: ${inline(ansOf(q, recDraft(q)), false)}${plus}`)
    : only + B('go', 'data-send', `${q.kind === 'rank' ? `Rank all ${q.opts.length} options` : WANT[q.kind]} to send`, true);
  // an approval names its exact target beside its button, so the target is in view at each scroll place and on the phone half sheet
  const tgt = q.kind === 'action' ? q.acts.map((x, i) => `<p class="tgt">${n > 1 ? `${i + 1}. ` : ''}${esc(x.name)} · ${esc(targetLine(x))}</p>`).join('') : '';
  return `${tgt}${lk ? '<p class="why" role="status">Send is off until you scroll, choose or press once.</p>' : ''}<div class="acts">${cryptic}${acts}</div><p class="keys"></p>`;
}

// the button that Enter presses. An approval is never one of them.
export const quick = (D, typing) => D.foot.querySelector('.go:not(:disabled)') || typing && D.shown()?.kind === 'action' && D.foot.querySelector('[data-only]') || null;
// the key line names the keys that work now: those of the place where the focus is, and no answer key while the operator works in the scene
export function keys(D, q) { const t = document.activeElement, n = !q.document && q.opts.length ? Math.min(q.opts.length, 9) : 0, turn = `${t && D.own(t) ? '' : '← → or '}J K other question`;
  if (D.S.confirm === q.n) return 'Esc keeps the question';
  if (!D.here) return 'Press in Decisions for the answer keys · J K other question · F full screen';
  if (D.locked(q) && quick(D, false)) return 'Enter switches Send on · ' + turn; // an approval has no button for Enter
  if (t && t.tagName === 'TEXTAREA' && D.dq.contains(t)) { const b = quick(D, true), d = b ? b.dataset : {}, and = b && / and your note$/.test(b.textContent) ? ' and your note' : '';
    return ('only' in d ? 'Ctrl Enter sends only your note, not the approval' : 'rec' in d ? 'Ctrl Enter sends the recommended answer' + and : b ? 'Ctrl Enter sends your answer' + and : q.kind === 'action' ? 'Ctrl Enter sends a note when you wrote one, never the approval' : 'Ctrl Enter sends when the answer is complete') + ' · Esc leaves the field'; }
  return (q.kind === 'action' ? 'A goes to the approval button · W note' : `${n ? `1 to ${n} choose · ` : !q.document && q.kind === 'number' ? '− + change · ' : ''}${q.kind === 'text' ? 'W write · Ctrl Enter sends' : 'Enter sends · W note'}`) + ` · ${turn} · F full screen`; }
