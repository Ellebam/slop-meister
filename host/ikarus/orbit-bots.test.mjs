import test from 'node:test';
import assert from 'node:assert/strict';
import {liveWorld} from './world.mjs';
import {OVERSEES} from './sim.mjs';

// Our settings let Arlo oversee the slopmeister and hollow plots, as the server passes them to the page.
OVERSEES.Arlo = ['slopmeister', 'hollow'];

const START = Date.parse('2026-11-29T10:00:00Z');
const OK = (await import('./theme.mjs')).makeMix().orbit; // the shipped orbit factor
const session = (id, extra = {}) => ({id: `spruce:${id}`, host: 'spruce', name: id, tool: 'Claude Code', status: 'connected', plot: 'fixture', projectId: 'spruce:project:fixture', ...extra});
const state = sessions => ({sessions, events: [], aliases: {}, contexts: [], hosts: [{id: 'spruce', status: 'live'}]});
const workers = (n, plot = 'fixture') => Array.from({length: n}, (_, i) => session(`term-${plot}-${i}`, {plot}));

function build(sessions, portrait = false) {
  const W = liveWorld({seed: 3}, () => START); W.link = true; W.portrait = portrait;
  W.apply(state(sessions)); W.layout('project');
  return {W, agent: id => W.agents.find(a => a.id === 'spruce:' + id), plot: name => W.projects.find(p => p.name === name)};
}
const offset = (W, a, t, still = false) => { for (const o of W.objs) { o.x = o.tx; o.y = o.ty; o.z = o.tz; } const was = W.t; W.t = t; W.place(OK, still); W.t = was; const an = a.anchor; return [a.tx - an.x, a.ty - an.y, a.tz - an.z]; };
const len = a => Math.hypot(...a);
const bot = (name, extra = {}) => session(`bot:${name}`, {name, plot: 'bots', role: 'bot', ...extra});
const crewOf = (name, n, plot) => workers(n, plot).map(s => ({...s, manager: name, managerHost: 'spruce'}));
const seat = (W, id) => W.agents.find(a => a.id === 'spruce:' + id).anchor.name;

test('a bot with crew sits with its crew and a bot without crew stays in the bot corner', () => {
  const crew = build([bot('Arlo'), bot('Idle'), ...crewOf('Arlo', 3, 'alpha')]);
  assert.equal(seat(crew.W, 'bot:Arlo'), 'alpha'); assert.equal(crew.agent('bot:Arlo').lead, true);
  assert.equal(seat(crew.W, 'bot:Idle'), 'bots');
  assert.equal(crew.plot('bots').tvis, 1);
  // the crew is gone: the bot returns to the corner
  const alone = build([bot('Arlo'), bot('Idle')]); assert.equal(seat(alone.W, 'bot:Arlo'), 'bots');
});

test('a bot takes the plot with most of its crew, a tie the smaller name, whatever the order', () => {
  const a = [bot('Arlo'), ...crewOf('Arlo', 2, 'zeta'), ...crewOf('Arlo', 3, 'alpha')], b = [...crewOf('Arlo', 3, 'alpha').reverse(), ...crewOf('Arlo', 2, 'zeta'), bot('Arlo')];
  assert.equal(seat(build(a).W, 'bot:Arlo'), 'alpha'); assert.equal(seat(build(b).W, 'bot:Arlo'), 'alpha');
  const tie = [bot('Arlo'), ...crewOf('Arlo', 2, 'zeta'), ...crewOf('Arlo', 2, 'alpha')];
  assert.equal(seat(build(tie).W, 'bot:Arlo'), 'alpha'); assert.equal(seat(build(tie.reverse()).W, 'bot:Arlo'), 'alpha');
});

test('only the workers a bot manages directly seat it, and a dispatcher with manager bots stays in the bot corner whatever workers it launched', () => {
  const sessions = [bot('Bobbin', {role: 'dispatcher'}), bot('Arlo', {manager: 'Bobbin', managerHost: 'spruce'}), bot('Idle', {manager: 'Bobbin', managerHost: 'spruce'}), ...crewOf('Arlo', 2, 'alpha')];
  const {W} = build(sessions);
  assert.equal(seat(W, 'bot:Arlo'), 'alpha'); assert.equal(seat(W, 'bot:Bobbin'), 'bots'); assert.equal(seat(W, 'bot:Idle'), 'bots');
  // workers the dispatcher launched itself, two in one plot, do not move it (the live state of board 1072), and a bot without manager bots still sits with its own workers
  const own = build([...sessions, ...crewOf('Bobbin', 2, 'zeta').map((s, i) => ({...s, id: s.id + 'b' + i, name: s.name + 'b'}))]);
  assert.equal(seat(own.W, 'bot:Bobbin'), 'bots'); assert.equal(seat(own.W, 'bot:Arlo'), 'alpha'); assert.equal(seat(build([bot('Solo'), ...crewOf('Solo', 2, 'zeta')]).W, 'bot:Solo'), 'zeta');
});

