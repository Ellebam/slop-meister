// Ikarus page, part 2: the world. Objects, layouts, flights and the life-cycle pictures.
// It holds no data source. world.mjs feeds it from the live state, demo.mjs from invented data.
import {TAU, sin, cos, min, max, floor, PI, hypot, clamp, mulberry} from './gl.mjs';

// The state of an agent as one key for its colour: a wait for a refused action or a failure is red, any other wait is amber.
export const stateKey = a => a.state === 'wait' ? (['failed', 'approval'].includes(a.why) ? 'fail' : 'need') : a.state;
// What claims the operator's eye first: red waits, other waits, work, done, idle, gone. The Board and the labels sort by it.
export const attention = a => ({fail: 0, need: 1, work: 2, think: 2, done: 3, harvest: 3, idle: 4, gone: 6})[stateKey(a)] ?? 5;
export const NEED_WORDS = {question: 'question', approval: 'approval', stuck: 'stuck', failed: 'failed', plan: 'plan answer', accept: 'acceptance'};
export function createWorld(opts) {
  const rnd = mulberry(opts.seed || 11);
  const W = {t: 0, epoch: 0, rnd, objs: [], agents: [], projects: [], hubs: {}, machines: [], flights: [], wakes: [], fx: [], pending: [], stamps: [], mode: 'project', portrait: false, lastNeed: -9, maxHero: opts.maxHero || 4, sel: null};
  const add = o => { Object.assign(o, {x: 0, y: 0, z: 0, tx: 0, ty: 0, tz: 0, vis: 1, tvis: 1, kick: 0, seed: rnd(), hits: 0}); W.objs.push(o); if (W.onAdd) W.onAdd(o); return o; };
  // Fixed objects take IDs with #, which no host, project name or snapshot ID contains, so a host named web or you keeps its own card.
  W.core = add({id: '#core', type: 'core', name: 'Fleet heart', sub: 'all agents together', r: 4.6});
  const hub = (key, name, sub, r) => W.hubs[key] = add({id: '#' + key, key, type: 'hub', name, sub, r});
  hub('claude', 'Claude', 'model', 2.1); hub('gpt', 'GPT', 'model', 2.0); hub('vault', 'Vault', 'notes', 1.7); hub('github', 'GitHub', 'code host', 1.7); hub('web', 'Web', 'search', 1.5); hub('you', 'You', 'operator', 1.9); hub('gemini', 'Gemini', 'model', 2.0);
  const HUBS = ['claude', 'gpt', 'vault', 'github', 'web', 'you', 'gemini'].map(k => W.hubs[k]);
  // Model hub Gemini sits between Claude and GPT on the model side so the original six hub slots keep their spacing.
  const HUB_SLOTS = [0, 1, 2, 3, 4, 5, .5];
  // A machine is the viewer, the host that runs the service, or a sender. Its role gives its tone and size, and the service gives the name a person reads.
  W.addMachine = ({id, label = id, role = 'sender'}) => W.machines.push(add({id, type: 'machine', name: label, sub: 'machine', r: role === 'viewer' ? 2.3 : 3, tone: role === 'viewer' ? 'viewer' : 'sender'}));
  // total and done are the cells of the project bar. tick counts the names of invented agents.
  W.addProject = s => { const p = add({id: s.id, type: 'project', name: s.name, sub: 'project', r: 2.2, total: s.total || 1, done: s.done || 0, tick: s.tick || 0, idx: W.projects.length}); W.projects.push(p); return p; };
  W.addAgent = s => { const lead = !!s.lead, a = add({id: s.id, type: 'agent', name: s.name, project: s.project, machine: s.machine, tool: s.tool, lead, r: lead ? 1.6 : 1.35, boss: null,
      state: s.state || 'work', why: '', stateT: 1e9, next: 0, rate: 0, rateNow: 0, progress: s.progress === undefined ? null : s.progress, recent: [], cnt: {files: 0, run: 0, model: 0, talk: 0, world: 0, you: 0},
      over: 0, overP: 0, phase: '', phaseT: 0, end: '', busy: false, merged: false, anchor: null, seat: null, orad: 5, oang: 0, ospeed: .1, otilt: 0, onode: 0, held: 0, since: W.t});
    W.agents.push(a); W.relink(); return a; };
  // Leads go in reporting order: the dispatcher, then the bots and managers below it.
  const depth = (a, n = 0) => a.boss && n < 8 ? depth(a.boss, n + 1) : n;
  W.relink = () => { W.directs = W.agents.filter(a => !a.lead && !a.boss); W.leads = W.agents.filter(a => a.lead).sort((a, b) => depth(a) - depth(b)); };
  // an object leaves at once, with every light that still flies to it or from it
  W.remove = o => { const out = x => x !== o, off = f => f.from !== o && f.to !== o;
    W.objs = W.objs.filter(out); W.agents = W.agents.filter(out); W.machines = W.machines.filter(out); W.projects = W.projects.filter(out); W.projects.forEach((p, i) => p.idx = i);
    W.flights = W.flights.filter(off); W.wakes = W.wakes.filter(w => off(w.f)); W.fx = W.fx.filter(x => x.o !== o); if (W.sel === o) W.sel = null; W.relink(); if (W.onAdd) W.onAdd(null); };
  // Every host the viewer lists gets a machine, silent ones included, and a host it no longer lists leaves. A host that changes its role comes back in the new one.
  // The name rule is the one of snapshot.mjs, which the page cannot load.
  W.setMachines = hosts => { const list = [], ids = [];
    for (const h of hosts) if (typeof h?.id === 'string' && /^[a-z][a-z0-9-]{0,30}$/.test(h.id) && h.id !== 'cursor' && !ids.includes(h.id)) {
      ids.push(h.id); list.push({id: h.id, label: typeof h.label === 'string' && h.label ? h.label.slice(0, 40) : h.id, role: h.role === 'viewer' ? 'viewer' : 'sender'}); }
    W.machines.filter(m => !list.some(h => h.id === m.id && h.role === m.tone)).forEach(m => W.remove(m));
    for (const h of list) { const m = W.machines.find(x => x.id === h.id); if (m) m.name = h.label; else W.addMachine(h); }
    W.machines.sort((a, b) => ids.indexOf(a.id) - ids.indexOf(b.id)); };
  W.relink();
  const workersOf = l => W.agents.filter(x => x.boss === l);

  // The orbit of one agent comes from its id alone, so a reload or another join order gives the same one. The planes differ in tilt and in turn about the vertical axis.
  // A plot with more than about eight agents, four on a phone, widens its orbits by the root of the count, up to GROW times. CALM is the fastest orbit in units a second before the theme's orbit factor.
  const GROW = 1.6, CALM = .3;
  // The plots a bot oversees stand side by side in the ring, and the bot circles the point between their cores whenever both are shown. A bot also manages workers it did not launch, so its crew alone cannot tell this.
  const between = (p, q) => { const o = {mid: true, name: `${p.name} and ${q.name}`}; for (const k of ['x', 'y', 'z', 'tx', 'ty', 'tz']) Object.defineProperty(o, k, {get: () => (p[k] + q[k]) / 2}); return o; };
  const orbitOf = id => { let h = 2166136261; for (let i = 0; i < id.length; i++) h = Math.imul(h ^ id.charCodeAt(i), 16777619); const r = mulberry(h >>> 0);
    return {frac: r(), tilt: (r() * 2 - 1) * 1.2, node: r() * TAU, ang: r() * TAU, pace: .8 + r() * .4}; };
  // A bot sits with the plot where most of its own workers sit (the bots it manages do not count). With none outside its own plot it stays in the bot corner. A bot that manages bots, the dispatcher, always stays there, whatever workers it launched itself.
  const seatOf = a => { if (!a.bot || a.dispatcher || W.agents.some(c => c.boss === a && c.bot)) return a.project; const count = new Map();
    for (const c of W.agents) if (c.boss === a && !c.bot && c.state !== 'gone' && !c.hidden && c.project !== a.project) count.set(c.project, (count.get(c.project) || 0) + 1);
    let best = a.project, top = 0; for (const [p, k] of count) if (k > top || (k === top && p.name < best.name)) { best = p; top = k; }
    return best; };

  // ---- layouts. u is the long axis, v the short one, h the height. Portrait puts u on the screen's vertical; phone spacing follows phone width (W.phone ?? W.portrait).
  W.layout = function (mode) {
    W.mode = mode; const pt = W.portrait, ph = W.phone ?? pt;
    const P = (o, u, v, h) => { if (pt) { o.tx = v; o.tz = u; } else { o.tx = u; o.tz = v; } o.ty = h; };
    W.machines.forEach(m => m.tvis = mode === 'machine' ? 1 : 0); W.projects.forEach(p => p.tvis = mode === 'machine' ? 0 : 1);
    for (const a of W.agents) a.anchor = null;
    const hubRing = (cu, ru, rv, hs) => HUBS.forEach((h, i) => { const a = HUB_SLOTS[i] / 6 * TAU + .5; P(h, cu + ru * cos(a), rv * sin(a), hs[i % hs.length]); });
    if (mode === 'project') {
      P(W.core, 0, 0, 0); hubRing(0, pt ? 12.5 : 11.5, pt ? 9.6 : 11.5 * (W.vs || 1), [3, -2.5, 2, -3, 2.5, -1, 1.5]);
      const ru = pt ? 41 : 36, rv = pt ? 20 : 25.5 * (W.vs || 1), os = ph ? .8 : 1;
      for (const a of W.agents) a.seat = seatOf(a);
      // A plot that holds agents, none of them seated there (the emptied bot corner), is left out of the ring. Each plot keeps its own slot, so the others stay where they are.
      const shown = W.projects.filter(p => !W.agents.some(x => x.project === p) || W.agents.some(x => x.seat === p));
      for (const p of W.projects) if (!shown.includes(p)) p.tvis = 0;
      // The ring keeps one slot per plot, hidden or shown. The plots of one bot go together at the slot of the first of them.
      const ring = [...W.projects];
      for (const names of Object.values(OVERSEES)) { const group = names.map(n => ring.find(p => p.name === n)).filter(Boolean); if (group.length < 2) continue;
        const at = min(...group.map(p => ring.indexOf(p))); for (const p of group) ring.splice(ring.indexOf(p), 1); ring.splice(at, 0, ...group); }
      shown.forEach(p => { const i = ring.indexOf(p), a = i / ring.length * TAU - PI / 2 + .2; P(p, ru * cos(a), rv * sin(a), [1.5, -2, 2.5, -1, -2.5][i % 5]);
        const crew = W.agents.filter(x => x.seat === p), grow = clamp(Math.sqrt(crew.length / (ph ? 4 : 8)), 1, GROW);
        for (const x of crew) { const o = orbitOf(x.id); x.anchor = p; x.orad = (x.lead ? 4.4 + o.frac * 1.2 : 6.4 + o.frac * 2.4) * os * grow; x.oang = o.ang; x.otilt = o.tilt; x.onode = o.node;
          // The angular speed follows the id only, never the role, the crew or the screen orientation, so a lead change, a crew change, a reload, a turn of the phone and a round trip through another layout never move the angle. The phone scale only changes the radius. The cap keeps the widest plot calm.
          x.ospeed = min(.04 / Math.pow((6.4 + o.frac * 2.4) / 5, 1.5) * o.pace, CALM / ((6.4 + o.frac * 2.4) * GROW)); x.held = 0; } });
      for (const a of W.agents) { const plots = a.bot && Object.hasOwn(OVERSEES, a.name) ? OVERSEES[a.name].map(n => shown.find(p => p.name === n)) : null; if (plots?.every(Boolean)) a.anchor = between(...plots); }
    } else if (mode === 'machine') {
      // Up to four senders stand side by side on the short axis, far enough apart that their orbits do not cross. Each further four stand in a row behind, so the machine view stays compact. One sender stands where it always stood.
      const senders = W.machines.filter(m => m.tone === 'sender'), rows = Math.min(4, senders.length); senders.forEach((m, i) => P(m, -21 - Math.floor(i / 4) * 32, (i % 4 - (rows - 1) / 2) * 32, 0));
      for (const m of W.machines) if (m.tone === 'viewer') P(m, 25, 0, 0); P(W.core, 5.5, 0, 0);
      HUBS.forEach((h, i) => { const a = HUB_SLOTS[i] / 6 * TAU + .5; P(h, 5.5 + 3.4 * cos(a), (pt ? 8.6 : 12.5) * sin(a), 3 * cos(a * 2 + 1)); });
      for (const m of W.machines) { const big = m.tone === 'sender', mine = W.agents.filter(a => a.machine === m);
        mine.forEach((a, j) => { a.anchor = m; a.orad = ((big ? 9.6 : 6) + (a.lead ? -2.6 : 0) + (j % 2) * (big ? 3.2 : 1.9)) * (ph ? .82 : 1); a.oang = j / mine.length * TAU; a.ospeed = big ? .03 : .05; a.otilt = big ? .16 : -.24; a.onode = 0; a.held = 40; }); }
    } else {
      // The tree stands above the floor row (a portrait view stretches tiers along z), which holds the fleet heart, its hubs and the plots.
      const you = W.hubs.you, su = ph ? 1.08 : 1, T = (o, r, t) => { o.tx = r; if (pt) { o.ty = 0; o.tz = -t * 2; } else { o.ty = t; o.tz = 0; } };
      const {low, x0} = placeBoss(W, T, ph), base = low - 13, at = (o, r, dx, dz) => { T(o, r, base); o.tx += dx; o.tz += dz; };
      T(you, x0, 14); at(W.core, 0, 0, 0);
      const ring = HUBS.filter(h => h !== you); ring.forEach((h, i) => { const a = i / ring.length * TAU + .5; at(h, 0, 8.6 * cos(a) * su, 8.6 * sin(a) * (ph ? .85 : 1)); });
      const meanX = p => { const xs = W.agents.filter(x => x.project === p).map(x => x.tx); return xs.length ? xs.reduce((s, v) => s + v, 0) / xs.length : 0; };
      const sorted = [...W.projects].sort((p, q) => meanX(p) - meanX(q) || (p.name < q.name ? -1 : 1)), half = sorted.length >> 1, gap = ph ? 7 : 12;
      // Narrow/phone views stand two plots a side in each row and put the next ones in a nearer row, so the floor is no wider than the screen.
      const per = ph || pt ? 2 : 1e9, put = (p, k, s) => at(p, s * (11 + k % per * gap), 0, floor(k / per) * 7);
      sorted.slice(0, half).reverse().forEach((p, k) => put(p, k, -1));
      sorted.slice(half).forEach((p, k) => put(p, k, 1));
    }
  };
  W.fitSpheres = function () { const out = [];
    for (const o of W.objs) { if (o.tvis < .5) continue; if (o.type === 'agent') { if (!o.anchor) out.push({x: o.tx, y: o.ty, z: o.tz, r: o.r * 2.1 + .4}); else if (o.anchor.mid) out.push({x: o.anchor.tx, y: o.anchor.ty, z: o.anchor.tz, r: o.orad + o.r * 2.1 + .4}); continue; }
      let r = o.type === 'project' || o.type === 'machine' ? o.r * 2.3 + 1 : o.r + 1.5; for (const a of W.agents) if (a.anchor === o) r = max(r, a.orad + a.r * 2.1 + .4); out.push({x: o.tx, y: o.ty, z: o.tz, r}); }
    return out; };
  // The angle counts on the wall clock (epoch is the wall time at world time 0), so a reload or a late first snapshot puts every agent at the same place. `still` places every agent at its held time.
  W.place = function (orbitK, still) { for (const a of W.agents) { const an = a.anchor; if (!an) continue; const g = a.oang + ((still ? a.held : W.epoch + W.t)) * a.ospeed * orbitK, dx = cos(g) * a.orad, dz = sin(g) * a.orad, z = dz * cos(a.otilt), c = cos(a.onode), n = sin(a.onode);
    a.tx = an.x + dx * c + z * n; a.ty = an.y + dz * sin(a.otilt); a.tz = an.z - dx * n + z * c; } };

  // ---- actions
  const local = a => W.mode === 'machine' ? a.machine : W.mode === 'project' && a.bot && a.seat || a.project;
  W.local = local;
  function launch(from, to, kc, label, o) {
    o = o || {}; if (from.state === 'gone' || (to.state === 'gone' && !o.birth)) return null; const d = hypot(to.tx - from.tx, to.ty - from.ty, to.tz - from.tz);
    const live = W.flights.reduce((n, f) => n + (f.hero ? 1 : 0), 0), hero = o.hero || (live < W.maxHero && rnd() < .4);
    const f = {from, to, kc, label, t0: W.t, dur: clamp(1 + d * .04, 1.1, 2.2) * (hero ? 1.25 : 1), seed: rnd(), seed2: rnd(), hero, onArrive: o.onArrive, reply: !!o.reply};
    W.flights.push(f); from.kick = max(from.kick, .8); W.fx.push({type: 'spawn', o: from, kc, t0: W.t, life: .6}); W.stamps.push(W.t);
    const ag = from.type === 'agent' ? from : to.type === 'agent' ? to : null;
    if (ag) { const r = {label, kc, t: W.t, o: 0}; ag.recent.unshift(r); if (ag.recent.length > 6) ag.recent.pop(); ag.cnt[kc]++; f.rec = r; f.ret = from === ag && !o.noReturn && to !== W.hubs.you; f.dock = to === ag; }
    return f;
  }
  W.launch = launch;
  // the answer to a flight that waited for its real result
  W.launchBack = (from, to, kc, rec, onArrive) => { if (from.state === 'gone' || to.state === 'gone') return null; const d = hypot(to.tx - from.tx, to.ty - from.ty, to.tz - from.tz);
    const f = {from, to, kc, label: '', t0: W.t, dur: clamp(1 + d * .04, 1.1, 2.2) * .9, seed: rnd(), seed2: rnd(), hero: false, back: true, rec: rec || {o: 0}, onArrive}; W.flights.push(f); return f; };
  // ---- life cycle: task done, overage, harvest, deletion, birth. Every step is a real action, never filler.
  const note = (o, kc, label, life) => W.fx.push({type: 'note', o, kc, t0: W.t, life: life || 2.4, label, top: true});
  const doneFx = a => { W.life.finish++; W.fx.push({type: 'finish', o: a, kc: 'ok', t0: W.t, life: 2.6}); note(a, 'ok', a.over ? 'done again' : 'task done'); };
  const overFx = a => { W.life.over++; W.fx.push({type: 'over', o: a, kc: 'over', t0: W.t, life: 1.8}); note(a, 'over', 'overage · round ' + a.over); };
  function born(a) { a.phase = 'born'; a.phaseT = W.t; a.tvis = 1; W.life.born++; W.fx.push({type: 'born', o: a, kc: 'talk', t0: W.t, life: 2.4});
    W.pending.push({at: W.t + 2.4, fn() { if (a.phase === 'born') a.phase = ''; }}); }
  function finish(a) { a.progress = 1; a.overP = a.over ? 1 : 0; setState(a, 'done'); doneFx(a);
    launch(a, W.hubs.github, 'world', a.over ? 'push · fixes' : 'pull request · GitHub', {hero: true}); }
  function moreWork(a) { a.busy = true; const you = rnd() < .4;
    launch(you ? W.hubs.you : W.hubs.github, a, you ? 'you' : 'world', you ? 'more scope · you' : 'review findings · GitHub', {hero: true, onArrive() { a.busy = false; a.over++; a.overP = 0; setState(a, 'work'); overFx(a); }}); }
  const erase = o => W.fx.push({type: 'erase', o, kc: 'gone', t0: W.t, life: 1.8, seed: rnd()});
  function harvest(a) { a.busy = true; a.state = 'harvest'; a.rateNow = 0; a.stateT = 99; a.since = W.t; const later = (d, fn) => W.pending.push({at: W.t + d, fn});
    launch(a, W.hubs.github, 'world', 'merge · GitHub', {hero: true, noReturn: true, onArrive() { a.merged = true; a.project.done++; }});
    later(.7, () => launch(a, W.hubs.vault, 'files', 'write · vault note', {noReturn: true}));
    later(1.4, () => launch(a, a.boss || W.hubs.you, 'talk', a.boss ? 'report · manager' : 'report · you', {noReturn: true}));
    later(2.1, () => { const L = local(a); launch(a, L, 'run', 'remove · worktree', {hero: true, noReturn: true, onArrive() { erase(L); }}); });
    later(2.8, () => launch(a, W.hubs.github, 'world', 'delete · branch', {noReturn: true, onArrive() { erase(W.hubs.github); die(a, 'harvest'); }})); }
  function stop(a) { a.busy = true; launch(W.hubs.you, a, 'you', 'stop · you', {hero: true, onArrive() { const L = local(a); launch(a, L, 'run', 'remove · worktree', {noReturn: true, onArrive() { erase(L); }}); die(a, 'delete'); }}); }
  // word names an end that is neither a harvest nor a deletion
  function die(a, end, word) { const hv = end === 'harvest'; a.end = end; a.endWord = word || (hv ? 'harvested' : 'deleted'); a.phase = 'dying'; a.phaseT = W.t; a.state = 'gone'; if (W.onAdd) W.onAdd(null); a.why = ''; a.resolving = false; a.rateNow = 0; a.stateT = 1e9; W.life[end]++;
    W.fx.push({type: hv ? 'nova' : 'dissolve', o: a, kc: hv ? 'ok' : 'gone', t0: W.t, life: hv ? 9 : 4}); note(a, hv ? 'ok' : 'gone', a.endWord, 2.6);
    W.pending.push({at: W.t + (hv ? .9 : 2.6), fn() { a.tvis = 0; a.phase = 'gone'; if (W.onGone) W.onGone(a); }}); }
  function birth(a) { const P = a.project; if (P.done >= P.total) P.done = floor(P.total * .3); a.ticket = ++P.tick; a.name = P.name + '-' + a.ticket; a.progress = 0; a.over = 0; a.overP = 0; a.merged = false; a.end = ''; a.recent = []; for (const k in a.cnt) a.cnt[k] = 0;
    launch(a.boss || W.hubs.you, a, a.boss ? 'talk' : 'you', 'dispatch · ' + a.name, {hero: true, birth: true, onArrive() { born(a); a.busy = false; setState(a, 'work'); }}); }
  function setState(a, s, why) { a.state = s; a.why = why || ''; const R = {work: [14, 30], think: [3, 7], idle: [6, 14], wait: [16, 30], done: [4, 6]}[s];
    a.stateT = R[0] + rnd() * (R[1] - R[0]); a.rateNow = s === 'work' ? a.rate : s === 'think' ? .1 : 0; a.next = .3 + rnd() * 1.5; a.since = W.t; }
  Object.assign(W, {setState, finish, moreWork, harvest, stop, die, birth, born, doneFx, overFx, workersOf}); W.backs = 0; W.life = {finish: 0, over: 0, harvest: 0, delete: 0, born: 0};
  W.step = function (dt) {
    W.t += dt; const t = W.t;
    if (W.drive) W.drive(dt);
    for (let i = W.pending.length - 1; i >= 0; i--) if (W.pending[i].at <= t) W.pending.splice(i, 1)[0].fn();
    for (let i = W.flights.length - 1; i >= 0; i--) { const f = W.flights[i]; if (t - f.t0 >= f.dur) { W.flights.splice(i, 1); W.wakes.push({f, t0: t}); if (f.back) { f.to.kick = max(f.to.kick, .5); f.rec.o = t; W.backs++; if (f.onArrive) f.onArrive(); continue; }
      if (f.dock) f.rec.o = t; if (f.ret && f.from.state !== 'gone') W.flights.push({from: f.to, to: f.from, kc: f.kc, label: '', t0: t + .2, dur: f.dur * .9, seed: rnd(), seed2: rnd(), hero: false, back: true, rec: f.rec});
      f.to.kick = 1; f.to.hits++; W.fx.push({type: 'impact', o: f.to, kc: f.kc, t0: t, life: .9, seed: f.seed}); if (f.hero) W.fx.push({type: 'note', o: f.to, kc: f.kc, t0: t, life: 1.5, label: f.label}); if (f.onArrive) f.onArrive(); } }
    for (let i = W.fx.length - 1; i >= 0; i--) if (t - W.fx[i].t0 >= W.fx[i].life) W.fx.splice(i, 1);
    while (W.wakes.length && t - W.wakes[0].t0 > .7) W.wakes.shift();
    while (W.stamps.length && W.stamps[0] < t - 60) W.stamps.shift();
  };
  W.needs = () => W.agents.filter(a => a.state === 'wait');
  W.busy = () => W.agents.filter(a => a.state === 'work' || a.state === 'think').length;
  W.apm = () => Math.round(W.stamps.length * 60 / clamp(W.t, 1, 60));
  W.projProgress = p => clamp((p.done + W.agents.reduce((s, a) => s + (a.project === p && !a.lead && !a.merged && a.state !== 'gone' ? a.progress : 0), 0)) / p.total, 0, 1);
  W.projText = p => p.done + ' of ' + p.total + ' tickets';
  W.fleetProgress = () => { let d = 0, n = 0; for (const p of W.projects) { d += W.projProgress(p) * p.total; n += p.total; } return n ? d / n : 0; };
  W.groupProgress = list => list.length ? list.reduce((s, a) => s + a.progress, 0) / list.length : 0;
  W.stateWord = a => a.state === 'wait' ? 'needs you · ' + NEED_WORDS[a.why] : a.state === 'gone' ? a.endWord : {work: 'working', think: 'thinking', idle: 'idle', done: 'task done', harvest: 'harvest'}[a.state] + (a.over && a.state !== 'harvest' ? ' · overage ' + a.over : '');
  // default flight path: a curved arc. Themes can replace W.path.
  W.path = function (f, k, o) { const a = f.from, b = f.to, dx = b.x - a.x, dy = b.y - a.y, dz = b.z - a.z, d = hypot(dx, dy, dz), l = hypot(dx, dz) || 1, side = (f.seed - .5) * d * .34, lift = d * (.12 + .16 * f.seed2);
    const cx = (a.x + b.x) / 2 - dz / l * side, cy = (a.y + b.y) / 2 + lift, cz = (a.z + b.z) / 2 + dx / l * side, u = 1 - k;
    o[0] = u * u * a.x + 2 * u * k * cx + k * k * b.x; o[1] = u * u * a.y + 2 * u * k * cy + k * k * b.y; o[2] = u * u * a.z + 2 * u * k * cz + k * k * b.z; return o; };
  return W;
}

