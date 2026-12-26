import test from 'node:test';
import assert from 'node:assert/strict';
import {liveWorld} from './world.mjs';

const START = Date.parse('2026-11-11T10:00:00Z');
const session = (id, extra = {}) => ({id: `spruce:${id}`, host: 'spruce', name: id, tool: 'Claude Code', status: 'connected', plot: 'fixture', projectId: 'spruce:project:fixture', ...extra});
const state = (sessions, events, aliases = {}) => ({sessions, events, aliases, contexts: [{id: 'spruce:project:fixture', name: 'fixture'}], hosts: [{id: 'spruce', status: 'live', progress: {status: 'read'}}]});

function world() {
  let now = START;
  const W = liveWorld({seed: 3}, () => now); W.link = true;
  const run = seconds => { for (let i = 0; i < seconds * 20; i++) { now += 50; W.step(.05); } };
  return {W, run, agent: id => W.agents.find(agent => agent.id === 'spruce:' + id)};
}
const near = (value, expected) => assert.ok(Math.abs(value - expected) < .001, `${value} is not near ${expected}`);

test('each row names its step and the time in it, while a session without a recorded step names its repositories only', () => {
  const {W, run, agent} = world(), at = START / 1000;
  W.apply(state([session('due', {stage: 'implement', stepStartedAt: at - 750, startedAt: at - 3960}), session('dark', {stage: 'frame'}), session('free', {tool: 'Antigravity'})], [])); run(.05);
  assert.equal(agent('free').tool, 'antigravity');
  assert.deepEqual(['due', 'dark', 'free'].map(id => W.metaText(agent(id))), ['implement · 12 min in step · fixture', 'frame · fixture', 'fixture']);
  assert.equal(W.since(agent('due').startAt), '1 h 06 min'); assert.equal(W.since(agent('free').startAt), 'unknown');
});

test('every sender the viewer lists is a computer of its own in the inner ring, under its label, and W.tag omits the Live prefix', () => {
  const {W, run} = world(), mac = (host, id) => session(id, {id: `${host}:${id}`, host});
  const hosts = [{id: 'mac', label: 'Mac', status: 'live', progress: {status: 'read'}}, {id: 'mac-studio', label: 'Mac studio', status: 'unavailable'}, {id: 'spruce', role: 'viewer', status: 'live', progress: {status: 'read'}}];
  W.apply({...state([mac('mac', 'one'), mac('mac-studio', 'two'), session('three')], []), hosts}); run(.05);
  assert.deepEqual(W.machines.map(m => [m.id, m.name, m.tone]), [['mac', 'Mac', 'sender'], ['mac-studio', 'Mac studio', 'sender'], ['spruce', 'spruce', 'viewer']]);
  assert.deepEqual(['mac:one', 'mac-studio:two', 'spruce:three'].map(id => W.agents.find(a => a.id === id)?.machine.id), ['mac', 'mac-studio', 'spruce']);
  assert.deepEqual(W.machines.map(W.hostText), ['live · progress read', 'host unknown', 'live · progress read']);
  assert.match(W.tag(), /^2 of 3 hosts · quiet$/);
  W.layout('project'); for (const m of W.machines) assert.ok(Math.hypot(m.tx, m.tz) > 5 && Math.hypot(m.tx, m.tz) < Math.min(...W.projects.map(p => Math.hypot(p.tx, p.tz))), `${m.id} left the inner ring`);
  W.apply({...state([session('three')], []), hosts: hosts.slice(1)}); run(.05);
  assert.deepEqual(W.machines.map(m => m.id), ['mac-studio', 'spruce']);
  assert.match(W.tag(), /^1 of 2 hosts · quiet$/);
});

test('a wave names only what the feed observes, and a host without fresh data or reading reads unknown, never empty', () => {
  const {W, run, agent} = world(), worker = (id, extra) => session(id, {manager: 'lead', managerHost: 'spruce', stage: 'proof', ...extra});
  const sessions = [session('lead', {role: 'manager', stage: 'implement', turn: 'asks'}), worker('busy', {turn: 'open'}), worker('stopped', {turn: 'ended'}), worker('asked', {turn: 'asks'}),
    worker('dark', {stage: ''}), worker('handed', {stage: 'accept', turn: 'ended'}), worker('lost', {turn: 'ended', status: 'stale'})];
  W.apply({...state(sessions, []), hosts: [{id: 'mac'}, {id: 'spruce', role: 'viewer', status: 'live', progress: {status: 'read', sessions: 7}}]}); run(.05);
  assert.equal(W.waveText(agent('lead')), '2 unknown · 2 stopped before acceptance · manager needs you');
  assert.equal(W.metaText(agent('lead')).startsWith('own implement'), true);
  assert.deepEqual(W.machines.map(W.hostText), ['host unknown', 'live · progress read']);
  W.apply({...state(sessions.slice(0, 2), []), hosts: [{id: 'mac', status: 'partial', progress: {status: 'off'}}, {id: 'spruce', role: 'viewer', status: 'unavailable', progress: {status: 'read'}}]}); run(.05);
  assert.deepEqual(W.machines.map(W.hostText), ['partial · progress unknown', 'host unknown']); assert.equal(W.waveText(agent('lead')), 'manager needs you');
});

