import test from 'node:test';
import assert from 'node:assert/strict';
import {liveWorld} from './world.mjs';

const START = Date.parse('2026-11-11T10:00:00Z');
const session = (id, extra = {}) => ({id: `spruce:${id}`, host: 'spruce', name: id, tool: 'Claude Code', status: 'connected', plot: 'fixture', projectId: 'spruce:project:fixture', ...extra});
const state = (sessions, events, aliases = {}) => ({sessions, events, aliases, contexts: [{id: 'spruce:project:fixture', name: 'fixture'}], hosts: [{id: 'spruce', status: 'live', progress: {status: 'read'}}]});
const timed = (started, step, rest) => ({startedAt: START / 1000 - started, stepStartedAt: START / 1000 - step, expectedFinishAt: START / 1000 - step + rest});

function world() {
  let now = START;
  const W = liveWorld({seed: 3}, () => now); W.link = true;
  const run = seconds => { for (let i = 0; i < seconds * 20; i++) { now += 50; W.step(.05); } };
  return {W, run, agent: id => W.agents.find(agent => agent.id === 'spruce:' + id)};
}
const near = (value, expected) => assert.ok(Math.abs(value - expected) < .001, `${value} is not near ${expected}`);

test('each bar names its time in step and its expected finish with the earlier sessions it rests on, while untracked sessions omit unknown spam', () => {
  const {W, run, agent} = world(), at = START / 1000;
  const clock = seconds => { const d = new Date(seconds * 1000); return String(d.getHours()).padStart(2, '0') + ':' + String(d.getMinutes()).padStart(2, '0'); };
  W.apply(state([session('due', {stage: 'implement', stepStartedAt: at - 750, startedAt: at - 3960, expectedFinishAt: at + 1800, estimateSessions: 6}),
    session('late', {stage: 'proof', stepStartedAt: at - 500, expectedFinishAt: at - 60, estimateSessions: 1}), session('fresh', {stage: 'frame', stepStartedAt: at - 30, estimateSessions: 0}),
    session('dark', {stage: 'frame', stepStartedAt: at - 30}), session('yesterday', {stage: 'answer', stepStartedAt: at - 90000, expectedFinishAt: at - 86400, estimateSessions: 25}),
    session('handed', {stage: 'accept', stepStartedAt: at - 30, estimateSessions: 0}), session('free', {tool: 'Antigravity'})], []));
  run(.05);
  assert.equal(agent('free').tool, 'antigravity');
  assert.equal(W.metaText(agent('due')), `implement · 12 min in step · late, step usually 6 min · done about ${clock(at + 1800)} · 6 earlier sessions · fixture`);
  assert.equal(W.since(agent('due').startAt), '1 h 06 min'); assert.equal(W.since(agent('free').startAt), 'unknown');
  assert.equal(W.finishText(agent('late')), `overdue since ${clock(at - 60)} · 1 earlier session`);
  const day = new Date((at - 86400) * 1000).toLocaleDateString('en-GB', {day: 'numeric', month: 'short'});
  assert.equal(W.finishText(agent('yesterday')), `overdue since ${day} ${clock(at - 86400)} · 25 earlier sessions`);
  assert.equal(W.finishText(agent('fresh')), 'no estimate · no earlier sessions'); assert.equal(W.finishText(agent('handed')), 'handoff reached');
  assert.equal(W.finishText(agent('dark')), 'finish unknown'); assert.equal(W.metaText(agent('dark')), 'frame · under 1 min in step · fixture'); assert.equal(W.metaText(agent('free')), 'fixture');
  assert.equal(W.groupFinish([agent('due'), agent('late'), agent('handed')]), `last finish about ${clock(at + 1800)} · at least 1 earlier session`);
  assert.equal(W.groupFinish([agent('late')]), `overdue since ${clock(at - 60)} · at least 1 earlier session`);
  assert.equal(W.groupFinish([agent('due'), agent('fresh')]), ''); assert.equal(W.groupFinish([agent('due'), agent('free')]), '');
  assert.equal(W.groupFinish([agent('handed')]), 'handoff reached');
});

