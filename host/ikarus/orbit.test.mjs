import test from 'node:test';
import assert from 'node:assert/strict';
import {liveWorld} from './world.mjs';

const START = Date.parse('2026-11-29T10:00:00Z');
const OK = (await import('./theme.mjs')).makeMix().orbit; // the shipped orbit factor
// Orbit planes come from a hash of the agent id, so the fixture host decides where these eight workers circle.
const session = (id, extra = {}) => ({id: `cedar:${id}`, host: 'cedar', name: id, tool: 'Claude Code', status: 'connected', plot: 'fixture', projectId: 'cedar:project:fixture', ...extra});
const state = sessions => ({sessions, events: [], aliases: {}, contexts: [], hosts: [{id: 'cedar', status: 'live'}]});
const workers = (n, plot = 'fixture') => Array.from({length: n}, (_, i) => session(`term-${plot}-${i}`, {plot}));

function build(sessions, portrait = false) {
  const W = liveWorld({seed: 3}, () => START); W.link = true; W.portrait = portrait;
  W.apply(state(sessions)); W.layout('project');
  return {W, agent: id => W.agents.find(a => a.id === 'cedar:' + id), plot: name => W.projects.find(p => p.name === name)};
}
// the place of an agent around its seat core, at world time t
const offset = (W, a, t, still = false) => { for (const o of W.objs) { o.x = o.tx; o.y = o.ty; o.z = o.tz; } const was = W.t; W.t = t; W.place(OK, still); W.t = was; const an = a.anchor; return [a.tx - an.x, a.ty - an.y, a.tz - an.z]; };
const cross = (a, b) => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
const dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const len = a => Math.hypot(...a);
// the normal of an orbit plane from two places a quarter turn apart in time
const normal = (W, a) => { const t0 = W.t, p0 = offset(W, a, t0), p1 = offset(W, a, t0 + 40); return cross(p0, p1); };
const unit = v => v.map(x => x / len(v));

test('the agents of one plot circle on different planes, not on one shared plane', () => {
  const {W} = build(workers(8));
  const normals = W.agents.map(a => unit(normal(W, a)));
  // a shared plane means every normal is parallel to the first one
  const spread = Math.max(...normals.map(n => 1 - Math.abs(dot(n, normals[0]))));
  assert.ok(spread > .2, `the normals are nearly parallel: ${spread}`);
  // any three of the normals span a volume
  const volume = Math.max(...normals.flatMap((a, i) => normals.flatMap((b, j) => normals.map((c, k) => i < j && j < k ? Math.abs(dot(a, cross(b, c))) : 0))));
  assert.ok(volume > .3, `the normals lie in one plane: ${volume}`);
  // no two agents share a plane
  for (let i = 0; i < normals.length; i++) for (let j = i + 1; j < normals.length; j++) assert.ok(1 - Math.abs(dot(normals[i], normals[j])) > .004, `agents ${i} and ${j} share a plane`);
});

test('the same agent keeps its orbit and its place whoever else is in the plot', () => {
  const some = workers(6), a = build(some), b = build([...workers(3, 'other'), ...some.slice().reverse(), session('late', {plot: 'fixture'})]);
  for (const s of some) { const x = a.agent(s.name), y = b.agent(s.name);
    for (const key of ['orad', 'oang', 'otilt', 'onode', 'ospeed']) assert.equal(x[key], y[key], `${s.name} ${key}`);
    offset(a.W, x, 7).forEach((v, i) => assert.ok(Math.abs(v - offset(b.W, y, 7)[i]) < 1e-9, `${s.name} place`)); }
});