test('the manager of a session is the one session with its name on its host, and none or two give no manager', () => {
  const {W, run, agent} = world(), worker = (id, extra) => session(id, {manager: 'lead', managerHost: 'spruce', stage: 'proof', ...extra});
  const sessions = [session('lead', {role: 'manager'}), worker('w1'), worker('w2', {stage: 'accept'}), worker('far', {managerHost: 'mac'}), worker('lost', {manager: 'ghost'}),
    session('chief'), worker('w3', {manager: 'chief'})];
  const bosses = () => ['lead', 'w1', 'w2', 'far', 'lost', 'w3'].map(id => agent(id).boss?.id ?? null);
  W.apply(state(sessions, [])); run(.05);
  assert.deepEqual(bosses(), [null, 'spruce:lead', 'spruce:lead', null, null, 'spruce:chief']);
  assert.deepEqual(W.leads.map(a => a.id), ['spruce:lead', 'spruce:chief']); assert.deepEqual(W.directs.map(a => a.id), ['spruce:far', 'spruce:lost']);
  near(agent('lead').r, 1.6); near(agent('chief').r, 1.6); near(agent('w1').r, 1.35);
  near(agent('lead').progress, (5 / 11 + 1) / 2);
  W.apply(state([...sessions.slice(0, 6), session('twin', {name: 'lead'})], [])); run(.05);
  assert.deepEqual(['lead', 'w1', 'w2'].map(id => agent(id).boss), [null, null, null]);
  assert.deepEqual(W.leads.map(a => a.id), ['spruce:lead']); near(agent('chief').r, 1.35); assert.equal(agent('lead').progress, null);
});

test('only a question of a session without a manager needs the operator, and the word says why', () => {
  const {W, run, agent} = world(), worker = (id, extra) => session(id, {manager: 'lead', managerHost: 'spruce', ...extra});
  W.apply(state([session('lead', {role: 'manager', state: 'working'}), session('plan', {turn: 'asks', stage: 'answer'}), session('accept', {turn: 'asks', stage: 'accept'}),
    session('late', {turn: 'asks', stage: 'finalize'}), worker('w-asks', {turn: 'asks', stage: 'proof', rounds: 2}), worker('w-next', {turn: 'asks', state: 'working'}), worker('w-waits', {state: 'waiting'}),
    session('harvest', {state: 'working', turn: 'ended', stage: 'finalize'}), worker('w-prompt', {turn: 'approval', stage: 'proof'}), session('prompt', {state: 'waiting'}),
    session('off', {turn: 'asks', status: 'disconnected'}), session('blank', {turn: 'open'}), session('hostile', {state: 'PRIVATE_CANARY'})], []));
  run(.05);
  assert.deepEqual(Object.fromEntries(W.agents.map(a => [a.name, W.stateWord(a)])), {lead: 'working', plan: 'needs you · plan answer', accept: 'needs you · acceptance',
    late: 'needs you · question', 'w-asks': 'waits for manager · overage 2', 'w-next': 'working', 'w-waits': 'waits for manager', harvest: 'working', 'w-prompt': 'needs you · approval', prompt: 'needs you · question',
    off: 'disconnected', blank: 'idle', hostile: 'idle'});
  assert.equal(W.busy(), 3);
  assert.deepEqual(W.needs().map(a => a.name).sort(), ['accept', 'late', 'plan', 'prompt', 'w-prompt']);
  const since = agent('plan').since; run(5); assert.equal(agent('plan').since, since);
});

test('sessions group by plot across hosts, and each names its own repositories', () => {
  const {W} = world();
  W.apply({sessions: [session('mgr', {plot: 'garden', projectId: ''}), session('worker', {plot: 'garden'}), session('far', {id: 'mac:far', host: 'mac', plot: 'garden', projectId: 'mac:project:other'})],
    events: [], aliases: {}, contexts: [{id: 'spruce:project:fixture', name: 'fixture'}, {id: 'mac:project:other', name: 'other'},
      {id: 'spruce:project:shed', kind: 'project', name: 'shed', agents: ['spruce:worker']}], hosts: [{id: 'spruce', status: 'live'}, {id: 'mac', status: 'live'}]});
  assert.deepEqual(W.projects.map(project => [project.name, project.total]), [['garden', 3]]);
  assert.deepEqual(['mgr', 'worker'].map(id => W.agents.find(agent => agent.id === 'spruce:' + id).repos), [[], ['fixture', 'shed']]);
  assert.deepEqual(W.projRepos(W.projects[0]), ['fixture', 'other', 'shed']);
});

