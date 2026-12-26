// Decisions: the open questions of the decision board inside Ikarus. The page reads them from the board and sends each answer to it.
// The Ikarus server sees no question and no answer. This file holds the state and the rules that protect a decision:
// a guard after each change of the question, a lock on a question that came by itself, and a hold of 5 s with Undo for ordinary answers.
import {shownName} from './sim.mjs';
import {boardApi} from './decisions-api.mjs';
import {EMPTY, LIMIT, ansOf, foot} from './decisions-form.mjs';
import {view} from './decisions-view.mjs';
import {input} from './decisions-keys.mjs';
import {createUiState} from './ui-state.mjs';
import {attachSheet} from './sheets.mjs';

const GUARD = 700, HOLD = 5000;
const POLL = 30000; // the board has no push route, so the page asks again while it is in view
const TYPING = 2000, KEPT = 'ikarus-drafts'; // a reload waits for a pause in typing, and the drafts wait in the tab under this name
// why the board stored nothing for a question that is closed
const CLOSED = {taken: 'another answer came first', removed: 'the question was removed from the board', gone: 'the question is no longer on the board'};

// A kept draft comes back field by field, so only a value that fits its question reaches the page and the board.
function draftOf(q, raw) { const text = v => typeof v === 'string' ? v.slice(0, LIMIT) : '', at = v => Number.isInteger(v) && v >= 0 && v < q.opts.length, list = v => Array.isArray(v) ? [...new Set(v.filter(at))] : [];
  const value = v => Number.isInteger(v) && v >= q.min && v <= q.max, range = value(raw.lo) && value(raw.hi) && raw.lo <= raw.hi;
  return {note: text(raw.note), text: text(raw.text), one: at(raw.one) ? raw.one : null, many: list(raw.many), rank: list(raw.rank), num: value(raw.num) ? raw.num : null, lo: range ? raw.lo : null, hi: range ? raw.hi : null}; }

