import test from 'node:test';
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {createCamera} from './gl.mjs';
import {createCameraRig} from './camera.mjs';
import {createWorld} from './sim.mjs';
import {demoWorld} from './demo.mjs';
import {liveWorld} from './world.mjs';
import {addPlatform} from './platform.mjs';
import {addDrawing} from './draw.mjs';
import {addLabels} from './labels.mjs';
import {makeMix} from './theme.mjs';
import {TURN, distances, shapeOf, sizeOf, spring, turnAt} from './rings.mjs';

const example = JSON.parse(await readFile(new URL('../../fixtures/ikarus/platform.json', import.meta.url), 'utf8'));
const HOSTS = [{id: 'pine', role: 'viewer', status: 'live'}, {id: 'maple', status: 'live'}];
const copy = value => JSON.parse(JSON.stringify(value));

test('the distances change smoothly with the shape of the window and never run past the approved ones', () => {
  const rows = [0, .35, .62, .85, 1, 1.5, 2].map(distances), at = [0, .35, .62, .85, 1, 1.5, 2];
  assert.deepEqual([rows[4].rx, rows[4].rz, rows[4].oa, rows[4].ob], [33, 32, 53, 35]); assert.deepEqual([rows[0].rx, rows[0].rz], [21, 37]);
  for (let i = 0; i < rows.length - 1; i++) for (const key in rows[i]) { let last = rows[i][key]; const up = Math.sign(rows[i + 1][key] - last);
    for (let n = 1; n <= 40; n++) { const now = distances(at[i] + (at[i + 1] - at[i]) * n / 40)[key], step = (now - last) * up;
      assert.ok(up ? step > -1e-9 : Math.abs(now - last) < 1e-9, `${key} turns back between row ${i} and ${i + 1}`); assert.ok(Math.abs(now - last) < 6, `${key} jumps`); last = now; } }
  assert.deepEqual(distances(-3), distances(0)); assert.deepEqual(distances(9), distances(2));
});

test('the spring ends in about a second at any speed of the page, without overshoot, also when the goal moves on the way', () => {
  for (const fps of [120, 60, 20]) { const value = {wide: 0}, speed = {}; let t = 0, last = 0;
    while (!spring(value, speed, {wide: 1}, 1 / fps)) { t += 1 / fps; assert.ok(value.wide >= last - 1e-12 && value.wide <= 1, `${fps}: ${last} then ${value.wide}`); last = value.wide; assert.ok(t < 3, 'the spring never rests'); }
    assert.ok(t > .6 && t < 2.2, `${fps} pictures a second: ${t} s`); assert.equal(value.wide, 1); }
  const value = {wide: 0}, speed = {}; for (let i = 0; i < 20; i++) spring(value, speed, {wide: 1}, 1 / 60); const before = value.wide; spring(value, speed, {wide: .5}, 1 / 60);
  assert.ok(Math.abs(value.wide - before) < .1, 'a new goal makes a jump');
});

test('the ring of our own things has a line, the services have none, and every agent keeps the line of its orbit', () => {
  const W = demoWorld({seed: 7}, () => 1e12); W.layout('project'); W.place(1, false); for (const o of W.objs) { o.x = o.tx; o.y = o.ty; o.z = o.tz; o.vis = 1; }
  for (const phone of [true, false]) { const E = {W, cam: createCamera(), C: makeMix().colors, R: {seg() {}, sp() {}}, inFocus: () => true, phone}, big = [], orbits = []; addDrawing(E);
    E.seg = (...a) => big.push(a); E.flatRing = (...a) => orbits.push(a); E.orbits();
    // The line runs through You and the Vault and nowhere near a service.
    const gap = o => Math.min(...big.map(([x, , z]) => Math.hypot(x - o.x, z - o.z))); for (const key of ['you', 'vault']) assert.ok(gap(W.hubs[key]) < .5, `${key} stands beside the line`);
    for (const key of ['claude', 'gpt', 'gemini', 'github', 'web']) assert.ok(gap(W.hubs[key]) > 5, `a line runs through ${key}`);
    assert.equal(orbits.length, W.agents.length); W.agents.forEach((a, i) => assert.deepEqual([orbits[i][0], orbits[i][2], orbits[i][3]], [a.anchor.x, a.anchor.z, a.orad]));
    // Without this an orbit beside the line of the ring looks as if it was not there.
    assert.ok(orbits.every(o => o[6] > .6 * big[0][8]), 'the orbits are too faint beside the ring'); }
});

