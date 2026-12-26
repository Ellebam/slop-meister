// Ikarus page, part 5: the Agents panel, the list of every agent. All page text goes in through textContent.
import {min} from './gl.mjs';
import {attention, stateKey, bossOrder, byName, planetName, sessionName, shownName} from './sim.mjs';
import {identifiers} from './card.mjs';
import {attachSheet} from './sheets.mjs';

export function addBoard(E, {$, el, setTxt, pct, fill, margins, select}) {
  const {W, uiState} = E, board = $('board'), bBoard = $('b-board'), init = uiState?.get().board;
  let rows = [], heads = [], hosts = [], done = null, doneKey = '', sort = init?.sort ?? 'group', saved = 0;
  const body = $('board-body'), api = {ret: false};
  // Sorted by state: what needs the operator first, then work, then the rest. The Agents panel then lists the agents flat.
  const SORTS = {state: ['need first', (a, b) => attention(a) - attention(b) || shownName(a).localeCompare(shownName(b))], name: ['by name', (a, b) => shownName(a).localeCompare(shownName(b))]};
  const flat = () => W.agents.filter(a => !a.hidden).sort(SORTS[sort][1]);
  // at most this many ember cells after a bar, one per extra round; the state word gives the exact count
  const OVER_CELLS = 4;
  // a session that starts is not on the Agents panel before it shows
  const groups = () => sort !== 'group' ? [{title: 'All agents · ' + SORTS[sort][0], list: flat()}] : allGroups().map(g => ({...g, list: g.list.filter(a => !a.hidden)}));
  function allGroups() { const rank = W.mode === 'boss' ? bossOrder(W) : [], at = l => rank.includes(l) ? rank.indexOf(l) : rank.length;
    if (W.mode === 'boss') return [...W.leads].sort((a, b) => at(a) - at(b) || byName(a, b)).map(l => ({list: [l].concat(W.agents.filter(a => a.boss === l && !a.lead)), lead: l})).concat([{title: 'Report to you', list: W.directs}]);
    if (W.mode === 'machine') return W.machines.map(m => ({title: m.name, list: W.agents.filter(a => a.machine === m)}));
    return W.projects.map(p => ({title: shownName(p), list: W.agents.filter(a => a.project === p), p})); }
  function buildBoard() { rows = []; heads = []; hosts = []; const frag = document.createDocumentFragment(); $('board-title').textContent = 'Agents · ' + (sort === 'group' ? 'by ' + {project: 'planet', machine: 'machine', boss: 'commander'}[W.mode] : SORTS[sort][0]); for (const s of document.querySelectorAll('#board-tools [data-sort]')) s.setAttribute('aria-pressed', String(s.dataset.sort === sort));
    // the live Agents panel opens with the state of each host in every grouping
    if (W.hostText) { const box = el('div', 'hosts'); for (const m of W.hosts) { const p = el('p'); box.append(p); hosts.push({m, p}); } frag.append(box); }
    for (const g of groups()) { const sec = el('section', 'grp'), h = el('h3'), hm = el('span', 'gm'), hb = el('div', 'pbar'), hi = el('i'), gf = el('small', 'gf'); hb.append(hi); const gt = el('span', 'gt', g.title); h.append(gt, hm); sec.append(h, hb); if (g.lead && W.waveText) sec.append(gf); heads.push({g, gt, hm, hb, gf});
      for (const a of g.list) { const b = el('button', 'row'), d = el('i', 'dot'), n = el('span', 'n'), nt = document.createTextNode(''), tg = el('small'), s = el('span', 's'), bar = el('div', 'bar'), pb = el('div', 'pbar'), pi = el('i'), ov = el('span', 'ov'), m = el('small', 'm');
        b.type = 'button'; n.append(nt, tg); pb.append(pi); bar.append(pb, ov); b.append(d, n, s, bar); if (W.metaText) b.append(m);
        b.addEventListener('click', () => { if (E.phone) toggleBoard(false); select(a); api.ret = E.phone; }); sec.append(b); rows.push({a, b, nt, tg, s, bar, pb, ov, m}); }
      frag.append(sec); }
    if (W.doneToday) { done = el('section', 'grp done'); doneKey = ''; frag.append(done); } // Done today closes the Agents panel in every grouping, apart from the running work
    $('board-body').replaceChildren(frag); refreshBoard(); }
  function refreshDone() { const d = W.doneToday(), sums = W.doneSums(d), lines = {hosts: d.hosts.map(h => W.doneHost(h, d.tasks)),
      tasks: d.tasks.map(t => [sessionName(t.name ?? 'private session', t.project), W.doneText(t), t.name, t.project]), sums, empty: d.complete && !d.tasks.length}, key = JSON.stringify(lines);
    if (key === doneKey) return; doneKey = key;
    const h = el('h3'), box = el('div', 'hosts'); h.append(el('span', 'gt', 'Done today')); for (const line of lines.hosts) box.append(el('p', '', line));
    const out = [h, box]; for (const [name, text, original, project] of lines.tasks) { const r = el('div', 'drow'); r.append(el('span', 'n', name), el('small', 'm', text));
      if (project && planetName(project) !== project) r.append(identifiers(el, [original, project].filter(Boolean)));
      out.push(r); }
    if (lines.empty) out.push(el('p', 'sum', 'Nothing docked today')); for (const line of sums) out.push(el('p', 'sum', line)); done.replaceChildren(...out); }
  function refreshBoard() { if (sort !== 'group') { const now = flat(); if (now.length !== rows.length || now.some((a, i) => rows[i].a !== a)) { const at = body.scrollTop; buildBoard(); body.scrollTop = at; return; } }
    for (const h of hosts) setTxt(h.p, h.m.name + ' · ' + W.hostText(h.m)); if (done) refreshDone();
    for (const r of rows) { const a = r.a, name = shownName(a); if (r.nt.data !== name) r.nt.data = name; setTxt(r.tg, W.mode === 'machine' ? shownName(a.project) : a.machine.name); setTxt(r.s, W.stateWord(a));
      const st = stateKey(a), ovFlag = a.over && a.state !== 'gone' ? '1' : '';
      if (r.b.dataset.state !== st) r.b.dataset.state = st;
      if (r.b.dataset.over !== ovFlag) r.b.dataset.over = ovFlag;
      const hasProgress = typeof a.progress === 'number', cells = a.state === 'gone' ? 0 : min(a.over || 0, OVER_CELLS);
      if (r.bar.hidden !== (!hasProgress && !cells)) r.bar.hidden = !hasProgress && !cells;
      if (r.pb.hidden !== !hasProgress) r.pb.hidden = !hasProgress;
      if (hasProgress) fill(r.pb, a.progress, true);
      else if (r.pb.firstChild.style.width !== '0%' || r.pb.dataset.unknown !== undefined) { r.pb.firstChild.style.width = '0%'; delete r.pb.dataset.unknown; }
      if (r.ov.childElementCount !== cells) r.ov.replaceChildren(...Array.from({length: cells}, () => el('i')));
      if (W.metaText) { const sl = a.status === 'connected' ? '' : '1'; if (r.b.dataset.stale !== sl) r.b.dataset.stale = sl; setTxt(r.m, W.metaText(a)); } }
    for (const h of heads) { const g = h.g, p = g.p ? W.projProgress(g.p) : W.groupProgress(g.list.filter(a => !a.lead)), on = g.list.filter(a => !a.faded), busy = on.filter(a => a.state === 'work' || a.state === 'think').length;
      const parts = []; if (g.p) { setTxt(h.gt, shownName(g.p)); parts.push(W.projText(g.p)); } if (typeof p === 'number') parts.push(pct(p)); parts.push(busy + ' of ' + on.length + ' busy');
      if (g.lead) setTxt(h.gt, shownName(g.lead) + ' and team' + (g.lead.boss ? ' · reports to ' + shownName(g.lead.boss) : ''));
      setTxt(h.hm, parts.join(' · '));
      h.hb.hidden = typeof p !== 'number';
      if (typeof p === 'number') fill(h.hb, p, true);
      if (g.lead && W.waveText) setTxt(h.gf, W.waveText(g.lead)); } }
  const sheet = attachSheet({
    panel: board, grip: $('board-grip'), fullBtn: $('board-full'), defaultFrac: 0.56,
    initialHeight: init?.height, initialFull: init?.full,
    onChange: ({height, full}) => uiState?.update(s => { s.board.height = height; s.board.full = full; }),
    onLayout: margins,
  });
  // the Agents panel keeps its place while it is closed, so a card opened from a row returns to it
  function toggleBoard(on, to) { on = on === undefined ? board.hidden : on; if (on && E.phone) select(null); if (!board.hidden) saved = body.scrollTop; if (to && to !== sort) { sort = to; saved = 0; }
    board.hidden = !on; bBoard.setAttribute('aria-pressed', String(on));
    uiState?.update(s => { if (on) { s.panel = 'board'; if (to) s.board.sort = sort; } else if (s.panel === 'board') s.panel = null; });
    if (on) { sheet.apply(); buildBoard(); body.scrollTop = saved; } margins(); }
  for (const s of document.querySelectorAll('#board-tools [data-sort]')) s.addEventListener('click', () => { sort = s.dataset.sort; saved = 0; uiState?.update(st => { st.board.sort = sort; }); buildBoard(); body.scrollTop = 0; });
  return Object.assign(api, {build: buildBoard, refresh: refreshBoard, toggle: toggleBoard, sheet});
}