test('the Bosses view reads operator, Bobbin, the manager bots, then their workers, and a bot counts as no unknown work', () => {
  const {W, run, agent} = world(), bot = (name, extra) => session('bot:' + name, {name, role: 'bot', plot: 'bots', projectId: '', manager: 'Bobbin', managerHost: 'spruce', ...extra});
  W.mode = 'boss';
  W.apply(state([session('solo'), session('w1', {manager: 'Emery', managerHost: 'spruce'}), bot('Emery'), bot('KELP'),
    session('bot:Bobbin', {name: 'Bobbin', role: 'dispatcher', plot: 'bots', projectId: ''}), session('w2', {manager: 'Bobbin', managerHost: 'spruce'})], [])); run(.05);
  assert.deepEqual(['bot:Bobbin', 'bot:Emery', 'bot:KELP', 'w1', 'w2', 'solo'].map(id => agent(id).boss?.name ?? null), [null, 'Bobbin', 'Bobbin', 'Emery', 'Bobbin', null]);
  assert.equal(W.leads[0].name, 'Bobbin'); assert.deepEqual(W.leads.slice(1).map(a => a.name).sort(), ['Emery', 'KELP']);
  assert.deepEqual(W.directs.map(a => a.name), ['solo']); assert.ok(agent('bot:Emery').bot && agent('bot:Bobbin').bot && !agent('w1').bot);
  assert.equal(W.countText(W.agents.filter(a => a.bot)), '3 managers');
});

test('confirmed freeform sessions without a checklist leave the unknown count while spine and unknown-mode sessions stay counted', () => {
  const {W, run, agent} = world(), worker = (id, extra) => session(id, {manager: 'lead', managerHost: 'spruce', ...extra});
  W.apply(state([session('lead', {role: 'manager'}),
    worker('free-empty', {mode: 'freeform'}),
    worker('free-list', {mode: 'freeform', todoDone: 2, todoTotal: 4}),
    worker('spine-dark', {mode: 'spine'}),
    worker('untyped', {mode: 'unknown'})], []));
  run(.05);
  assert.equal(W.countText(W.agents), '1 manager, 2 unknown');
  assert.equal(W.waveText(agent('lead')), '2 unknown');
});

test('planet names preserve session suffixes, distinct repositories and daily totals', async t => {
  const {PLANETS, shownName} = await import('./sim.mjs');
  Object.assign(PLANETS, {atlas: 'Sky', 'atlas-lab': 'Workshop'});
  t.after(() => { delete PLANETS.atlas; delete PLANETS['atlas-lab']; });
  const {W, run, agent} = world();
  const ids = ['atlas-4', 'atlas-lab-4', 'atlascope-4'];
  const snapshot = state(ids.map((id, i) => session(id, {plot: ['atlas', 'atlas-lab', 'atlascope'][i]})), []);
  snapshot.contexts[0].name = 'atlas';
  snapshot.contexts.push({kind: 'project', agents: ['spruce:atlas-4'], name: 'atlas-lab'});
  W.apply(snapshot); run(.05);
  const a = agent(ids[0]);
  assert.deepEqual(ids.map(id => shownName(agent(id))), ['Sky-4', 'Workshop-4', 'atlascope-4']);
  assert.deepEqual(a.repos, ['atlas', 'atlas-lab']);
  assert.equal(W.metaText(a), 'Sky, Workshop');
  assert.deepEqual(W.projRepos(a.project), ['Sky', 'Workshop']);
  const tasks = ['atlas', 'atlas-lab', 'atlas', 'atlascope'].map(project => ({project, seconds: 180}));
  assert.deepEqual(W.doneSums({tasks, complete: true}), ['Sky · 2 tasks · 6 min', 'Workshop · 1 task · 3 min', 'atlascope · 1 task · 3 min']);
});

test('long names remain available to copy even when only their last letters differ', () => {
  const {W, agent} = world(), prefix = 'a'.repeat(80), names = [prefix + '-one', prefix + '-two'];
  const snapshot = state(names.map(id => session(id)), []);
  snapshot.contexts[0].name = names[0];
  snapshot.contexts.push({kind: 'project', name: names[1], agents: ['spruce:' + names[0]]});
  W.apply(snapshot);
  assert.deepEqual(names.map(id => agent(id).name), names);
  assert.deepEqual(agent(names[0]).repos, names);
});