test('one turn takes twelve minutes on the wall clock, and only the plots turn', () => {
  assert.equal(TURN, 720); assert.ok(Math.abs(turnAt(1e9 + 180) - turnAt(1e9) - Math.PI / 2) < 1e-6 || Math.abs(turnAt(1e9 + 180) - turnAt(1e9) + 1.5 * Math.PI) < 1e-6);
  const W = demoWorld({seed: 7}, () => 1e12), spots = () => new Map(W.objs.filter(o => o.type !== 'agent').map(o => [o.id, [o.tx, o.tz]])); W.layout('project'); W.place(1, false); const start = spots();
  const moved = () => { const now = spots(); return [...start].filter(([id, p]) => Math.hypot(p[0] - now.get(id)[0], p[1] - now.get(id)[1]) > 1e-6).map(([id]) => id).sort(); };
  W.t = 180; W.place(1, false); assert.deepEqual(moved(), W.projects.map(p => p.id).sort()); W.t = 720; W.place(1, false); assert.deepEqual(moved(), []);
  W.t = 500; W.place(1, true); const still = spots(); W.t = 640; W.place(1, true); assert.deepEqual(spots(), still, 'reduced motion must hold the plots');
});

test('the places depend on the names and never on the order of arrival, and a computer or a plot alone changes nothing', () => {
  const place = (hosts, plots) => { const W = createWorld({seed: 3}); addPlatform(W, () => 0, () => null); W.setMachines(hosts, example.platform.computers); for (const name of plots) W.addProject({id: '#p:' + name, name}); W.layout('project');
    return Object.fromEntries(W.objs.map(o => [o.id, [o.tx, o.tz]])); };
  const plots = ['atlas', 'harbor', 'lumen', 'quill'];
  assert.deepEqual(place([...HOSTS].reverse(), [...plots].reverse()), place(HOSTS, plots));
  const W = createWorld({seed: 3}); W.setMachines([{id: 'pine', role: 'viewer'}]); W.layout('project');
  assert.ok(W.hubs.you.tz < W.core.tz && W.hubs.vault.tz > W.core.tz, 'You and the Vault stand on opposite sides'); assert.ok(W.objs.every(o => Number.isFinite(o.tx) && Number.isFinite(o.tz)));
});

test('the rings hold the heart, then our own things, then the plots, then the outside services, at every shape of the window', () => {
  for (const wide of [0, .3, .62, .9, 1, 1.4, 2]) { const W = demoWorld({seed: 7}, () => 1e12); W.shape = {wide, small: 0}; W.layout('project');
    const d = distances(wide), at = (o, x, z, cz = 0) => Math.hypot(o.tx / x, (o.tz - cz) / z);
    for (const o of [W.hubs.you, W.hubs.vault, ...W.machines]) { assert.ok(Math.abs(at(o, d.ia, d.ib, d.ic) - 1) < 1e-9, `${o.name} left the inner ring`); assert.ok(at(o, d.rx, d.rz) < 1, `${o.name} stands on the way of the plots`); }
    for (const p of W.projects) assert.ok(Math.abs(at(p, d.rx, d.rz) - 1) < 1e-9, `${p.name} left its ring`);
    for (const k of ['claude', 'gpt', 'gemini', 'github', 'web']) assert.ok(at(W.hubs[k], d.rx, d.rz) > 1.15, `${k} stands on the way of the plots`); }
});