test('an orbit is calm in both orientations, also for the fastest agent of a plot with a big crew', () => {
  for (const portrait of [false, true]) {
    const ids = Array.from({length: 300}, (_, i) => session(`lead-${i}`, {plot: 'p' + (i % 5), role: i % 2 ? 'manager' : undefined}));
    const {W} = build(ids, portrait); let fastest = 0, shortest = 1e9;
    for (const a of W.agents) { const dt = .1, p = offset(W, a, 0), q = offset(W, a, dt); fastest = Math.max(fastest, Math.hypot(q[0] - p[0], q[1] - p[1], q[2] - p[2]) / dt); shortest = Math.min(shortest, 2 * Math.PI / (a.ospeed * OK)); }
    const kind = portrait ? 'portrait' : 'landscape';
    assert.equal(OK, 3.6, `${kind} shipped orbit factor`);
    assert.ok(fastest <= 1.1, `${kind} fastest orbit speed ${fastest} exceeds 1.1`);
    assert.ok(shortest >= 59, `${kind} shortest orbit turn ${shortest} s is under 59 s`);
  }
});

test('the same agent has the same angle in portrait and in landscape at the same wall time', () => {
  const ids = [...workers(6), session('boss', {role: 'manager'})];
  const land = build(ids), port = build(ids, true);
  for (const a of land.W.agents) { const b = port.W.agents.find(x => x.id === a.id); assert.equal(b.oang, a.oang); assert.ok(Math.abs(b.ospeed - a.ospeed) < 1e-12, `${a.name} speed ${a.ospeed} ${b.ospeed}`); }
  const ratios = land.W.agents.filter(a => a.anchor?.name === 'fixture').map(a => port.W.agents.find(x => x.id === a.id).orad / a.orad); assert.ok(ratios.length === 7 && Math.max(...ratios) - Math.min(...ratios) < 1e-9, `portrait does not scale the radii of one plot by one factor: ${ratios}`);
});

// the angle an agent has at world time W.t
const phase = (W, a) => a.oang + (W.epoch + W.t) * a.ospeed * OK;
test('a lead change, a reload and a round trip through another layout never move the angle', () => {
  const boss = session('boss', {plot: 'p'}), other = session('other', {plot: 'p'}), team = [boss, session('other', {plot: 'p', manager: 'boss', managerHost: 'cedar'}), session('helper', {plot: 'p', manager: 'boss', managerHost: 'cedar'})];
  const {W} = build([boss, other]); W.t = 120; const a = W.agents.find(x => x.name === 'boss'), before = phase(W, a), speed = a.ospeed;
  W.apply(state(team)); W.layout('project');
  assert.equal(a.lead, true); assert.equal(a.ospeed, speed); assert.ok(Math.abs(phase(W, a) - before) < 1e-9, `angle ${before} became ${phase(W, a)}`);
  // a page that loads later, with the lead already known, puts the lead at the same place
  const fresh = build(team); fresh.W.t = W.t; fresh.W.epoch = W.epoch;
  offset(W, a, W.t).forEach((v, i) => { const b = fresh.agent('boss'); assert.ok(Math.abs(v - offset(fresh.W, b, W.t)[i]) < 1e-9, 'reload'); });
  // a round trip through the machine layout puts the agent back
  const home = offset(W, a, W.t); W.layout('machine'); W.layout('project');
  offset(W, a, W.t).forEach((v, i) => assert.ok(Math.abs(v - home[i]) < 1e-9, 'round trip'));
  // reduced motion still places the agent at its start angle
  assert.equal(a.held, 0);
});

test('a plot widens its orbits with its crew, by about the root of the count, and never speeds them up', () => {
  const orbit = n => { const W = build(workers(n)).W; return W.agents.map(a => ({id: a.id, orad: a.orad, ospeed: a.ospeed})); };
  const small = orbit(8), medium = orbit(18), large = orbit(60);
  const mid = small.find(x => x.id === 'cedar:term-fixture-0'), big = medium.find(x => x.id === mid.id), huge = large.find(x => x.id === mid.id);
  assert.ok(Math.abs(big.orad / mid.orad - Math.sqrt(18 / 8)) < 1e-9, 'the radius follows the root of the crew');
  assert.ok(Math.abs(huge.orad / mid.orad - 1.6) < 1e-9, 'and stops at 1.6 times');
  assert.equal(orbit(4).find(x => x.id === mid.id).orad, mid.orad, 'a small plot keeps the base radius');
  assert.equal(big.ospeed, mid.ospeed); assert.equal(huge.ospeed, mid.ospeed);
});