test('the bot corner is hidden while no bot sits in it, and the Board still lists every bot there', () => {
  const {W, plot} = build([bot('Arlo'), ...crewOf('Arlo', 2, 'alpha')]);
  assert.equal(plot('bots').tvis, 0); assert.equal(plot('alpha').tvis, 1);
  assert.equal(W.agents.find(a => a.name === 'Arlo').project.name, 'bots');
});

test('a boss loop between two bots ends and leaves both in the corner', () => {
  const {W} = build([bot('A', {manager: 'B', managerHost: 'spruce'}), bot('B', {manager: 'A', managerHost: 'spruce'})]);
  assert.equal(seat(W, 'bot:A'), 'bots'); assert.equal(seat(W, 'bot:B'), 'bots');
});

test('a bot returns to the bot corner when its last worker ends and the worker lingers away', () => {
  let now = START; const W = liveWorld({seed: 3}, () => now); W.link = true; const crew = crewOf('Arlo', 1, 'alpha'), arlo = bot('Arlo');
  const run = seconds => { for (let i = 0; i < seconds * 20; i++) { now += 50; W.step(.05); } };
  W.apply(state([arlo, ...crew])); W.layout('project'); run(1); let refreshed = 0; W.onAdd = () => { refreshed++; };
  const seatNow = () => W.agents.find(a => a.id === 'spruce:bot:Arlo').anchor && (W.layout('project'), W.agents.find(a => a.id === 'spruce:bot:Arlo').anchor.name);
  assert.equal(seatNow(), 'alpha');
  // the worker ends with an end event: it stays, then leaves, dies and lingers before it is removed
  W.apply({...state([arlo]), events: [{id: 'spruce:end-1', host: 'spruce', sender: crew[0].id, receiver: 'spruce', kind: 'session end', status: 'completed', time: new Date(now).toISOString()}]});
  assert.equal(W.agents.some(a => a.id === crew[0].id), true, 'the ended worker is kept for its last picture');
  run(5);
  const dead = W.agents.find(a => a.id === crew[0].id); assert.ok(dead && dead.state === 'gone', 'the worker is gone but still listed');
  assert.ok(refreshed > 0, 'the layout was not marked for a refresh when the worker died');
  assert.equal(seatNow(), 'bots'); assert.equal(W.projects.find(p => p.name === 'bots').tvis, 1);
});

test('a plot keeps its place in the ring when the bot corner hides or returns, and a dark worker pulls no bot', () => {
  const sessions = [bot('Arlo'), ...crewOf('Arlo', 1, 'alpha'), ...workers(1, 'zeta')], {W, plot} = build(sessions);
  const spot = () => ['alpha', 'zeta'].map(n => [plot(n).tx, plot(n).tz]);
  assert.equal(plot('bots').tvis, 0); const hidden = spot();
  W.apply(state([bot('Arlo'), bot('Idle'), ...crewOf('Arlo', 1, 'alpha'), ...workers(1, 'zeta')])); W.layout('project');
  assert.equal(plot('bots').tvis, 1); assert.deepEqual(spot(), hidden);
  // a worker that is still dark before its start replay does not seat its bot yet
  const dark = build([bot('Arlo'), ...crewOf('Arlo', 1, 'alpha')]); dark.agent('term-alpha-0').hidden = true; dark.W.layout('project');
  assert.equal(seat(dark.W, 'bot:Arlo'), 'bots');
});

test('an action goes to the plot a session has now, and only a bot uses its crew seat', () => {
  const {W, agent, plot} = build([...workers(1), bot('Arlo'), ...crewOf('Arlo', 2, 'alpha')]);
  assert.equal(W.local(agent('bot:Arlo')), plot('alpha'));
  // the plot of an ordinary session changes before the next layout
  const w = agent('term-fixture-0'); w.project = plot('alpha');
  assert.equal(W.local(w), plot('alpha'));
});