// The camera of the page without a browser: it says where an object stands in the window, in pixels.
function windowOf(width, height, mode, W = demoWorld({seed: 7}, () => 1e12)) {
  Object.assign(globalThis, {innerWidth: width, innerHeight: height}); const phone = width < 720, off = {hidden: true, dataset: {}};
  W.shape = shapeOf(width, height); for (const o of W.objs) o.r *= sizeOf(W.shape.small);
  const cam = createCamera(), cs = {m: {l: 12, r: 12, t: phone ? 134 : 70, b: phone ? 153 : 91}, auto: true, userUntil: 0};
  const rig = createCameraRig({E: {W, THEME: {}, now: 1, drawnFrames: 0, bossK: 0, reduce: true}, W, cam, cs, ptrs: new Map(), isPhoneScene: () => Math.min(width, height) < 720, dz: off, board: off, OK: 1});
  cam.update(width, height); rig.relayout(mode); rig.fit(0, rig.basePitch()); Object.assign(cam, rig.G); [cam.ox, cam.oy] = rig.shiftOf(); cam.update(width, height);
  // the box of a block or a plot with the line of its name below it
  const box = o => { const p = cam.project(o.tx, o.ty, o.tz), r = o.r * p.s, plot = o.type === 'project', high = plot ? r * 1.5 : r * (1.5 * Math.cos(cam.pitch) + .5 * Math.sin(cam.pitch)), half = Math.max(r * (plot ? 1.3 : .8), 3.6 * o.name.length + 5);
    return [p.x - half, p.y - high, p.x + half, p.y + high + 16]; };
  const gap = (a, b) => { const p = box(a), q = box(b); return Math.max(q[0] - p[2], p[0] - q[2], q[1] - p[3], p[1] - q[3]); };
  return {W, cam, cs, box, gap};
}

test('in Boss no outside service stands on the Vault, a computer or a plot, from an upright tablet to a wide screen', () => {
  for (const [w, h] of [[768, 1024], [820, 1180], [900, 1100], [1000, 1000], [1024, 768], [1100, 900], [1180, 820], [1280, 800], [1920, 1080], [390, 844], [844, 390]]) {
    const {W, gap} = windowOf(w, h, 'boss'), outer = ['claude', 'gpt', 'gemini', 'github', 'web'].map(k => W.hubs[k]);
    for (const h1 of outer) for (const o of [W.hubs.vault, ...W.machines, ...W.projects]) assert.ok(gap(h1, o) > -16, `${w}x${h}: ${h1.name} stands on ${o.name}, ${gap(h1, o).toFixed(0)} px`);
    if (w >= 768 && w < 1200) assert.ok(gap(...['lumen', 'tundra'].map(n => W.projects.find(p => p.name === n))) > -8, `${w}x${h}: tundra stands on lumen`);
  }
  const {W, gap} = windowOf(820, 1180, 'boss'); assert.ok(gap(W.hubs.claude, W.hubs.vault) > 10, 'Claude is not clear of the Vault');
});

test('in Boss on a phone the name of every planet stands nearer to its own planet than to another one', () => {
  for (const [w, h] of [[360, 740], [375, 812], [390, 844], [430, 932]]) for (const letter of [.52, .6]) {
    const {W, cam, cs} = windowOf(w, h, 'boss'); Object.assign(globalThis, {getComputedStyle: () => ({fontFamily: 'sans-serif'}), document: {body: {}}}); W.fx.length = W.flights.length = 0;
    for (const o of W.objs) Object.assign(o, {vis: 1, x: o.tx, y: o.ty, z: o.tz});
    const g2 = new Proxy({font: '', measureText: text => ({width: letter * parseFloat(/([\d.]+)px/.exec(g2.font)[1]) * text.length})}, {get: (t, k) => k in t ? t[k] : () => {}}), E = {W, cam, THEME: makeMix(), phone: true, reduce: true};
    addLabels(E, g2, {cs, ui: {labels: true}, icons: () => {}}).draw(1000, true, false);
    for (const own of W.projects) {
      const r = E.placed.find(r => r[4] === own.name.toUpperCase()); assert.ok(r, `${w}x${h}: ${own.name} has no name`);
      const away = o => { const p = cam.project(o.x, o.y, o.z); return Math.hypot(Math.max(r[0] - p.x, 0, p.x - r[0] - r[2]), Math.max(r[1] - p.y, 0, p.y - r[1] - r[3])); };
      for (const other of W.projects) assert.ok(other === own || away(own) < away(other), `${w}x${h}: the name of ${own.name} stands beside ${other.name}`);
    }
  }
});