// The Boss grouping as a tree. A dispatcher, a lead that manages other leads, stands on the top row. The bots below it stand in one row sorted by name, and the workers of each bot hang in a column under it. A worker that manages others stays in its bot's column. Agents that report to nobody stand beside the dispatcher.
// The plots a bot oversees, which the plot layout stands side by side with the bot between them.
// A bot that oversees several projects holds them together, by bot name. The service sends the table, so the page starts with none.
export const OVERSEES = {};
export const byName = (a, b) => a.name.localeCompare(b.name, 'en', {sensitivity: 'base'}) || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0);
const TIER = {top: 10, mid: 3, step: 4.2};
// The rows of the tree: tops (dispatchers), cols (one column each, in left-to-right order) and crew (the agents of each column in its order).
export function bossRows(W) {
  const kids = l => W.agents.filter(x => x.boss === l), col = a => a.lead && (a.bot || !a.boss), leadsOf = l => kids(l).filter(col).sort(byName);
  const cols = [], tops = [], seen = new Set(), roots = W.agents.filter(a => col(a) && !a.boss).sort(byName);
  // every bot under a lead stands in its one row, sorted by name, also a bot under a bot
  // a worker between two bots passes through: the bot below it stands in the row, the worker stays in its own column
  const group = r => { const out = [], go = l => kids(l).filter(c => c.lead).sort(byName).forEach(c => { if (seen.has(c)) return; seen.add(c); if (col(c)) out.push(c); go(c); }); go(r); return out.sort(byName); };
  for (const r of roots) if (leadsOf(r).length || r.dispatcher) { seen.add(r); tops.push(r); cols.push(...group(r)); }
  // a team that reports to nobody stands after the bots of the dispatcher
  for (const l of [...roots, ...W.agents.filter(col).sort(byName)]) if (!seen.has(l)) { seen.add(l); cols.push(l, ...group(l)); }
  const used = new Set(), crewOf = l => kids(l).filter(c => !col(c) && !used.has(c) && used.add(c)).sort(byName).flatMap(c => [c, ...crewOf(c)]);
  return {tops, cols, crew: new Map([...tops, ...cols].map(l => [l, crewOf(l)]))};
}
// The Board lists the leads in the same order, a worker that manages others right after its bot.
export const bossOrder = W => { const {tops, cols, crew} = bossRows(W); return [...tops, ...cols].flatMap(l => [l, ...crew.get(l).filter(c => c.lead)]); };

