// The Machine view by calculation: the places of the computers and of their agents, the way between the views, the saved word. The real page is in machine-page.test.mjs.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createWorld} from './sim.mjs';
import {planRoutes, stepRoute} from './routes.mjs';
import {createCamera} from './gl.mjs';
import {pitchOf} from './rings.mjs';
import {createUiState} from './ui-state.mjs';

const PLANETS = ['atlas', 'harbor', 'lumen', 'quill'], KINDS = [[0, 1, 'tall'], [.3, .7, 'tablet'], [.7, .3, 'square'], [1, 0, 'wide'], [1.4, .5, 'low'], [2, 1, 'flat']];
// The first computer carries most agents. With five, the fourth has none.
function fleet(computers, agents, [wide, small] = [0, 1]) {
  const W = createWorld({seed: 7}); W.shape = {wide, small}; for (let i = 0; i < computers; i++) W.addMachine({id: 'pc' + i, label: 'PC ' + i, role: i ? 'sender' : 'viewer'});
  const planets = PLANETS.map(name => W.addProject({id: 'p:' + name, name, total: 0})), used = W.machines.filter((_, i) => i !== 3), share = i => used[i % 3 ? 0 : (i / 3) % used.length];
  for (let i = 0; i < agents; i++) W.addAgent({id: 'a' + i, name: 'task-' + i, project: planets[i % 4], machine: share(i), tool: 'Codex'});
  W.relink(); return W;
}
// Agents go round the place where their computer stands now, so they settle after it.
const settle = (W, mode, still) => { W.layout(mode); for (let n = 0; n < 2; n++) { for (const o of W.objs) { o.x = o.tx; o.y = o.ty; o.z = o.tz; o.vis = o.tvis; o.fresh = false; } W.place(3.6, still); } for (const o of W.objs) { o.x = o.tx; o.y = o.ty; o.z = o.tz; } };
const dist = (a, b) => Math.hypot(a.tx - b.tx, a.tz - b.tz), crew = (W, m) => W.agents.filter(a => a.machine === m);

test('every computer stands with its own agents round it, and the planets step back', () => {
  for (const count of [1, 2, 5]) for (const [wide, small, name] of KINDS) { const W = fleet(count, 36, [wide, small]), at = `${count} computers, ${name}`; settle(W, 'machine');
    assert.ok(W.machines.every(m => m.tvis === 1) && W.projects.every(p => p.tvis === 0), at);
    for (const m of W.machines) { for (const a of crew(W, m)) { assert.equal(a.anchor, m, at); assert.ok(Math.abs(dist(a, m) - a.orad) < 1e-6 && a.orad > m.r * 1.6 && a.orad + a.r < m.span, `${at}: ${a.name} is not in a round of ${m.name}`); }
      // A larger round means more agents, so the load reads at a glance.
      for (const n of W.machines) if (crew(W, m).length > crew(W, n).length + 12) assert.ok(m.span > n.span, `${at}: ${m.name} has more agents than ${n.name}`); }
    const all = [...W.agents]; for (let i = 0; i < all.length; i++) for (let j = 0; j < i; j++) assert.ok(dist(all[i], all[j]) > all[i].r + all[j].r, `${at}: ${all[i].name} and ${all[j].name} cover each other`);
    // The rounds of two computers never meet, and nothing else stands in a round.
    for (const m of W.machines) { for (const n of W.machines) if (n !== m) assert.ok(dist(m, n) >= m.span + n.span, `${at}: ${m.name} meets ${n.name}`);
      for (const o of [W.core, ...Object.values(W.hubs)]) assert.ok(dist(m, o) > m.span + o.r * .5, `${at}: ${o.name} stands in the round of ${m.name}`); }
  }
});

test('the agents of one planet stand together, and their pieces fill every round', () => {
  const W = fleet(1, 40, [1, 0]); settle(W, 'machine'); const [m] = W.machines, order = [...W.agents].sort((a, b) => a.oang - b.oang).map(a => a.project.name);
  assert.equal(order.filter((name, i) => name !== order.at(i - 1)).length, 4, 'each planet has one piece'); assert.equal(new Set(W.agents.map(a => a.ospeed)).size, 1, 'all rounds turn together, so a piece never tears');
  const rounds = new Map(); for (const a of crew(W, m)) rounds.set(a.orad, (rounds.get(a.orad) || 0) + a.slot); assert.ok(rounds.size > 1); for (const sum of rounds.values()) assert.ok(Math.abs(sum - 2 * Math.PI) < 1e-9);
});

test('a window that changes its shape moves everything a little at a time, also with the clock of a real day', () => {
  for (const count of [1, 2, 3, 5]) { const W = fleet(count, 36, [0, 1]); W.epoch = 1.79e9; settle(W, 'machine'); const spot = o => o.anchor ? [o.tx - o.anchor.x, o.tz - o.anchor.z] : [o.x, o.z]; let last = new Map(W.objs.map(o => [o, spot(o)]));
    for (let n = 1; n <= 200; n++) { W.reshape(n / 100, 1 - n / 200, 3.6); W.place(3.6); for (const o of W.objs) if (o.tvis) { const p = last.get(o), q = spot(o), step = Math.hypot(q[0] - p[0], q[1] - p[1]); assert.ok(step < 3, `${count} computers: ${o.name} jumps by ${step.toFixed(1)} at ${n / 100}`); } last = new Map(W.objs.map(o => [o, spot(o)])); } }
});