test('every sender the viewer lists stands as its own machine beside the viewer, under its label, and W.tag omits the Live prefix', () => {
  const {W, run} = world(), mac = (host, id) => session(id, {id: `${host}:${id}`, host});
  const hosts = [{id: 'mac', label: 'Mac', status: 'live', progress: {status: 'read'}}, {id: 'mac-studio', label: 'Mac studio', status: 'unavailable'}, {id: 'spruce', role: 'viewer', status: 'live', progress: {status: 'read'}}];
  W.apply({...state([mac('mac', 'one'), mac('mac-studio', 'two'), session('three')], []), hosts}); run(.05);
  assert.deepEqual(W.machines.map(m => [m.id, m.name, m.tone]), [['mac', 'Mac', 'sender'], ['mac-studio', 'Mac studio', 'sender'], ['spruce', 'spruce', 'viewer']]);
  assert.deepEqual(['mac:one', 'mac-studio:two', 'spruce:three'].map(id => W.agents.find(a => a.id === id)?.machine.id), ['mac', 'mac-studio', 'spruce']);
  assert.deepEqual(W.machines.map(W.hostText), ['live · progress read', 'host unknown', 'live · progress read']);
  assert.match(W.tag(), /^2 of 3 hosts · quiet$/);
  W.layout('machine'); const [a, b, c] = W.machines;
  assert.ok(a.tz !== b.tz && a.tx === b.tx && c.tx > a.tx, 'the senders stand side by side, the viewer apart');
  W.apply({...state([session('three')], []), hosts: hosts.slice(1)}); run(.05);
  assert.deepEqual(W.machines.map(m => m.id), ['mac-studio', 'spruce']);
  assert.match(W.tag(), /^1 of 2 hosts · quiet$/);
});

test('a wave names only what the feed observes, and a host without fresh data or reading reads unknown, never empty', () => {
  const {W, run, agent} = world(), worker = (id, extra) => session(id, {manager: 'lead', managerHost: 'spruce', stage: 'proof', ...timed(600, 300, 3000), ...extra});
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
  const sessions = [session('lead', {role: 'manager'}), worker('w1', timed(600, 300, 3000)), worker('w2', {stage: 'accept'}), worker('far', {managerHost: 'mac'}), worker('lost', {manager: 'ghost'}),
    session('chief'), worker('w3', {manager: 'chief'})];
  const bosses = () => ['lead', 'w1', 'w2', 'far', 'lost', 'w3'].map(id => agent(id).boss?.id ?? null);
  W.apply(state(sessions, [])); run(.05);
  assert.deepEqual(bosses(), [null, 'spruce:lead', 'spruce:lead', null, null, 'spruce:chief']);
  assert.deepEqual(W.leads.map(a => a.id), ['spruce:lead', 'spruce:chief']); assert.deepEqual(W.directs.map(a => a.id), ['spruce:far', 'spruce:lost']);
  near(agent('lead').r, 1.6); near(agent('chief').r, 1.6); near(agent('w1').r, 1.35);
  near(agent('lead').progress, (600.05 + 60) / 3360);
  W.apply(state([...sessions.slice(0, 6), session('twin', {name: 'lead'})], [])); run(.05);
  assert.deepEqual(['lead', 'w1', 'w2'].map(id => agent(id).boss), [null, null, null]);
  assert.deepEqual(W.leads.map(a => a.id), ['spruce:lead']); near(agent('chief').r, 1.35); assert.equal(agent('lead').progress, null);
});

test('only a question of a session without a manager needs the operator, and the word says why', () => {
  const {W, run, agent} = world(), worker = (id, extra) => session(id, {manager: 'lead', managerHost: 'spruce', ...extra});
  W.apply(state([session('lead', {role: 'manager', turn: 'open'}), session('plan', {turn: 'asks', stage: 'answer'}), session('accept', {turn: 'asks', stage: 'accept'}),
    session('late', {turn: 'asks', stage: 'finalize'}), session('handed', {turn: 'ended', stage: 'accept'}), session('quiet', {turn: 'quiet'}), worker('w-asks', {turn: 'asks', stage: 'proof', rounds: 2}),
    worker('w-done', {turn: 'asks', stage: 'accept'}), session('harvest', {turn: 'ended', stage: 'finalize'}), worker('w-prompt', {turn: 'approval', stage: 'proof'}),
    session('off', {turn: 'asks', status: 'disconnected'}), session('blank'), session('hostile', {turn: 'PRIVATE_CANARY'})], []));
  run(.05);
  assert.deepEqual(Object.fromEntries(W.agents.map(a => [a.name, W.stateWord(a)])), {lead: 'turn open', plan: 'needs you · plan answer', accept: 'needs you · acceptance',
    late: 'needs you · question', handed: 'task done', quiet: 'quiet', 'w-asks': 'waits for manager · overage 2', 'w-done': 'task done', harvest: 'harvest', 'w-prompt': 'needs you · approval',
    off: 'disconnected', blank: 'idle', hostile: 'idle'});
  assert.deepEqual(W.needs().map(a => a.name).sort(), ['accept', 'late', 'plan', 'w-prompt']);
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
  W.apply(state([session('solo'), session('w1', {manager: 'Emery', managerHost: 'spruce', ...timed(600, 300, 3000)}), bot('Emery'), bot('KELP'),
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
  const at = START / 1000;
  W.apply(state([session('free-timed', {mode: 'freeform', startedAt: at - 600, expectedFinishAt: at + 1200, estimateSessions: 4})], []));
  run(.05);
  assert.match(W.finishText(agent('free-timed')), /^done about \d\d:\d\d · 4 earlier sessions$/);
  assert.match(W.metaText(agent('free-timed')), /^freeform · 10 min · done about \d\d:\d\d · 4 earlier sessions · fixture$/);
});