// ---- the plots a bot oversees
const slotsOf = (W, n = W.projects.length) => Object.fromEntries(W.projects.map(p => [p.name, ((Math.round((Math.atan2(p.tz / 25.5, p.tx / 36) + Math.PI / 2 - .2) / (2 * Math.PI) * n) % n) + n) % n]));
const ringOf = (W, names) => names.slice().sort((a, b) => slotsOf(W)[a] - slotsOf(W)[b]);

test('the slopmeister and hollow plots stand side by side whatever order they appear in, and the other plots keep their order, and one of them alone changes nothing', () => {
  const ring = order => ringOf(build(order.flatMap(n => workers(1, n))).W, order);
  assert.deepEqual(ring(['alpha', 'hollow', 'beta', 'slopmeister', 'gamma']), ['alpha', 'slopmeister', 'hollow', 'beta', 'gamma']);
  assert.deepEqual(ring(['alpha', 'slopmeister', 'beta', 'hollow', 'gamma']), ['alpha', 'slopmeister', 'hollow', 'beta', 'gamma']);
  assert.deepEqual(ring(['alpha', 'hollow', 'beta']), ['alpha', 'hollow', 'beta']);
});

test('the pair keeps its slots when the bot corner hides or returns', () => {
  const base = ['alpha', 'hollow', 'beta', 'slopmeister'].flatMap(n => workers(1, n));
  const hidden = build([bot('Zed'), ...crewOf('Zed', 1, 'alpha'), ...base].filter((s, i, all) => all.findIndex(t => t.id === s.id) === i));
  const shown = build([bot('Zed'), bot('Idle'), ...crewOf('Zed', 1, 'alpha'), ...base].filter((s, i, all) => all.findIndex(t => t.id === s.id) === i));
  assert.equal(hidden.plot('bots').tvis, 0); assert.equal(shown.plot('bots').tvis, 1);
  for (const n of ['alpha', 'beta', 'slopmeister', 'hollow']) assert.deepEqual([hidden.plot(n).tx, hidden.plot(n).tz], [shown.plot(n).tx, shown.plot(n).tz], n);
  const slots = slotsOf(hidden.W); assert.equal(Math.abs(slots.hollow - slots.slopmeister), 1);
});

test('Arlo circles the point between the slopmeister and hollow plots, whatever his crew, keeps his seat for actions and stays in the camera fit', () => {
  const sessions = [bot('Arlo'), bot('Idle'), ...workers(1, 'hollow'), ...crewOf('Arlo', 2, 'slopmeister')];
  const {W, agent, plot} = build(sessions), arlo = agent('bot:Arlo'), s = plot('slopmeister'), h = plot('hollow');
  const mid = ['tx', 'ty', 'tz'].map(k => (s[k] + h[k]) / 2);
  assert.equal(arlo.anchor.name, 'slopmeister and hollow'); assert.equal(arlo.seat, s); assert.equal(W.local(arlo), s);
  // the orbit centre is the midpoint and the agent moves on it: one radius away, and not in the same place at two times
  const p0 = offset(W, arlo, 10), p1 = offset(W, arlo, 300);
  assert.deepEqual(['x', 'y', 'z'].map(k => arlo.anchor[k]), mid);
  assert.ok(Math.abs(len(p0) - arlo.orad) < 1e-9 && Math.abs(len(p1) - arlo.orad) < 1e-9, `${len(p0)} ${len(p1)} ${arlo.orad}`);
  assert.ok(len(p0.map((v, i) => v - p1[i])) > .5, 'the bot does not move');
  for (const o of W.objs) o.tvis = 1;
  assert.ok(W.fitSpheres().some(f => Math.hypot(f.x - mid[0], f.y - mid[1], f.z - mid[2]) < 1e-9 && f.r >= arlo.orad), 'no fit sphere around the midpoint orbit');
  // a bot without crew in either plot stays between them too, and another bot keeps its own seat
  const idle = build([bot('Arlo'), bot('Idle'), ...workers(1, 'hollow'), ...workers(1, 'slopmeister')]);
  assert.equal(idle.agent('bot:Arlo').anchor.name, 'slopmeister and hollow'); assert.equal(idle.agent('bot:Idle').anchor.name, 'bots');
  // with one of the two plots absent, he circles his seat as before
  const alone = build([bot('Arlo'), ...crewOf('Arlo', 2, 'slopmeister')]);
  assert.equal(alone.agent('bot:Arlo').anchor.name, 'slopmeister');
});