// T(o, r, t) puts o at column r and tier t. A higher tier stands higher on a landscape screen and farther away on a portrait one.
function placeBoss(W, T, ph) {
  const gap = ph ? 5.5 : 9, side = ph ? 4.4 : 6.5, {tops, cols, crew} = bossRows(W), xs = new Map();
  // A long crew wraps into side-by-side sub-columns under its bot, keeping any managing worker strictly above its reports.
  const rows = 5, sub = ph ? 4 : 5, wide = l => max(1, Math.ceil(crew.get(l).length / rows)), span = cols.reduce((s, l) => s + (wide(l) - 1) * sub, 0) + max(0, cols.length - 1) * gap;
  let at = -span / 2; for (const l of cols) { const w = (wide(l) - 1) * sub; xs.set(l, at + w / 2); T(l, at + w / 2, TIER.mid); at += w + gap; }
  let low = cols.length ? TIER.mid : TIER.top;
  for (const l of cols) {
    const k = wide(l), colH = new Array(k).fill(0), rowOf = new Map(), colOf = new Map();
    for (const w of crew.get(l)) {
      const minRow = w.boss === l ? 0 : (rowOf.get(w.boss) ?? 0) + 1, pref = colOf.get(w.boss) ?? 0;
      let bestC = 0, bestR = Infinity;
      for (let c = 0; c < k; c++) { const r = max(colH[c], minRow); if (r < bestR || (r === bestR && c === pref)) { bestR = r; bestC = c; } }
      colH[bestC] = bestR + 1; rowOf.set(w, bestR); colOf.set(w, bestC);
      const t = TIER.mid - TIER.step * (bestR + 1);
      T(w, xs.get(l) + (bestC - (k - 1) / 2) * sub, t); low = min(low, t);
    }
  }
  const under = (l, d, n = 0) => !!l.boss && n < 8 && (l.boss === d || under(l.boss, d, n + 1));
  const centre = new Map(tops.map(d => { const v = cols.filter(l => under(l, d)).map(l => xs.get(l)); return [d, v.length ? (min(...v) + max(...v)) / 2 : 0]; }));
  for (const d of tops) T(d, centre.get(d), TIER.top);
  // the workers of a dispatcher and the agents that report to you stand beside the first dispatcher, the nearest ones first
  const beside = [...tops.flatMap(d => crew.get(d)), ...[...W.directs].sort(byName)], x0 = tops.length ? centre.get(tops[0]) : 0;
  beside.forEach((o, k) => T(o, x0 + (k % 2 ? -1 : 1) * (side * 1.6 + (k >> 1) * side), TIER.top));
  return {low, x0};
}