test('a lead circles inside the workers, and an inferred lead change keeps the fraction of its orbit', () => {
  const ids = Array.from({length: 500}, (_, i) => session(`mix-${i}`, {plot: 'p' + (i % 7), role: i % 5 ? undefined : 'manager'}));
  const {W} = build(ids), leads = W.agents.filter(a => a.lead), rest = W.agents.filter(a => !a.lead);
  assert.ok(leads.length > 50 && rest.length > 200);
  assert.ok(Math.max(...leads.map(a => a.orad)) < Math.min(...rest.map(a => a.orad)));
  // the same id as a worker, then with a reporting worker of its own: only the band changes
  const solo = build([session('boss', {plot: 'p'})]).agent('boss'), mgr = build([session('boss', {plot: 'p'}), session('helper', {plot: 'p', manager: 'boss', managerHost: 'cedar'})]).agent('boss');
  assert.equal(solo.lead, false); assert.equal(mgr.lead, true); assert.ok(mgr.orad < solo.orad);
  assert.equal(solo.otilt, mgr.otilt); assert.equal(solo.oang, mgr.oang);
});

// the machine rings keep the shared clock: the old formula, also for an agent that joins late and with reduced motion
const ring = (W, a, t) => { const g = a.oang + (W.epoch + t) * a.ospeed * OK; return [Math.cos(g) * a.orad, Math.sin(g) * a.orad * Math.sin(a.otilt), Math.sin(g) * a.orad * Math.cos(a.otilt)]; };
test('machine mode keeps its old flat rings on the shared clock', () => {
  const {W} = build(workers(4)); W.layout('machine'); const a = W.agents[0];
  assert.equal(a.onode, 0);
  ring(W, a, 5).forEach((v, i) => assert.ok(Math.abs(v - offset(W, a, 5)[i]) < 1e-9));
  // an agent that joins after a minute starts on the same clock as the others
  W.t = 60; W.apply(state([...workers(4), session('late')])); W.layout('machine');
  const late = W.agents.find(x => x.id === 'cedar:late');
  ring(W, late, 60).forEach((v, i) => assert.ok(Math.abs(v - offset(W, late, 60)[i]) < 1e-9));
  // reduced motion holds the old frozen place, whatever the clock says
  for (const x of W.agents) ring({epoch: 0}, x, 40).forEach((v, i) => assert.ok(Math.abs(v - offset(W, x, 900, true)[i]) < 1e-9));
});

test('a reload puts every agent at the angle it had, whatever the page time', () => {
  const sessions = workers(5), at = (wall, steps) => { const W = liveWorld({seed: 3}, () => wall); W.link = true; for (let i = 0; i < steps; i++) W.step(.05);
    W.apply(state(sessions)); W.layout('project'); return W; };
  // the first page has run for two minutes, the second one is fresh and reads the same wall time
  const old = at(START, 0); old.t = 120; const fresh = at(START + 120000, 0);
  for (const a of old.agents) { const b = fresh.agents.find(x => x.id === a.id), p = offset(old, a, old.t), q = offset(fresh, b, fresh.t);
    p.forEach((v, i) => assert.ok(Math.abs(v - q[i]) < 1e-9, `${a.name} ${p} ${q}`)); }
  // a first snapshot that arrives late on the second page changes nothing either
  const late = at(START + 120000 - 3000, 60);
  for (const a of old.agents) { const b = late.agents.find(x => x.id === a.id), p = offset(old, a, old.t), q = offset(late, b, late.t);
    p.forEach((v, i) => assert.ok(Math.abs(v - q[i]) < 1e-9, `${a.name} late ${p} ${q}`)); }
});

test('a round trip through another layout keeps the angle', () => {
  const {W} = build(workers(5)); W.t = 200; const before = W.agents.map(a => phase(W, a));
  W.layout('boss'); W.layout('project');
  W.agents.forEach((a, i) => assert.ok(Math.abs(phase(W, a) - before[i]) < 1e-9, `${a.name} jumped`));
});

test('reduced motion holds every agent at its start', () => {
  const {W} = build(workers(5)); W.t = 90;
  for (const a of W.agents) assert.deepEqual(offset(W, a, 10, true), offset(W, a, 400, true));
});