test('a panel that opens again while the camera still flies home does not leave the picture small, but keeps a place that somebody chose', () => {
  Object.assign(globalThis, {innerWidth: 1280, innerHeight: 800}); const {W} = windowOf(1280, 800), cam = createCamera(), dz = {hidden: true, dataset: {}}, cs = {m: {l: 12, r: 12, t: 70, b: 91}, auto: true, userUntil: 0};
  const E = {W, THEME: {}, now: 1, drawnFrames: 1, bossK: 0}, rig = createCameraRig({E, W, cam, cs, ptrs: new Map(), isPhoneScene: () => false, dz, board: {hidden: true, dataset: {}}, OK: 1});
  const panel = open => { dz.hidden = !open; cs.m = {...cs.m, l: open ? 644 : 12}; rig.onMargins(); }, run = s => { for (let i = 0; i < s * 60; i++) { E.now += 1 / 60; rig.camStep(1 / 60); cam.update(1280, 800); } };
  cam.update(1280, 800); rig.goHome(); run(2); const home = cam.dist; panel(true); run(2); const small = cam.dist; assert.ok(small > home * 1.3, 'the panel moves the camera');
  rig.goHome(); run(2); // a card closed beside the open panel, so the camera went home in the narrow space
  panel(false); run(.02); panel(true); run(2); cs.auto = false; panel(false); run(2); assert.ok(Math.abs(cam.dist - home) < 1, `the picture stays at ${cam.dist} in place of ${home}`);
  cs.manual = true; cam.dist = 62; panel(true); run(2); panel(false); run(2); assert.ok(Math.abs(cam.dist - 62) < 1, 'the chosen place is lost');
});

// a fleet of any size: every plot has a lead and two workers
function fleet(plots, computers) {
  const W = createWorld({seed: 3}); addPlatform(W, () => 0, () => null); W.setMachines(Array.from({length: computers}, (_, i) => ({id: 'host-' + i, role: i ? 'sender' : 'viewer'})));
  for (let i = 0; i < plots; i++) { const project = W.addProject({id: '#p:' + i, name: 'plot-' + i}); let boss = null; for (let n = 0; n < 3; n++) { const a = W.addAgent({id: `a${i}-${n}`, name: `plot-${i}-${n}`, project, machine: W.machines[0], tool: 'claude', lead: !n}); if (n) a.boss = boss; else boss = a; } }
  W.relink(); return W;
}

// The boxes are coarse. In the approved picture of a wide window they already meet by about 20 px beside a last plot of a large fleet, while the drawn forms stay apart.
test('in Boss a very small and a large fleet keep the outside services clear too', () => {
  for (const [plots, computers] of [[0, 1], [1, 2], [2, 2], [3, 4], [8, 6], [12, 12]]) for (const [w, h] of [[390, 844], [768, 1024], [820, 1180], [1000, 1000], [1180, 820], [1280, 800]]) {
    const {W, gap} = windowOf(w, h, 'boss', fleet(plots, computers));
    for (const k of ['claude', 'gpt', 'gemini', 'github', 'web']) for (const o of [W.hubs.vault, ...W.machines, ...W.projects]) assert.ok(gap(W.hubs[k], o) > -22, `${plots} plots, ${computers} computers, ${w}x${h}: ${k} stands on ${o.name}, ${gap(W.hubs[k], o).toFixed(0)} px`); }
});

