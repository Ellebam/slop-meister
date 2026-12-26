// Ikarus page, part 2: the world. Objects, layouts, flights and the life-cycle pictures.
// It holds no data source. world.mjs feeds it from the live state, demo.mjs from invented data.
import {TAU, sin, cos, min, max, floor, PI, hypot, clamp, lerp, sstep, mulberry} from './gl.mjs';
import {distances, sizeOf, turnAt} from './rings.mjs';

// The state of an agent as one key for its colour: a wait for a refused action or a failure is red, any other wait is amber.
export const stateKey = a => a.state === 'wait' ? (['failed', 'approval'].includes(a.why) ? 'fail' : 'need') : a.state;
// What claims the operator's eye first: red waits, other waits, work, done, idle, gone. The Board and the labels sort by it.
export const attention = a => ({fail: 0, need: 1, work: 2, think: 2, done: 3, harvest: 3, idle: 4, gone: 6})[stateKey(a)] ?? 5;
// The name rule of a computer is the one of snapshot.mjs, which the page cannot load.
export const isHost = id => typeof id === 'string' && /^[a-z][a-z0-9-]{0,30}$/.test(id) && id !== 'cursor';
// A label comes from outside: no control or direction character, and at most 40 characters.
const labelOf = h => typeof h.label === 'string' && h.label.replace(/\p{C}/gu, '').trim().slice(0, 40) || h.id;
export const NEED_WORDS = {question: 'question', approval: 'approval', stuck: 'stuck', failed: 'failed', plan: 'plan answer', accept: 'acceptance'};
// Every computer and every service is the same block in the same size.
const BLOCK = 1.8;
export function createWorld(opts) {
  const rnd = mulberry(opts.seed || 11);
  const W = {t: 0, epoch: 0, rnd, objs: [], agents: [], projects: [], hubs: {}, machines: [], flights: [], wakes: [], fx: [], pending: [], stamps: [], mode: 'project', shape: {wide: 1, small: 0}, clock: 0, lastNeed: -9, maxHero: opts.maxHero || 4, sel: null};
  const add = o => { Object.assign(o, {x: 0, y: 0, z: 0, tx: 0, ty: 0, tz: 0, vis: 1, tvis: 1, kick: 0, seed: rnd(), hits: 0}); W.objs.push(o); if (W.onAdd) W.onAdd(o); return o; };
  // Fixed objects take IDs with #, which no host, project name or snapshot ID contains, so a host named web or you keeps its own card.
  W.core = add({id: '#core', type: 'core', name: 'Fleet heart', sub: 'all agents together', r: 3.6});
  const hub = (key, name, sub, r) => W.hubs[key] = add({id: '#' + key, key, type: 'hub', name, sub, r});
  hub('claude', 'Claude', 'model', BLOCK); hub('gpt', 'GPT', 'model', BLOCK); hub('gemini', 'Gemini', 'model', BLOCK); hub('github', 'GitHub', 'code host', BLOCK); hub('web', 'Web', 'search', BLOCK); hub('vault', 'Vault', 'notes', BLOCK); hub('you', 'You', 'operator', 1.9);
  // A machine is a computer: the viewer, which is the host that runs the service, a sender, or one that sends only metrics. The service gives the name a person reads.
  W.addMachine = ({id, label = id, role = ''}) => W.machines.push(add({id, type: 'machine', name: label, sub: 'computer', r: BLOCK, tone: role}));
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
  // Every host the viewer lists and every computer with metrics gets one block, silent ones included. One that neither names any more leaves.
  // The metrics give the order, then come the hosts without metrics, so the order of arrival never counts.
  W.setMachines = (hosts, computers = []) => { const list = new Map(), role = h => h.role === 'viewer' ? 'viewer' : 'sender';
    for (const [from, senders] of [[computers, false], [hosts, true]]) for (const h of from) { if (!isHost(h?.id)) continue;
      const old = list.get(h.id); if (old) { if (senders && !old.role) old.role = role(h); continue; }
      list.set(h.id, {id: h.id, label: labelOf(h), role: senders ? role(h) : ''}); }
    W.machines.filter(m => !list.has(m.id)).forEach(m => W.remove(m));
    for (const h of list.values()) { const m = W.machines.find(x => x.id === h.id); if (m) { m.name = h.label; m.tone = h.role; } else W.addMachine(h); }
    const ids = [...list.keys()], order = W.machines.map(m => m.id).join(); W.machines.sort((a, b) => ids.indexOf(a.id) - ids.indexOf(b.id));
    if (W.machines.map(m => m.id).join() !== order && W.onAdd) W.onAdd(null);
    W.hosts = W.machines.filter(m => m.tone); }; // the computers that send agents
  W.hosts = []; W.relink();
  const workersOf = l => W.agents.filter(x => x.boss === l);

  // The orbit of one agent comes from its id alone, so a reload or another join order gives the same one. The planes differ in tilt and in turn about the vertical axis.
  // A plot with more than about eight agents, four on a phone, widens its orbits by the root of the count, up to GROW times. CALM is the fastest orbit in units a second before the theme's orbit factor.
  const LANE = {first: 9, step: 4.5, seat: 4.7}; // the rounds of the Machine view, in the size of a large screen
  const GROW = 1.6, CALM = .3; // the base orbit is as tight as nine agents allow without bunching up
  // The plots a bot oversees stand side by side in the ring, and the bot circles the point between their cores whenever both are shown. A bot also manages workers it did not launch, so its crew alone cannot tell this.
  const between = (p, q) => { const o = {mid: true, pair: [p, q], turn: p.turn, name: `${p.name} and ${q.name}`}, at = () => (p.turn.a + q.turn.a) / 2 + W.clock, x = () => p.turn.rx * cos(at()), z = () => p.turn.rz * sin(at());
    for (const [k, get] of [['x', x], ['tx', x], ['y', () => 0], ['ty', () => 0], ['z', z], ['tz', z]]) Object.defineProperty(o, k, {get}); return o; };
  const orbitOf = id => { let h = 2166136261; for (let i = 0; i < id.length; i++) h = Math.imul(h ^ id.charCodeAt(i), 16777619); const r = mulberry(h >>> 0);
    return {frac: r(), tilt: (r() * 2 - 1) * 1.2, node: r() * TAU, ang: r() * TAU, pace: .8 + r() * .4}; };
  // A bot sits with the plot where most of its own workers sit (the bots it manages do not count). With none outside its own plot it stays in the bot corner. A bot that manages bots, the dispatcher, always stays there, whatever workers it launched itself.
  const seatOf = a => { if (!a.bot || a.dispatcher || W.agents.some(c => c.boss === a && c.bot)) return a.project; const count = new Map();
    for (const c of W.agents) if (c.boss === a && !c.bot && c.state !== 'gone' && !c.hidden && c.project !== a.project) count.set(c.project, (count.get(c.project) || 0) + 1);
    let best = a.project, top = 0; for (const [p, k] of count) if (k > top || (k === top && p.name < best.name)) { best = p; top = k; }
    return best; };

  // ---- layouts
  // What can be taken: every single thing in the Planet view except the heart, which is the fixed centre. A planet takes its crew along, the ring everything on it.
  W.movable = o => W.mode === 'project' && o.type !== 'core' && o.tvis > .5 && o.vis > .3 && !o.route;
  // The one place that says where an object stands: x to the right, z towards the reader, y up. An own offset of an object belongs here.
  const stand = (o, x, y, z) => { o.tx = x; o.ty = y; o.tz = z; };
  // Ours, in the order round the heart. The computer that runs our CI stands beside the Vault, where its signs have room below it.
  const ours = () => { const ci = m => m.id === W.ciHost, list = W.machines.filter(m => !ci(m)); list.splice(Math.ceil(W.machines.length / 2), 0, ...W.machines.filter(ci)); return list; };
  const OUTER = ['claude', 'gpt', 'gemini', 'github', 'web'].map(k => W.hubs[k]);
  // Many computers share one ring, so they all get smaller together once two of them come closer than `room`.
  function sizeOurs(room) { let gap = 1e9; const list = [W.hubs.vault, ...W.machines]; if (W.mode === 'project') list.push(W.hubs.you);
    list.forEach((a, i) => { for (const b of list.slice(i + 1)) gap = min(gap, hypot(a.tx - b.tx, a.tz - b.tz)); });
    for (const m of W.machines) m.r = m.tr = BLOCK * sizeOf(W.shape.small) * clamp((gap - 2.2) / (room - 2.2), .4, 1); }
  // Everything follows from W.shape, and the page glides its two numbers. So there is no switch between a phone and a computer.
  W.layout = function (mode) {
    W.mode = mode; W.rings = null; for (const o of [...W.machines, ...W.projects]) { o.tvis = 1; o.turn = null; o.span = 0; } for (const a of W.agents) a.anchor = null;
    if (mode === 'project') { layoutRings(); sizeOurs(7.9); return; }
    if (mode === 'machine') { layoutMachines(); return; }
    // The tree stands upright in a wide window and lies in a tall one, and a very flat window has width to spare. Between them every object stands in between.
    const {wide} = W.shape, places = (tall, flat) => { layoutTree(tall, flat); return W.objs.map(o => [o.tx, o.ty, o.tz]); };
    if (wide <= 0) layoutTree(true, false); else if (wide === 1) layoutTree(false, false); else if (wide >= 2) layoutTree(false, true);
    else { const from = wide < 1 ? places(true, false) : places(false, false), to = wide < 1 ? places(false, false) : places(false, true), k = wide < 1 ? wide : sstep(wide - 1);
      W.objs.forEach((o, i) => stand(o, ...from[i].map((v, n) => lerp(v, to[i][n], k)))); if (wide < 1) walkOut(from, to, wide); }
    sizeOurs(6);
  };
  // Between a tall and a wide window the outside services walk from the row in front to the two sides. They go sideways first, in two rows that pass each other, and back only beyond the plots, so nothing meets.
  // A plot of the second row walks round the one before it.
  function walkOut(from, to, wide) {
    const out = sstep(wide / .6), back = sstep(2 * wide - 1), pass = 4 * out * (1 - out), core = W.objs.indexOf(W.core), wave = 32 * wide * (1 - wide), rows = max(1, ...W.projects.map(p => p.row || 0)) - 1, off = (places, i, n) => places[i][n] - places[core][n];
    W.objs.forEach((o, i) => { const n = OUTER.indexOf(o);
      if (n >= 0) stand(o, W.core.tx + lerp(off(from, i, 0), off(to, i, 0), out), o.ty, W.core.tz + off(from, i, 2) * (1 - back) + off(to, i, 2) * out + (n < 3 ? 10 : 16) * pass + rows * wave * (1 - back));
      else if (o.row) stand(o, o.tx, o.ty, o.tz + o.row * wave); });
  }
  function layoutRings() {
    const {small} = W.shape, d = distances(W.shape.wide), inner = [d.ia, d.ib, d.ic], rad = PI / 180;
    // Inner ring: You on the far side, the Vault opposite, the computers between them. Neither this ring nor the outer one turns.
    const list = ours(), half = Math.ceil(list.length / 2), near = [W.hubs.you, ...list.slice(0, half), W.hubs.vault, ...list.slice(half)];
    stand(W.core, 0, 0, d.ic); near.forEach((o, i) => { o.ringed = 0; const a = i / near.length * TAU; stand(o, d.ia * sin(a), 0, d.ic - d.ib * cos(a)); });
    for (const h of OUTER) { const a = d[h.key] * rad, c = cos(a); stand(h, d.oa * sin(a), 0, -(d.ob - (c < 0 ? d.up : 0)) * c); }
    W.rings = [inner];
    for (const a of W.agents) a.seat = seatOf(a);
    // A plot that holds agents, none of them seated there (the emptied bot corner), is left out of the ring. Each plot keeps its own slot, so the others stay where they are.
    const shown = W.projects.filter(p => !W.agents.some(x => x.project === p) || W.agents.some(x => x.seat === p));
    for (const p of W.projects) if (!shown.includes(p)) p.tvis = 0;
    // The ring keeps one slot per plot, hidden or shown, in the order of the names. The plots of one bot go together at the slot of the first of them.
    const ring = [...W.projects].sort((p, q) => p.name < q.name ? -1 : 1);
    for (const names of Object.values(OVERSEES)) { const group = names.map(n => ring.find(p => p.name === n)).filter(Boolean); if (group.length < 2) continue;
      const at = min(...group.map(p => ring.indexOf(p))); for (const p of group) ring.splice(ring.indexOf(p), 1); ring.splice(at, 0, ...group); }
    ring.forEach((p, i) => { p.turn = {a: i / ring.length * TAU - PI / 2 + .2, rx: d.rx, rz: d.rz}; });
    turnPlots();
    for (const p of shown) { const crew = W.agents.filter(x => x.seat === p), grow = clamp(Math.sqrt(crew.length / lerp(8, 4, small)), 1, GROW), size = lerp(.88, .75, small);
      for (const x of crew) { const o = orbitOf(x.id); x.anchor = p; x.orad = (x.lead ? 4.4 + o.frac * 1.2 : 6.4 + o.frac * 2.4) * size * grow; x.oang = o.ang; x.otilt = o.tilt; x.onode = o.node;
        // The angular speed follows the id only, never the role, the crew or the window, so a lead change, a crew change, a reload, a turn of the phone and a round trip through Boss never move the angle. The cap keeps the widest plot calm.
        x.ospeed = min(.04 / Math.pow((6.4 + o.frac * 2.4) / 5, 1.5) * o.pace, CALM / ((6.4 + o.frac * 2.4) * GROW)); x.held = 0; } }
    for (const a of W.agents) { const plots = a.bot && Object.hasOwn(OVERSEES, a.name) ? OVERSEES[a.name].map(n => shown.find(p => p.name === n)) : null; if (plots?.every(Boolean)) a.anchor = between(...plots); }
  }
  // Machine: every computer is a large block with its agents in lanes round it. The planets step back, and the agents of one planet stand together in one piece of the round.
  function crewRound(m, k) {
    const crew = W.agents.filter(a => a.machine === m).sort((a, b) => a.project === b.project ? b.lead - a.lead || (a.id < b.id ? -1 : 1) : a.project.name < b.project.name || (a.project.name === b.project.name && a.project.id < b.project.id) ? -1 : 1);
    const lanes = [], n = crew.length; let room = 0; while (room < n) { const r = (LANE.first + lanes.length * LANE.step) * k, seats = floor(TAU * r / (LANE.seat * k)); lanes.push({r, seats}); room += seats; }
    // Every lane is equally full. The seats go round by their angle, so a planet takes the same piece of all lanes.
    let left = n, open = room; const seats = lanes.flatMap(({r, seats}) => { const c = Math.round(left * seats / open); left -= c; open -= seats; return Array.from({length: c}, (_, j) => ({r, c, a: (j + .5) / c * TAU})); }).sort((p, q) => p.a - q.a || p.r - q.r);
    // The speed is the same at every size: the angles count on the wall clock, so another speed would throw an agent to another place.
    const far = lanes.at(-1)?.r || 0;
    crew.forEach((a, i) => { const s = seats[i]; Object.assign(a, {anchor: m, orad: s.r, oang: s.a, slot: TAU / s.c, otilt: 0, onode: 0, held: 0, ospeed: CALM / 14}); });
    m.r = m.tr = 3.8 * k; m.span = n ? far + 2.2 * k : 5.6 * k;
  }
  function layoutMachines() {
    const {wide, small, low = 0} = W.shape, k = sizeOf(small), tall = min(1, wide), flat = max(0, wide - 1), list = W.machines, pair = list.length > 2 ? 2 : 1, {you, vault} = W.hubs;
    for (const p of W.projects) p.tvis = 0; for (const m of list) crewRound(m, k);
    // The window in pixels, as far as its shape tells. The lines under a computer have a fixed size in pixels, so they need more room in a small picture.
    const asp = .462 * Math.pow(3.463, tall) * (1 + flat), side = 690 - 300 * small, pw = side * max(1, asp), ph = max(200, side / min(1, asp) - 185 - low);
    let foot = 5, spots = [], box = null;
    for (let i = 0; i < 4; i++) { spots = spread(list.map(m => m.span + .8 * k + foot / 2)); box = [0, 1].map(n => [min(-14 * k * (1 - n), ...spots.map(s => s[n] - s[2])), max(14 * k * (1 - n), ...spots.map(s => s[n] + s[2]))]);
      foot = 46 / .84 / min(pw / (box[0][1] - box[0][0] + 12 * k), ph / .84 / (box[1][1] - box[1][0] + 20 * k)); }
    // Two stand side by side in a tall window, in rows. The whole arrangement turns with the window, so a wide one shows columns, and a very flat one a single row.
    function spread(R) { let v = 0; const at = [], turn = tall * PI / 2, c = cos(turn), s = sin(turn), total = R.reduce((sum, r) => sum + 2 * r, 0);
      for (let i = 0; i < R.length; i += pair) { const row = R.slice(i, i + pair), h = max(...row); row.forEach((r, j) => at.push([row.length < 2 ? 0 : j ? row[0] : -row[1], v + h, r])); v += 2 * h; }
      let x = -total / 2; const out = at.map(([a, b, r]) => { b -= v / 2; x += r; const p = [lerp(a * c + b * s, x, flat), lerp(b * c - a * s, 0, flat), r]; x += r; return p; });
      let f = 1; out.forEach((p, i) => { for (const q of out.slice(i + 1)) f = max(f, (p[2] + q[2]) / max(.1, hypot(p[0] - q[0], p[1] - q[1]))); });
      return out.map(p => [p[0] * f, p[1] * f, p[2]]); }
    // You, the heart and the Vault stand in one row on the far side, the outside services on a frame with round corners about everything, in the directions of the Planet view.
    const row = 6.5 * k + .4 * foot, top = box[1][0] - row - 7.5 * k, mid = (top + box[1][1]) / 2, cx = (box[0][0] + box[0][1]) / 2, hx = (box[0][1] - box[0][0]) / 2 + 5 * k, hz = (box[1][1] - top) / 2 + 5 * k, d = distances(tall);
    list.forEach((m, i) => { m.foot = foot; stand(m, spots[i][0] - cx, 0, spots[i][1] - foot / 2 - mid); });
    [you, W.core, vault].forEach((o, i) => stand(o, (i - 1) * (8.5 * k + .4 * foot), 0, top + 7.5 * k - mid));
    for (const h of OUTER) { const a = d[h.key] * PI / 180, s = sin(a), c = -cos(a), q = Math.pow(s ** 6 + c ** 6, 1 / 6); stand(h, s / q * hx, 0, c / q * hz); }
  }
  const turnPlots = () => { for (const p of W.projects) if (p.turn) { const a = p.turn.a + W.clock; stand(p, p.turn.rx * cos(a), 0, p.turn.rz * sin(a)); } };
  // Boss: You and the tree of agents, and below it on the floor the order of the rings again: the heart, ours, the plots, not ours. Nothing turns, so the lines of the tree stay readable.
  function layoutTree(tall, flat) {
    const {you, vault} = W.hubs, su = tall ? 1.08 : 1, T = (o, r, t) => tall ? stand(o, r, 0, -t * 2) : stand(o, r, t, 0);
    const {low, x0} = placeBoss(W, T, tall), base = low - 13, at = (o, dx, dz) => { T(o, 0, base); stand(o, o.tx + dx, o.ty, o.tz + dz); };
    T(you, x0, 14); at(W.core, 0, 0);
    let edge = tall ? 13.3 : 14.5;
    const near = [vault, ...W.machines]; near.forEach((h, i) => { const a = i / near.length * TAU + PI / 2; at(h, (tall ? 6 : 7.4) * cos(a) * su, (tall ? 7.6 : 8.4) * sin(a)); });
    // A very flat window shows the computers in one row beside the heart.
    if (flat) { const row = [...W.machines].sort((p, q) => p.tx - q.tx), mid = row.length >> 1, side = (list, s) => list.forEach((h, i) => at(h, s * (10 + i * 9), 0));
      side(row.slice(0, mid).reverse(), -1); side(row.slice(mid), 1); edge = 14 + (row.length - mid) * 9; }
    const meanX = p => { const xs = W.agents.filter(x => x.project === p).map(x => x.tx); return xs.length ? xs.reduce((s, v) => s + v, 0) / xs.length : 0; };
    const sorted = [...W.projects].sort((p, q) => meanX(p) - meanX(q) || (p.name < q.name ? -1 : 1)), half = sorted.length >> 1, gap = tall ? 7 : 10.5;
    // A tall view stands two plots a side in each row and puts the next ones in a nearer row, so the floor is no wider than the screen.
    const per = tall ? 2 : 1e9, put = (p, k, s) => { const row = floor(k / per); if (tall) p.row = row; at(p, s * (edge + k % per * gap), row * 7); };
    sorted.slice(0, half).reverse().forEach((p, k) => put(p, k, -1));
    sorted.slice(half).forEach((p, k) => put(p, k, 1));
    if (tall) { const front = max(16, 11 + floor((max(half, sorted.length - half) - 1) / per) * 7); OUTER.forEach((h, i) => at(h, (i - 2) * 9, front)); return; }
    const end = n => edge + 7.5 + (max(1, n) - 1) * gap, side = (list, s, from) => list.forEach((h, i) => flat ? at(h, s * (from + 1 + i * 8), 0) : at(h, s * from, (i - (list.length - 1) / 2) * 10));
    side(OUTER.slice(0, 3), 1, end(sorted.length - half)); side(OUTER.slice(3), -1, end(half));
  }
  // The window changed its shape: everything moves by exactly the change of its place, so nothing lags and nothing jumps.
  W.reshape = function (wide, small, orbitK, still, low = 0) {
    const f = sizeOf(small) / sizeOf(W.shape.small), was = W.objs.map(o => [o.tx, o.ty, o.tz]); W.shape = {wide, small, low};
    if (f !== 1) for (const o of W.objs) o.r *= f;
    W.layout(W.mode); W.place(orbitK, still);
    W.objs.forEach((o, i) => { if (o.route) return; o.x += o.tx - was[i][0]; o.y += o.ty - was[i][1]; o.z += o.tz - was[i][2]; });
  };
  W.fitSpheres = function () { const out = [], ring = W.projects.find(p => p.turn && p.tvis > .5)?.turn, own = a => a.orad + a.r * 2.1 + .4, floorGap = lerp(1.5, 2, clamp(W.shape.wide, 0, 1));
    // The camera frames the whole way of the plots, not where they are now, so it stands still while they turn.
    if (ring) { let r = 0; for (const a of W.agents) if (a.anchor?.turn) r = max(r, own(a));
      for (let i = 0; i < 16; i++) { const a = i / 16 * TAU; out.push({x: ring.rx * cos(a), y: 0, z: ring.rz * sin(a), r: r || 6}); } }
    for (const m of W.machines) if (m.span) { for (let i = 0; i < 12; i++) { const a = i / 12 * TAU, r = 2.4; out.push({x: m.tx + (m.span - r) * cos(a), y: 0, z: m.tz + (m.span - r) * sin(a), r}); } out.push({x: m.tx, y: 0, z: m.tz + m.span + m.foot, r: 0}); }
    for (const o of W.objs) { if (o.tvis < .5 || o.turn || o.anchor || o.span) continue; const r = o.type === 'agent' ? o.r * 2.1 + .4 : o.type === 'project' ? o.r * 2.3 + 1 : o.type === 'machine' ? o.r * 2.3 + floorGap : o.r + 1.5 + .2 * (W.machines[0]?.span && W.machines[0].foot || 0);
      out.push({x: o.tx, y: o.ty, z: o.tz, r}); }
    return out; };
  // Every angle counts on the wall clock (epoch is the wall time at world time 0), so a reload, another device or a late first snapshot puts everything at the same place. `still` holds every angle.
  // After a rest in the background the plots and their agents stand at their new place at once, so none of them glides through the heart.
  W.place = function (orbitK, still) { const time = W.epoch + W.t, clock = still ? 0 : turnAt(time), jump = cos(clock - W.clock) < .9995; W.clock = clock; turnPlots();
    if (jump) for (const p of W.projects) if (p.turn && !p.route) { p.x = p.tx; p.y = p.ty; p.z = p.tz; }
    for (const a of W.agents) { const an = a.anchor; if (!an) continue; const g = a.oang + (still ? a.held : time) * a.ospeed * orbitK, dx = cos(g) * a.orad, dz = sin(g) * a.orad, z = dz * cos(a.otilt), c = cos(a.onode), n = sin(a.onode);
      a.tx = an.x + dx * c + z * n; a.ty = an.y + dz * sin(a.otilt); a.tz = an.z - dx * n + z * c; a.seen = [an.x, an.y, an.z]; if (jump && !a.route) { a.x = a.tx; a.y = a.ty; a.z = a.tz; } } };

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
  function die(a, end, word) { const hv = end === 'harvest'; a.end = end; a.endWord = word || (hv ? 'docked' : 'deleted'); a.phase = 'dying'; a.phaseT = W.t; a.state = 'gone'; if (W.onAdd) W.onAdd(null); a.why = ''; a.resolving = false; a.rateNow = 0; a.stateT = 1e9; W.life[end]++;
    W.fx.push({type: hv ? 'nova' : 'dissolve', o: a, kc: hv ? 'ok' : 'gone', t0: W.t, life: hv ? 9 : 4}); note(a, hv ? 'ok' : 'gone', a.endWord, 2.6);
    W.pending.push({at: W.t + (hv ? .9 : 2.6), fn() { a.tvis = 0; a.phase = 'gone'; if (W.onGone) W.onGone(a); }}); }
  function birth(a) { const P = a.project; if (P.done >= P.total) P.done = floor(P.total * .3); a.ticket = ++P.tick; a.name = P.name + '-' + a.ticket; a.progress = 0; a.over = 0; a.overP = 0; a.merged = false; a.end = ''; a.recent = []; for (const k in a.cnt) a.cnt[k] = 0;
    launch(a.boss || W.hubs.you, a, a.boss ? 'talk' : 'you', 'dispatch · agent', {hero: true, birth: true, onArrive() { born(a); a.busy = false; setState(a, 'work'); }}); }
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
  W.stateWord = a => a.state === 'wait' ? 'needs you · ' + NEED_WORDS[a.why] : a.state === 'gone' ? a.endWord : {work: 'working', think: 'thinking', idle: 'idle', done: 'task done', harvest: 'docking'}[a.state] + (a.over && a.state !== 'harvest' ? ' · overage ' + a.over : '');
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
// The name that a person reads for a planet, by its key. The service sends the table. `name` of a planet stays the key, for every comparison, order and saved state.
export const PLANETS = {};
export const planetName = key => Object.hasOwn(PLANETS, key) ? PLANETS[key] : key;
// Only the session's own planet can replace a prefix. Keep the suffix and the stored name intact.
export const sessionName = (name, key) => key && (name === key || name.startsWith(key + '-')) ? planetName(key) + name.slice(key.length) : name;
export const shownName = o => o.type === 'project' ? planetName(o.name) : o.type === 'agent' && !o.bot ? sessionName(o.name, o.project?.name) : o.name;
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
