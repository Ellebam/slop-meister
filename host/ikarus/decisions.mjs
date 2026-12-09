// Decisions: the open questions of the decision board inside Ikarus. The page reads them from the board and sends each answer to it.
// The Ikarus server sees no question and no answer. This file holds the state and the rules that protect a decision:
// a guard after each change of the question, a lock on a question that came by itself, and a hold of 5 s with Undo before an answer leaves.
import {boardApi} from './decisions-api.mjs';
import {EMPTY} from './decisions-form.mjs';
import {view} from './decisions-view.mjs';
import {input} from './decisions-keys.mjs';
import {createUiState} from './ui-state.mjs';
import {attachSheet} from './sheets.mjs';

const GUARD = 700, HOLD = 5000;
const POLL = 30000; // the board has no push route, so the page asks again while it is in view
// why the board stored nothing for a question that is closed
const CLOSED = {taken: 'another answer came first', removed: 'the question was removed from the board', gone: 'the question is no longer on the board'};

export function startDecisions(E, origin) {
  const $ = id => document.getElementById(id), W = E.W, api = boardApi(origin), dz = $('dz'), card = $('card'), board = $('board'), chip = $('g-dz');
  const uiState = E.uiState ?? (E.uiState = createUiState()), saved = uiState.get();
  // sel is the number of the question in the pane. full is the Full screen toggle. list shows the queue in place of the pane where the panel has one column.
  // arm is the time from which a send counts again. lock is the number of a question that takes no send until the operator acts on it. last is the answer that the one-line receipt shows above the question that followed it.
  // held lists the answers that have not left the page yet, the latest last. why has the reason of a question that the board did not store, and fail is the number of the latest one.
  const S = {sel: 0, sort: saved.dz.sort, full: saved.dz.full, list: false, draft: {}, sent: {}, why: {}, fail: 0, confirm: 0, last: null, held: [], back: false, arm: 0, lock: 0, cut: {}};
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
  const baseName = (q, a) => (a?.name ?? q.run).replace(/^bot:/, '') || 'an agent';
  const multiHost = name => {
    const hosts = new Set();
    for (const a of W.agents) if (a.state !== 'gone' && a.name.replace(/^bot:/, '') === name) hosts.add(a.machine?.id ?? '');
    for (const o of D.Q) { const oa = D.agent(o); if (baseName(o, oa) === name) hosts.add(hostIdOf(o, oa)); }
    return hosts.size > 1;
  };
  D.whoKey = q => D.agent(q)?.id || `${q.env || home()}:${q.run || ''}`;
  D.nameOf = q => { const a = D.agent(q), base = baseName(q, a); return multiHost(base) ? `${base} ${hostLabel(q, a)}` : base; }; // a bot shows with its name, and with its host only when the same name spans hosts
  D.draft = q => S.draft[q.n] ??= {...EMPTY, many: [], rank: []};
  D.armed = () => performance.now() >= S.arm;
  // the open questions in the order of the queue
  D.order = () => { const o = D.Q.filter(q => !S.sent[q.n] && !q.closed); return S.sort === 'agent' ? [...new Set(o.map(D.whoKey))].flatMap(k => o.filter(q => D.whoKey(q) === k)) : o; };
  D.heldOf = n => S.held.find(h => h.n === n);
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
  // Each answer stays in the page for its own 5 s with Undo in the receipt. Then it leaves. A later send does not shorten the hold of an earlier one.
  // `ans` is markup that is escaped already. `fields` is what the board gets.
  D.send = (q, how, ans, note, fields) => { if (!D.armed()) return; const l = D.order(), nx = l[l.indexOf(q) + 1] || l.find(o => o !== q);
    S.sent[q.n] = {how, ans, note}; delete S.why[q.n]; if (S.fail === q.n) S.fail = 0; S.last = {n: q.n, at: nx ? nx.n : 0}; S.confirm = 0; S.sel = nx ? nx.n : 0; lock(S.sel);
    const h = {n: q.n, q, how, fields, t: performance.now()}; h.timer = setTimeout(leave, HOLD, h); S.held.push(h); D.guard(); focus(nx); };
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
    if (reply.outcome === 'stored') { if (!S.held.length) S.last = {n: h.n, at: S.sel}; mark(h); } // the bar keeps its place, so nothing jumps under the pointer
    else { delete S.sent[h.n]; if (S.last?.n === h.n) S.last = null; if (reply.outcome) h.q.closed = true;
      S.why[h.n] = `Not stored: ${reply.outcome ? CLOSED[reply.outcome] ?? 'the board says ' + reply.outcome : reply.error}`; S.fail = h.n; D.keep(null, D.shown() !== h.q); }
    refresh(); }
  // a page that closes or leaves the screen may never run its timers again, so each held answer leaves at once
  const flush = () => { for (const h of [...S.held]) leave(h); };

  // ---- the question in the pane
  // The camera goes to the agent that asks. Its card stays shut: the question is in Decisions, and a press on the agent in the scene still opens the card.
  let seen = [null, true], focused = null;
  function focus(q) { const a = q && D.agent(q);
    if (a) { if (!card.hidden) E.select(null); E.select(a, {openCard: false, quiet: true}); }
    else if (focused && W.sel === focused && card.hidden) E.select(null, {quiet: true});
    focused = a || null;
    seen = [W.sel, card.hidden]; }
  // Decisions takes the place of the Agents list. It opens on the question that waits longest, and the keyboard focus goes with it.
  D.toggle = (on = dz.hidden, restoring = false) => { const had = dz.contains(document.activeElement); if (on && !board.hidden) $('board-close').click();
    dz.hidden = !on; S.list = false; S.back = false; S.confirm = 0;
    if (!restoring) uiState.update(s => { if (on) s.panel = 'dz'; else if (s.panel === 'dz') s.panel = null; });
    if (on) { const cur = D.byN(S.sel), q = cur && !S.sent[S.sel] && !cur.closed ? cur : D.order()[0]; S.sel = q ? q.n : 0; if (S.lock !== S.sel) S.lock = 0; if (!restoring) E.select(null); if (card.hidden) focus(q); refresh(); }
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
    S.list = false; S.back = false; if (dz.hidden) { if (!board.hidden) $('board-close').click(); dz.hidden = false; uiState.update(s => { s.panel = 'dz'; }); } E.select(null); focus(q); D.keep(); D.scroll.scrollTop = 0; D.into(); };
  D.nav = dir => { const l = D.order(), at = l.indexOf(D.shown()); if (l.length) D.show(l[at < 0 ? 0 : (at + dir + l.length) % l.length]); };
  // Ikarus opens and closes its card by itself, also from the scene. Decisions follows it without stealing the camera back.
  function watch() { if (W.sel === seen[0] && card.hidden === seen[1]) return; const opened = !card.hidden && seen[1], closed = card.hidden && !seen[1]; seen = [W.sel, card.hidden];
    if (opened) focused = null;
    if (opened && E.phone && !dz.hidden) { dz.hidden = true; S.back = true; uiState.update(s => { if (s.panel === 'dz') s.panel = null; }); } // on the phone a card from the scene takes the place of the sheet, and gives it back
    if (closed && S.back) { S.back = false; dz.hidden = false; uiState.update(s => { s.panel = 'dz'; }); }
    D.keep(); }

  // ---- the board
  // A question that left the board stays when this page answered it, when it was in the pane, or when its send failed. It then reads as closed, so no answer goes away in silence.
  // A question that is still open keeps its object and takes the board's new data, such as a new token after a refused send.
  function merge(fresh) { const old = new Map(D.Q.map(q => [q.n, q])), open = new Set(fresh.map(q => q.n));
    const kept = D.Q.filter(q => !open.has(q.n) && (S.sent[q.n] || q.n === S.sel && !dz.hidden || S.why[q.n]));
    for (const q of kept) if (!S.sent[q.n] && !q.closed) { q.closed = true; S.why[q.n] ??= 'This question is no longer open on the board. It got an answer or was removed in another place.'; }
    D.Q = [...fresh.map(q => old.has(q.n) ? Object.assign(old.get(q.n), q, {closed: false}) : q), ...kept].sort((a, b) => a.posted - b.posted || a.n - b.n); }
  let busy = false, again = false;
  async function refresh() { if (busy) { again = true; return; } busy = true; let got = null;
    try { got = await api.questions(); } catch { /* out of reach */ }
    busy = false; const was = D.shown(), shut = !!was?.closed;
    D.down = !got; if (got) { D.device = got.device; merge(got.questions); }
    // a question that comes to an empty pane came by itself, so it takes no send until the operator acts on it
    if (!dz.hidden && !D.byN(S.sel)) { const q = D.order()[0]; if (q) { S.sel = q.n; lock(q.n); D.guard(); if (card.hidden) focus(q); } }
    // the question in the pane does not move while the operator works on it: only the parts around it change
    D.keep(null, !!was && D.shown() === was && !!was.closed === shut);
    if (again) { again = false; refresh(); } }

  view(D); input(D);
  new MutationObserver(watch).observe(card, {attributes: true, attributeFilter: ['hidden'], childList: true, characterData: true, subtree: true});
  new MutationObserver(() => { if (!board.hidden && !dz.hidden) D.toggle(false); }).observe(board, {attributes: true, attributeFilter: ['hidden']});
  addEventListener('pagehide', flush); document.addEventListener('visibilitychange', () => document.hidden ? flush() : refresh());
  setInterval(() => { if (!document.hidden) refresh(); }, POLL);
  chip.hidden = false; D.keep();
  if (saved.panel === 'dz') { if (E.phone && !card.hidden) { uiState.update(s => { if (s.panel === 'dz') s.panel = null; }); refresh(); } else D.toggle(true, true); } else refresh();
}