test('in both views every object of the picture stands inside the free part of the window', () => {
  for (const mode of ['project', 'boss']) for (const [w, h] of [[390, 844], [844, 390], [820, 1180], [1024, 768], [1280, 800], [1920, 1080]]) { const {W, cs, box} = windowOf(w, h, mode);
    for (const o of W.objs) if (o.type !== 'agent' && o.tvis > .5) { const b = box(o); assert.ok(b[0] >= -2 && b[2] <= w + 2 && b[1] >= cs.m.t - 30 && b[3] <= h - cs.m.b + 34, `${mode} ${w}x${h}: ${o.name} at ${b.map(Math.round)}`); } }
});

// ---- the block of the live state, docs/ikarus-live-data.md
function platformWorld(state = example, start = 5000) {
  let now = start; const W = createWorld({seed: 3}); addPlatform(W, () => now, id => W.agents.find(a => a.id === id)); W.setPlatform(state); W.setMachines(HOSTS, W.computers);
  return {W, wait: ms => { now += ms; }, health: () => Object.fromEntries(W.machines.map(m => [m.id, W.health(m)])), at: id => W.machines.find(m => m.id === id)};
}

test('a computer is up only with fresh numbers, zero is a number, and a silent one is unknown and never leaves', () => {
  const {W, wait, health, at} = platformWorld(); for (const m of W.machines) m.feed = {status: 'live'};
  assert.deepEqual(health(), {pine: 'up', oak: 'up', elm: 'unknown', birch: 'unknown', willow: 'up', maple: 'up'}); // maple sends no metrics and follows its feed
  assert.deepEqual(W.load(at('oak')), {up: true, cpu: 0, memory: 21.3}); assert.deepEqual(W.load(at('elm')), {up: false, cpu: null, memory: null}); assert.equal(W.load(at('maple')), null);
  wait(50000); assert.equal(W.health(at('pine')), 'up'); wait(1); assert.equal(W.health(at('pine')), 'unknown', 'a sample of sixty seconds is too old'); assert.equal(W.health(at('maple')), 'up');
  W.link = false; assert.equal(W.health(at('maple')), 'unknown'); W.setPlatform({sampledAt: example.sampledAt}); W.setMachines(HOSTS, W.computers); assert.equal(W.machines.length, 6, 'a state without the block must keep the computers');
});

test('a block with broken fields never throws, and a broken job list is unknown and not idle', () => {
  const trap = {toString: 1, valueOf: 1}, state = copy(example), {W} = platformWorld(state), before = W.pending.length; const bad = copy(example);
  bad.platform.computers[0].sampledAt = trap; bad.platform.services[0].sampledAt = trap; bad.platform.events = [{id: 'a', kind: trap, at: example.sampledAt}, {id: 'b', kind: 'push', at: trap}]; bad.platform.ci.jobs = 'none';
  W.setPlatform(bad); assert.equal(W.load({id: bad.platform.computers[0].id}).up, false); assert.equal(W.pending.length, before); assert.equal(W.ciJobs({id: W.ciHost}), 'unknown');
  for (const [jobs, want] of [[[{state: 42}], 'unknown'], [[null], 'unknown'], ['', 'unknown'], [{length: 0}, 'unknown'], [[], []], [[{state: 42}, {state: 'failed'}], ['failed']]]) { bad.platform.ci.jobs = jobs; W.setPlatform(bad); assert.deepEqual(W.ciJobs({id: W.ciHost}), want, JSON.stringify(jobs)); }
  W.setPlatform({...bad, sampledAt: trap}); assert.equal(W.health(W.hubs.github), 'unknown');
});

test('a service and the CI jobs are unknown after two minutes, and only the computer that runs them shows the jobs', () => {
  const {W, wait, at} = platformWorld(); assert.equal(W.health(W.hubs.github), 'up'); assert.equal(W.health(W.hubs.web), '', 'nobody measures the web');
  assert.deepEqual(W.ciJobs(at('willow')), ['passed', 'failed', 'running', 'queued']); assert.equal(W.ciJobs(at('pine')), null);
  wait(100000); assert.equal(W.health(W.hubs.github), 'up'); wait(1); assert.equal(W.health(W.hubs.github), 'unknown'); assert.equal(W.ciJobs(at('willow')), 'unknown');
  const none = copy(example); delete none.platform.ci; W.setPlatform(none); assert.equal(W.ciJobs(at('willow')), null); assert.equal(W.ciHost, null);
});