export function startDecisions(E, origin) {
  const $ = id => document.getElementById(id), W = E.W, api = boardApi(origin), dz = $('dz'), card = $('card'), board = $('board'), chip = $('g-dz');
  const uiState = E.uiState ?? (E.uiState = createUiState()), saved = uiState.get();
  // sel is the number of the question in the pane. full is the Full screen toggle. list shows the queue in place of the pane where the panel has one column.
  // arm is the time from which a send counts again. lock is the number of a question that takes no send until the operator acts on it. last is the answer that the one-line receipt shows above the question that followed it.
  // held lists the answers that have not left the page yet, the latest last. why has the reason of a question that the board did not store, and fail is the number of the latest one.
  const S = {sel: 0, sort: saved.dz.sort, full: saved.dz.full, list: false, draft: {}, sent: {}, why: {}, fail: 0, confirm: 0, raw: 0, last: null, held: [], back: false, arm: 0, lock: 0, cut: {}};
  // Q has the questions in the order of the board's time, the longest wait first. down says that the board is out of reach. from is where the mouse pointer was when a question came in.
  const D = {E, W, S, Q: [], device: 'none', down: false, from: null, $, dz, dq: $('dq'), scroll: $('dq-scroll'), foot: $('dq-foot'), bar: $('dz-bar'), grip: $('dz-grip'), chip, cq: $('cq'), card};
  document.body.classList.toggle('touch', matchMedia('(pointer:coarse)').matches);
  D.byN = n => D.Q.find(q => q.n === n);
  // The feed names the agent that owns a Run as <host>:run:<id>, and a bot as <host>:bot:<name>. An empty environment means the board's own host, which is the viewer host.
  const home = () => W.machines.find(m => m.tone === 'viewer')?.id ?? '';
  D.agent = q => { if (!q.run) return null;
    const host = q.env || home();
    if (q.run.startsWith('bot:')) return W.agents.find(a => a.state !== 'gone' && a.id === `${host}:${q.run}`) || null;
    const al = E.aliases ?? {}, key = `${host}:run:${q.run}`, id = Object.hasOwn(al, key) ? al[key] : '';
    return id && W.agents.find(a => a.id === id && a.state !== 'gone') || null; };
  const hostIdOf = (q, a) => a?.machine?.id ?? (q.env || home());
  const hostLabel = (q, a) => a?.machine?.name ?? W.machines.find(m => m.id === hostIdOf(q, a))?.name ?? hostIdOf(q, a);
  const baseName = (q, a) => (a ? shownName(a) : q.run).replace(/^bot:/, '') || 'an agent';
  const multiHost = name => {
    const hosts = new Set();
    for (const a of W.agents) if (a.state !== 'gone' && shownName(a).replace(/^bot:/, '') === name) hosts.add(a.machine?.id ?? '');
    for (const o of D.Q) { const oa = D.agent(o); if (baseName(o, oa) === name) hosts.add(hostIdOf(o, oa)); }
    return hosts.size > 1;
  };
  D.whoKey = q => D.agent(q)?.id || `${q.env || home()}:${q.run || ''}`;
  D.nameOf = q => { const a = D.agent(q), base = baseName(q, a); return multiHost(base) ? `${base} ${hostLabel(q, a)}` : base; }; // a bot shows with its name, and with its host only when the same name spans hosts
  D.draft = q => S.draft[q.n] ??= {...EMPTY, many: [], rank: []};
  D.armed = () => !E.leaving && performance.now() >= S.arm;
  // A question for one more review stands on the card of its agent and not in the queue. Without a card in the scene it waits in the queue.
  const isReview = q => q.acts?.length === 1 && q.acts[0].kind === 'review';
  D.reviewOf = a => a && D.Q.find(q => isReview(q) && !S.sent[q.n] && !q.closed && D.agent(q) === a) || null;
  // the open questions in the order of the queue
  D.order = () => { const o = D.Q.filter(q => !S.sent[q.n] && !q.closed && !(isReview(q) && D.agent(q))); return S.sort === 'agent' ? [...new Set(o.map(D.whoKey))].flatMap(k => o.filter(q => D.whoKey(q) === k)) : o; };
  D.heldOf = n => S.sent[n]?.pending || S.held.find(h => h.n === n);
  D.shown = () => dz.hidden ? null : D.byN(S.sel) || null;
  D.oneColumn = () => S.list && getComputedStyle(D.dq).display === 'none'; // the queue stands in place of the question

  // ---- the rules. The pane goes on to the next open question at once after a send.
  // That question takes no send for a moment: a press that was meant for the question before it answers nothing.
  let armT = 0;
  D.guard = () => { S.arm = performance.now() + GUARD; clearTimeout(armT); armT = setTimeout(() => { for (const b of dz.querySelectorAll('[data-hold]')) { b.removeAttribute('data-hold'); if (!b.hasAttribute('data-lock')) b.removeAttribute('aria-disabled'); } const w = D.foot.querySelector('.why[data-soon]'); if (w && !S.lock) { w.textContent = 'Send is on.'; w.classList.add('on'); w.removeAttribute('data-soon'); } }, GUARD + 30); };
  // A question that came into the pane by itself, after a send or Undo, takes no send until the operator acts on it: a scroll, a choice, a key,
  // the pointer over its text, or one press. That press only switches Send on. So a late second press never answers a question that nobody read.
  D.locked = q => !!q && S.lock === q.n;
  const unread = new Set(); // each question that came by itself and that the operator did not act on yet
  const lock = n => { S.lock = n; if (n) unread.add(n); D.from = null; };
  D.unlock = () => { if (!S.lock) return; unread.delete(S.lock); S.lock = 0; const hold = !D.armed();
    for (const b of D.foot.querySelectorAll('[data-lock]')) { b.removeAttribute('data-lock'); if (!hold) { b.removeAttribute('aria-disabled'); b.classList.add('lit'); } }
    const w = D.foot.querySelector('.why'); if (w) { w.textContent = hold ? 'Send comes on in a moment.' : 'Send is on.'; w.classList.toggle('on', !hold); w.toggleAttribute('data-soon', hold); } D.hint(); }; // the line stays, so no button moves under the pointer. It turns green only when Send is on.
  // Keep immediate replies off the Undo stack so a slow request cannot hide an earlier answer during its 5 s hold.
  // `ans` is markup that is escaped already. `fields` is what the board gets.
  D.send = (q, how, ans, note, fields) => { if (!D.armed()) return; const l = D.order(), nx = l[l.indexOf(q) + 1] || l.find(o => o !== q);
    S.sent[q.n] = {how, ans, note}; delete S.why[q.n]; if (S.fail === q.n) S.fail = 0; S.last = {n: q.n, at: nx ? nx.n : 0}; S.confirm = 0; S.sel = nx ? nx.n : 0; lock(S.sel);
    const h = {n: q.n, q, how, fields, t: performance.now()}; D.guard(); focus(nx);
    if (how === 'quick') { S.sent[q.n].pending = h; leave(h); }
    else { S.held.push(h); h.timer = setTimeout(leave, HOLD, h); } };
  // Undo gives the question of one held answer back as it was, with its draft. The guard holds here too, so the press after Undo sends nothing.
  D.undo = h => { if (!h || h.going) return; clearTimeout(h.timer); S.held.splice(S.held.indexOf(h), 1); delete S.sent[h.n]; S.last = null; S.confirm = 0; S.list = false; S.sel = h.n; lock(h.n); D.guard(); focus(h.q); };
  // a new state of one answer changes only the receipt and the word in the queue row, so a field or a slider in use keeps the finger
  function mark(h) { if (dz.hidden) return; if (S.sel === h.n) return D.keep();
    const w = dz.querySelector(`#dz-body .qrow[data-q="${h.n}"] .wd`); if (w) w.textContent = D.word(h.n);
    const had = D.bar.contains(document.activeElement); D.setBar(D.shown()); if (had) D.into(); }
  // The answer leaves the page, and Undo is over. Only the outcome `stored` counts, and only then the page says "sent":
  // every other reply gives the question back with its draft and the reason.
  async function leave(h) { if (h.going) return; h.going = true; clearTimeout(h.timer); mark(h); let reply;
    try { reply = await (h.how === 'removed' ? api.remove(h.q) : api.answer(h.q, h.fields)); } catch { reply = {error: 'Decisions cannot reach the board. Answer in the chat of the agent.'}; }
    const at = S.held.indexOf(h); if (at >= 0) S.held.splice(at, 1);
    else delete S.sent[h.n].pending;
    if (reply.outcome === 'stored') { if (!S.held.length) S.last = {n: h.n, at: S.sel}; mark(h); } // the bar keeps its place, so nothing jumps under the pointer
    else { delete S.sent[h.n]; if (S.last?.n === h.n) S.last = null; if (reply.outcome) h.q.closed = true;
      S.why[h.n] = `Not stored: ${reply.outcome ? CLOSED[reply.outcome] ?? 'the board says ' + reply.outcome : reply.error}`; S.fail = h.n; D.keep(null, D.shown() !== h.q); }
    refresh(); }
  // a page that closes or leaves the screen may never run its timers again, so each held answer leaves at once
  const flush = () => { for (const h of [...S.held]) leave(h); };

  // ---- the question in the pane
  // Decisions highlights the asking agent without flying the camera into it or disturbing the map layout.
  let seen = [null, true], focused = null;
  function focus(q) { const a = q && D.agent(q);
    if (a) { if (!card.hidden) E.select(null); E.select(a, {openCard: false, quiet: true, fly: false}); }
    else if (focused && W.sel === focused && card.hidden) E.select(null, {quiet: true, fly: false});
    focused = a || null;
    seen = [W.sel, card.hidden]; }
  // Decisions takes the place of the Agents list. It opens on the question that waits longest, and the keyboard focus goes with it.
  D.toggle = (on = dz.hidden, restoring = false) => { const had = dz.contains(document.activeElement); if (on && !board.hidden) $('board-close').click();
    dz.hidden = !on; S.list = false; S.back = false; S.confirm = 0;
    if (!restoring) uiState.update(s => { if (on) s.panel = 'dz'; else if (s.panel === 'dz') s.panel = null; });
    if (on) { const cur = D.byN(S.sel), q = cur && !S.sent[S.sel] && !cur.closed ? cur : D.order()[0]; S.sel = q ? q.n : 0; if (S.lock !== S.sel) S.lock = 0; if (!restoring) E.select(null, {quiet: card.hidden, fly: false}); if (card.hidden) focus(q); refresh(); }
    else focus(null); // a question that nobody acted on stays locked across a close
    D.keep(); if (on) D.into(); else if (had) chip.focus(); };
  E.closeDecisions = () => D.toggle(false);
  attachSheet({
    panel: dz, grip: $('dz-sheet-grip'), defaultFrac: 0.56,
    initialHeight: saved.dz.height,
    onChange: ({height}) => uiState.update(s => { s.dz.height = height; }),
    onLayout: () => E.margins(),
  });
  // a question that came by itself stays locked until the operator acts on it, also after a move away and back
  D.show = (q, locks) => { if (!q) return; if (S.last && q.n !== S.last.at) S.last = null; if (S.fail === q.n) S.fail = 0; S.sel = q.n; S.confirm = 0; locks ||= unread.has(q.n); S.lock = locks ? q.n : 0; if (locks) { lock(q.n); D.guard(); }
    S.list = false; S.back = false; if (dz.hidden) { if (!board.hidden) $('board-close').click(); dz.hidden = false; uiState.update(s => { s.panel = 'dz'; }); } E.select(null, {quiet: card.hidden, fly: false}); focus(q); D.keep(); D.scroll.scrollTop = 0; D.into(); };
  // With `ends` it stops at the first and the last question, and the next question takes no send for a moment. Without, it goes round.
  // A closed question is not in the queue, so its place in time says which open question comes before and after it.
  D.nav = (dir, ends) => { const l = D.order(), q = D.shown(), at = l.indexOf(q), before = () => l.filter(o => D.Q.indexOf(o) < D.Q.indexOf(q)).length, to = at >= 0 ? at + dir : ends ? before() - (dir < 0) : 0; if (!l.length || ends && !l[to]) return false; if (ends) D.guard(); D.show(l[(to + l.length) % l.length]); return true; };
  // Ikarus opens and closes its card by itself, also from the scene. Decisions follows it without stealing the camera back.
  function watch() { if (W.sel === seen[0] && card.hidden === seen[1]) return; const opened = !card.hidden && seen[1], closed = card.hidden && !seen[1]; seen = [W.sel, card.hidden];
    if (opened) focused = null;
    if (opened && E.phone && !dz.hidden) { dz.hidden = true; S.back = true; uiState.update(s => { if (s.panel === 'dz') s.panel = null; }); } // on the phone a card from the scene takes the place of the sheet, and gives it back
    if (closed && S.back) { S.back = false; dz.hidden = false; uiState.update(s => { s.panel = 'dz'; }); }
    D.keep(); }

  // ---- screenshots. Each one comes from the board once while its question is open, and one that does not load says so in its place.
  // A question that left the board keeps none of them, also not in the whole view. A failed load tries again on the next view.
  const shots = new Map(), listed = key => { const [n, p] = key.split('/').map(Number); return !!D.byN(n)?.shots.includes(p); };
  let noDil = false;
  D.mount = async q => {
    const node = D.scroll.querySelector('[data-dil]');
    if (!node) return;
    const draft = D.draft(q);
    const refresh = () => {
      D.scroll.querySelector('[data-answer]').textContent = q.documentError ? 'Question unavailable. Reload the page.' :
        (q.kind === 'text' ? draft.text : ansOf(q,draft)) || 'Complete your answer above.';
      D.foot.innerHTML = foot(D,q);
      D.hint();
    };
    const error = () => { if (node.isConnected) {q.documentError = true; refresh();} };
    let mount;
    try { ({mount} = await import('/dil/question.mjs')); } catch {
      // A viewer without /dil/ routes (such as the Node server) falls back to the escaped plain form.
      noDil = true;
      for (const item of D.Q) item.document = null;
      if (node.isConnected || D.scroll.querySelector('[data-dil]')) D.keep();
      return;
    }
    if (!node.isConnected) return;
    try {
      q.documentError = false;
      const dispose = await mount(node,q.document,pos => api.image(q.n,pos,true),draft,() => {
        typed = performance.now();
        refresh();
      },error);
      if (node.isConnected) D.unmount = dispose;
      else dispose?.();
    } catch {error();}
  };
  D.fill = root => { for (const key of shots.keys()) if (!listed(key)) shots.delete(key);
    if (shown && !listed(shown)) D.unzoom();
    for (const img of root.querySelectorAll('img[data-img]')) { const key = img.dataset.img, [n, p] = key.split('/').map(Number);
      if (!shots.has(key)) shots.set(key, api.image(n, p).catch(() => { shots.delete(key); return ''; }));
      shots.get(key).then(src => { if (src) img.src = src; else img.parentElement.replaceWith(Object.assign(document.createElement('p'), {className: 'sub', textContent: `${img.alt} did not load from the board.`})); }); } };
  // a tap on a screenshot shows it whole over the page, with its place in the row. A tap on it or Escape closes it, and the focus goes back to the screenshot.
  let shown = '';
  function draw() { const o = $('dz-shot'), key = shown, [n, p] = key.split('/').map(Number), l = D.byN(n).shots, pos = `${l.indexOf(p) + 1} of ${l.length}`, [img, word] = o.children;
    o.setAttribute('aria-label', `Close screenshot ${pos}`); img.alt = `Screenshot ${pos}`; img.hidden = true; word.textContent = l.length > 1 ? pos : '';
    Promise.resolve(shots.get(key)).then(src => { if (shown !== key) return; if (src) { img.src = src; img.hidden = false; } else word.textContent = `${pos} · did not load from the board`; }); }
  D.zoom = b => { const img = b.querySelector('img'); if (shown || !img?.src) return; shown = img.dataset.img;
    const o = Object.assign(document.createElement('button'), {type: 'button', id: 'dz-shot'}); o.append(document.createElement('img'), document.createElement('span')); o.addEventListener('click', () => { D.guard(); D.unzoom(); }); // the second press of a double press sends nothing
    D.swipe(o, () => [o.firstChild], turn); document.body.append(o); draw(); o.focus(); };
  function turn(dir) { const o = $('dz-shot'), [n, p] = shown.split('/').map(Number), l = D.byN(n)?.shots ?? [], to = l[l.indexOf(p) + dir]; if (!o || !to) return false; shown = `${n}/${to}`; draw(); D.slide([o.firstChild], dir * 80); return true; }
  D.unzoom = () => { const o = $('dz-shot'); if (!o) return false; o.remove(); const b = D.scroll.querySelector(`[data-img="${shown}"]`)?.parentElement || D.scroll.querySelector('.shot') || $('dq-title'); /* one that did not load has no button, so the first one takes the focus and a second Enter sends nothing. A question that the board closed has none. */ b.focus({preventScroll: true}); shown = ''; return true; };
  D.scroll.addEventListener('click', e => { const b = e.target.closest('.shot'); if (b) D.zoom(b); });
  addEventListener('keydown', e => { if (!shown) return; const dir = !(e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) && {ArrowLeft: -1, ArrowRight: 1}[e.key]; // before the keys of Decisions, so a key does one thing
    if (e.key === 'Escape') D.unzoom(); else if (dir) { e.preventDefault(); if (!e.repeat) turn(dir); } else if (e.key === 'Tab') e.preventDefault(); // the focus stays on the screenshot
    else if (e.key.length > 1 || e.ctrlKey || e.metaKey) return; else if (e.key.toLowerCase() === 'z' && S.held.length) { D.unzoom(); return; } // Z still takes back an answer, any other letter does not change the question behind it
    e.stopImmediatePropagation(); }, true);

  // ---- a reload for a new release (app.mjs). It waits while an answer is held or on its way, while a "not stored" notice stands, and while the operator types.
  // The drafts of the open questions and the question in the pane wait in the tab, and the next page takes them at its first read of the board.
  // With `E.leaving` the old page stays in use until the new one arrives. It sends nothing in that time, and it stores its drafts again when it goes.
  let typed = -TYPING, kept = null; try { kept = JSON.parse(sessionStorage.getItem(KEPT)); } catch { /* no storage, or no JSON */ }
  dz.addEventListener('input', () => { typed = performance.now(); });
  E.keepDrafts = () => !S.held.length && !S.fail && !Object.values(S.sent).some(s => s.pending) && performance.now() - typed >= TYPING && store();
  function store() { if (kept) return true; // the board gave no question yet, so the stored drafts stay as they are
    try { sessionStorage.setItem(KEPT, JSON.stringify({open: !dz.hidden, sel: S.sel, draft: Object.fromEntries(D.order().filter(q => S.draft[q.n]).map(q => [q.n, S.draft[q.n]]))})); return true; } catch { return false; } }
  function takeDrafts() { for (const q of D.order()) { const raw = kept.draft?.[q.n]; if (raw && typeof raw === 'object') S.draft[q.n] = draftOf(q, raw); } sessionStorage.removeItem(KEPT); }

  // ---- the board
  // A question that left the board stays when this page answered it, when it was in the pane, or when its send failed. It then reads as closed, so no answer goes away in silence.
  // A question that is still open keeps its object and takes the board's new data, such as a new token after a refused send.
  function merge(fresh) { const old = new Map(D.Q.map(q => [q.n, q])), open = new Set(fresh.map(q => q.n));
    if (noDil) for (const q of fresh) q.document = null;
    const kept = D.Q.filter(q => !open.has(q.n) && (S.sent[q.n] || q.n === S.sel && !dz.hidden || S.why[q.n]));
    for (const q of kept) q.shots = []; // the board deleted them with the answer or the removal
    for (const q of kept) if (!S.sent[q.n] && !q.closed) { q.closed = true; S.why[q.n] ??= 'This question is no longer open on the board. It got an answer or was removed in another place.'; }
    D.Q = [...fresh.map(q => old.has(q.n) ? Object.assign(old.get(q.n), q, {closed: false}) : q), ...kept].sort((a, b) => a.posted - b.posted || a.n - b.n); }
  let busy = false, again = false;
  async function refresh() { if (busy) { again = true; return; } busy = true; let got = null;
    try { got = await api.questions(); } catch { /* out of reach */ }
    busy = false; const was = D.shown(), shut = !!was?.closed;
    D.down = !got; if (got) { D.device = got.device; merge(got.questions); if (kept) takeDrafts(); }
    // a question that comes to an empty pane came by itself, so it takes no send until the operator acts on it
    if (!dz.hidden && !D.byN(S.sel)) { const l = D.order(), q = l.find(o => o.n === kept?.sel) ?? l[0]; if (q) { S.sel = q.n; lock(q.n); D.guard(); if (card.hidden) focus(q); } }
    if (got) kept = null;
    // the question in the pane does not move while the operator works on it: only the parts around it change
    D.keep(null, !!was && D.shown() === was && !!was.closed === shut);
    if (again) { again = false; refresh(); } }

  // The button stays the same element while the card draws again. A press counts only for the question that the card shows, never for the next one that is on its way.
  const review = $('card-review'), shows = () => $('card-limit').dataset.n; let aimed = '', asking = false;
  review.addEventListener('pointerdown', () => { aimed = shows(); });
  review.addEventListener('keydown', e => { if (e.repeat) e.preventDefault(); });
  review.addEventListener('click', async e => { const q = D.reviewOf(W.sel), err = review.nextElementSibling; if (asking || !q || !D.armed() || String(q.n) !== shows() || e.detail && String(q.n) !== aimed) return;
    asking = true; review.setAttribute('aria-busy', 'true'); err.hidden = true; let reply;
    try { reply = await api.answer(q, [['action', '1']]); } catch { reply = {error: 'Decisions cannot reach the board. Answer in the chat of the agent.'}; }
    asking = false; review.removeAttribute('aria-busy');
    if (reply.outcome) D.Q = D.Q.filter(o => o !== q);
    if (reply.outcome !== 'stored') { err.textContent = `Not stored: ${reply.outcome ? CLOSED[reply.outcome] ?? 'the board says ' + reply.outcome : reply.error}`; err.hidden = false; }
    refresh(); });

  view(D); input(D);
  new MutationObserver(watch).observe(card, {attributes: true, attributeFilter: ['hidden'], childList: true, characterData: true, subtree: true});
  new MutationObserver(() => { if (!board.hidden && !dz.hidden) D.toggle(false); }).observe(board, {attributes: true, attributeFilter: ['hidden']});
  addEventListener('pagehide', () => { if (E.leaving) store(); flush(); }); document.addEventListener('visibilitychange', () => document.hidden ? flush() : refresh());
  setInterval(() => { if (!document.hidden) refresh(); }, POLL);
  chip.hidden = false; D.keep();
  if (saved.panel === 'dz' || kept?.open === true) { // another tab can change the shared panel setting
    if (E.phone && !card.hidden) { uiState.update(s => { if (s.panel === 'dz') s.panel = null; }); refresh(); } else D.toggle(true, true); } else refresh();
}