test('one, two and five computers with more than thirty agents fit a phone without covering each other', () => {
  for (const count of [1, 2, 5]) { const W = fleet(count, 36, [0, 1]); for (const o of W.objs) o.r *= 1.2; settle(W, 'machine');
    // The free part of a phone of 390 x 844 between the bars. The view keeps the smallest distance at which everything fits.
    const cam = createCamera(), fits = d => { Object.assign(cam, {dist: d, pitch: pitchOf('machine', 0), yaw: 0}); cam.update(390, 610); return W.fitSpheres().every(s => { const p = cam.project(s.x, s.y, s.z); return p && p.x - s.r * p.s > 0 && p.x + s.r * p.s < 390 && p.y - s.r * p.s > 0 && p.y + s.r * p.s < 610; }); };
    let d = 20; while (!fits(d) && d < 400) d++; assert.ok(d < 400, `${count} computers never fit`);
    const box = m => { const p = cam.project(m.x, m.y, m.z), up = cam.project(m.x, m.y, m.z - m.span), low = cam.project(m.x, m.y, m.z + m.span); return {name: m.name, l: p.x - m.span * p.s, r: p.x + m.span * p.s, t: up.y, b: low.y + 28, block: m.r * p.s}; }, boxes = W.machines.map(box);
    for (const a of boxes) { assert.ok(a.block >= 12, `${count} computers: ${a.name} is only ${a.block.toFixed(1)} px`); for (const b of boxes) if (a !== b) assert.ok(a.r <= b.l + 1 || b.r <= a.l + 1 || a.b <= b.t + 1 || b.b <= a.t + 1, `${count} computers: ${a.name} covers ${b.name}`); } }
});

test('agents take calm ways between all three views and never run into each other, also when the view changes again on the way', () => {
  const change = (W, to) => { const before = new Map(); for (const o of W.objs) if (o.vis > .02) before.set(o, {x: o.x, y: o.y, z: o.z, r: o.r}); W.layout(to); const snap = agents => { for (const o of W.objs) if (o.vis <= .02 && (o.type === 'agent') === agents) { o.x = o.tx; o.y = o.ty; o.z = o.tz; } }; snap(false); W.place(1, true); snap(true); const routes = planRoutes(before, W.objs, true); for (const o of W.objs) o.route = routes.get(o) || null; };
  const run = (W, seconds, at) => { for (let t = 0; t < seconds; t += .02) { W.place(1, true); const was = W.agents.map(a => [a.x, a.y, a.z]); for (const o of W.objs) if (o.route) stepRoute(o, .02, W.core); else { o.vis = o.tvis; if (o.tvis) { o.x += (o.tx - o.x) * .2; o.y += (o.ty - o.y) * .2; o.z += (o.tz - o.z) * .2; } } W.agents.forEach((a, i) => { const step = Math.hypot(a.x - was[i][0], a.y - was[i][1], a.z - was[i][2]); assert.ok(step < 4, `${at}: ${a.name} jumps by ${step.toFixed(1)}`); }); } };
  for (const shape of [[0, 1], [1, 0]]) for (const [from, to] of [['project', 'machine'], ['machine', 'project'], ['boss', 'machine'], ['machine', 'boss']]) { const W = fleet(2, 12, shape), at = `${from} to ${to}`; settle(W, from, true);
    change(W, to); assert.ok(W.agents.some(a => a.route), at); for (const o of W.objs) if (o.route) assert.ok(o.route.dur <= 1, `${at}: ${o.name} takes ${o.route.dur} s`);
    // One change alone: no two agents touch that did not touch before.
    const gap = (a, b) => Math.hypot(a.x - b.x, a.y - b.y, a.z - b.z), first = W.agents.map(a => W.agents.map(b => gap(a, b))); let near = [];
    for (let t = 0; t < 3; t += .02) { run(W, .02, at); W.agents.forEach((a, i) => W.agents.forEach((b, j) => { if (j < i && gap(a, b) < Math.min(a.r + b.r, first[i][j]) - .1) near.push([a, b, gap(a, b)]); })); }
    near = near.filter(([a, b, d]) => d < gap(a, b) - .1); assert.deepEqual(near.map(([a, b, d]) => `${a.name} ${b.name} ${d.toFixed(2)}`), [], `${at}: agents touch on the way`);
    // Three quick changes, each on the way of the last one.
    change(W, from); run(W, .2, at); change(W, to); run(W, 4, at);
    for (const a of W.agents) assert.ok(!a.route && Math.hypot(a.x - a.tx, a.z - a.tz) < .01, `${at}: ${a.name} did not arrive`); for (const p of W.projects) assert.equal(p.tvis, to === 'machine' ? 0 : 1, at); }
});

test('a browser keeps the word machine, and a wrong word still opens Planet', () => {
  const open = mode => createUiState({getItem: () => JSON.stringify({view: {mode}}), setItem() {}}).get().view.mode;
  assert.equal(open('machine'), 'machine'); assert.equal(open('boss'), 'boss'); assert.equal(open('Machine'), 'project'); assert.equal(open('constructor'), 'project');
});