test('a broken or a hostile block reads as unknown and brings no odd object, and a wrong clock of the browser changes nothing', () => {
  const bad = copy(example), [pine, oak] = bad.platform.computers; pine.cpu = 140; oak.sampledAt = '2026-01-05T12:05:00.000Z'; // a sample from the future
  bad.platform.computers.push({id: '#core', label: 'x'}, {id: '../etc', label: 'x'}, null, {id: 'ash', label: '<b>' + 'x'.repeat(90), state: 'up', sampledAt: pine.sampledAt, cpu: '7', memory: 3}); bad.platform.ci.jobs.push({state: 'exploded'}, null); bad.platform.services = 'none';
  const {W, health, at} = platformWorld(bad); W.link = true;
  assert.deepEqual(health(), {pine: 'unknown', oak: 'unknown', elm: 'unknown', birch: 'unknown', willow: 'up', ash: 'unknown', maple: 'unknown'}); assert.equal(at('ash').name.length, 40); assert.equal(W.ciJobs(at('willow')).length, 4); assert.equal(W.health(W.hubs.github), '');
  for (const start of [0, 9e15]) assert.equal(platformWorld(example, start).health().pine, 'up');
});

test('an event is drawn once by its id, flies to the worker it names, stays at GitHub without one, and an old or unknown one is never drawn', () => {
  const state = copy(example); state.platform.events.push({id: 'old', kind: 'push', at: '2026-01-05T11:58:59.000Z', session: null}, {id: 'odd', kind: 'explode', at: example.sampledAt, session: null}, {id: 'lost', kind: 'merge', at: example.sampledAt, session: 'pine:gone'});
  const W = createWorld({seed: 3}); addPlatform(W, () => 0, id => W.agents.find(a => a.id === id)); W.setMachines(HOSTS, state.platform.computers); const plot = W.addProject({id: '#p:x', name: 'x'}); W.addAgent({id: 'pine:term_1', name: 'one', project: plot, machine: W.machines[0], tool: 'claude'}); W.layout('project');
  const seen = []; const run = () => { for (let i = 0; i < 60; i++) W.step(.05); }, launch = W.launch, push = W.fx.push; W.launch = (from, to, kc, label, o) => { seen.push([from.id, to.id, label]); return launch(from, to, kc, label, o); }; W.fx.push = x => { if (x.type === 'note' && x.top) seen.push([x.o.id, x.label]); return push.call(W.fx, x); };
  W.setPlatform(state); run(); assert.deepEqual(seen, [['#github', 'pine:term_1', 'CI started · GitHub'], ['#github', 'push'], ['#github', 'merge']]); W.setPlatform(state); run(); assert.equal(seen.length, 3, 'an event was drawn twice');
});

test('Live and Demo read one and the same shape of data', () => {
  const live = liveWorld({seed: 3}, () => Date.parse(example.sampledAt)), demo = demoWorld({seed: 7}, () => 1e12); live.link = true; live.apply({...example, sessions: [], events: [], aliases: {}, contexts: [], hosts: HOSTS});
  assert.deepEqual(live.machines.map(m => m.id), ['pine', 'oak', 'elm', 'birch', 'willow', 'maple']); assert.equal(live.health(live.machines[0]), 'up'); assert.deepEqual(live.ciJobs(live.machines[4]), ['passed', 'failed', 'running', 'queued']);
  assert.equal(demo.health(demo.machines.find(m => m.id === 'elm')), 'unknown'); assert.equal(demo.health(demo.machines.find(m => m.id === 'oak')), 'up'); assert.ok(demo.ciJobs(demo.machines.find(m => m.id === 'willow')).includes('failed'));
});
