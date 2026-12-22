// The session bars and the totals of the live world: real steps, unknown readings and Board membership.
import test from 'node:test';
import assert from 'node:assert/strict';
import {mkdtemp, mkdir, writeFile, rm, realpath} from 'node:fs/promises';
import {createHash} from 'node:crypto';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {liveWorld, STAGES} from './world.mjs';
import {STAGES as collectorStages, validateSnapshot} from './snapshot.mjs';
import {readActivities} from './native-reader.mjs';
import {collectOnce} from './collect.mjs';

const START = Date.parse('2026-11-11T10:00:00Z');
const session = (id, extra = {}) => ({id: `spruce:${id}`, host: 'spruce', name: id, tool: 'Claude Code', status: 'connected', plot: 'fixture', projectId: 'spruce:project:fixture', ...extra});
const event = (id, kind, at, extra = {}) => ({id: `spruce:${id}`, host: 'spruce', sender: 'spruce:one', receiver: 'spruce', kind, status: 'completed', time: new Date(START + at).toISOString(), ...extra});
const state = (sessions, events, aliases = {}) => ({sessions, events, aliases, contexts: [{id: 'spruce:project:fixture', name: 'fixture'}], hosts: [{id: 'spruce', status: 'live'}]});

function world() {
  let now = START;
  const W = liveWorld({seed: 3}, () => now); W.link = true;
  // one second of world time per call, in frame-sized steps, with the wall clock moving with it
  const run = seconds => { for (let i = 0; i < seconds * 20; i++) { now += 50; W.step(.05); } };
  return {W, run, agent: id => W.agents.find(agent => agent.id === 'spruce:' + id)};
}
const near = (value, expected) => assert.ok(Math.abs(value - expected) < .001, `${value} is not near ${expected}`);

test('a bar is the share of the finished steps on the way to acceptance, and a session without a recorded step has none', () => {
  assert.deepEqual(STAGES, collectorStages);
  const {W, run, agent} = world(), other = {plot: 'other', projectId: 'spruce:project:other'}, dark = {plot: 'dark', projectId: 'spruce:project:dark'}, at = START / 1000;
  W.apply({...state([session('build', {stage: 'implement', startedAt: at - 600, stepStartedAt: at - 500}), session('none', {mode: 'spine', todoDone: 4, todoTotal: 4}), session('done', {stage: 'accept'}),
    session('review', {stage: 'diff-review', ...other}), session('odd', {stage: 'PRIVATE_CANARY', ...dark})], []),
    contexts: ['fixture', 'other', 'dark'].map(name => ({id: 'spruce:project:' + name, name}))});
  run(.05);
  // Four of the eleven steps before acceptance are done when the building starts. Time spent moves nothing.
  near(agent('build').progress, 4 / 11); near(agent('review').progress, 9 / 11); assert.equal(agent('done').progress, 1);
  run(60); near(agent('build').progress, 4 / 11);
  // The checklist of a spine session is not its way to acceptance.
  assert.equal(agent('none').progress, null); assert.equal(agent('odd').progress, null); assert.equal(agent('odd').stage, '');
  // a total is the plain average of the sessions with a bar
  const [fixture, second, third] = ['fixture', 'other', 'dark'].map(name => W.projects.find(project => project.name === name));
  near(W.projProgress(fixture), (4 / 11 + 1) / 2); assert.equal(W.projText(fixture), '3 sessions, 1 finished, 1 unknown');
  near(W.projProgress(second), 9 / 11); assert.equal(W.projText(second), '1 session');
  assert.equal(W.projProgress(third), null); assert.equal(W.projText(third), '1 session, 1 unknown');
  near(W.fleetProgress(), (4 / 11 + 1 + 9 / 11) / 3); assert.equal(W.groupProgress([agent('none'), agent('odd')]), null);
  // a stale host snapshot and a lost feed read unknown and leave every total, and the value comes back when the data does
  W.link = false; run(.05); assert.equal(agent('build').progress, null); assert.equal(W.fleetProgress(), null);
  W.link = true; run(.05); near(agent('build').progress, 4 / 11);
  W.apply(state([session('build', {stage: 'implement', status: 'stale'}), session('last', {stage: 'finalize'})], [])); run(.05);
  assert.equal(agent('build').progress, null); assert.equal(agent('last').progress, 1); near(W.fleetProgress(), 1);
});

test('the total counts the sessions on the Board: a finished one until it leaves the snapshot, never one before its start plays, nor a manager', () => {
  const {W, run, agent} = world(), change = (id, kind, at, extra) => event(id + kind.slice(8), kind, at, {sender: 'spruce:' + id, status: 'observed', ...extra});
  const busy = session('busy', {stage: 'implement', turn: 'open'}), done = session('done', {stage: 'finalize', turn: 'ended'}), lead = session('lead', {role: 'manager', stage: 'proof', turn: 'open'}), fresh = session('fresh', {stage: 'frame', turn: 'open'});
  W.apply(state([busy, done, lead, fresh], [change('fresh', 'session start', 2000)])); run(.05);
  assert.equal(agent('fresh').hidden, true); near(W.fleetProgress(), (4 / 11 + 1) / 2); assert.equal(W.countText(W.agents), '1 finished, 1 manager');
  run(2); assert.equal(agent('fresh').hidden, false); near(W.fleetProgress(), (4 / 11 + 1 + 1 / 11) / 3);
  // a harvested session leaves the total at once, and the scene when its end plays
  W.apply(state([busy, lead, fresh], [change('done', 'session end', W.t * 1000 + 1000, {reason: 'harvest'})])); run(.5); assert.equal(W.countText(W.agents), '1 manager'); assert.notEqual(agent('done').state, 'gone');
  run(2); assert.equal(agent('done').state, 'gone'); near(W.fleetProgress(), (4 / 11 + 1 / 11) / 2); assert.equal(W.countText(W.agents), '1 manager');
});

test('a freeform bar is the ticked share of its checklist as it stands, and no step text reaches snapshots', async () => {
  const {W, run, agent} = world(), list = (todoDone, todoTotal) => { W.apply(state([session('free', {mode: 'freeform', todoDone, todoTotal}), session('bare', {mode: 'freeform', startedAt: START / 1000 - 600})], [])); run(.05); return agent('free').progress; };
  // A list that grows shows the smaller share at once: the bar says what is true now.
  near(list(2, 4), .5); near(list(2, 8), .25); near(list(8, 8), 1); near(list(0, 3), 0);
  assert.equal(agent('bare').progress, null); assert.equal(W.metaText(agent('bare')), 'freeform · 10 min · fixture');
  // Snapshot boundary: only bounded integers cross; invalid/hostile counts become null.
  const base = {version: 2, epoch: 'f', sequence: 0, contexts: [], aliases: {}, events: [], host: {id: 'spruce', status: 'live', sources: {terminals: true, runs: true, inbox: true}}};
  const checked = extra => validateSnapshot({...base, sessions: [{id: 'spruce:t', host: 'spruce', name: 'w', ...extra}]}, 'spruce').sessions[0];
  assert.deepEqual([checked({todoDone: 2, todoTotal: 5}).todoDone, checked({todoDone: 2, todoTotal: 5}).todoTotal], [2, 5]);
  for (const bad of [{todoDone: 5, todoTotal: 4}, {todoDone: 0, todoTotal: 0}, {todoDone: -1, todoTotal: 3}, {todoDone: 1, todoTotal: 201}, {todoDone: 'PRIVATE_CANARY', todoTotal: 3}])
    assert.deepEqual([checked(bad).todoDone, checked(bad).todoTotal], [null, null], JSON.stringify(bad));
  // End-to-end native TodoWrite -> readActivities -> collectOnce -> validated snapshot keeps step text out.
  const home = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-todo-'))), sid = '22222222-3333-4444-5555-666666666666';
  const ws = join(home, 'free-ws'), launch = join(home, '.local/state/slopmeister/launch'), store = join(home, '.claude/projects/p');
  process.env.IKARUS_HOST = 'spruce';
  try {
    await mkdir(ws); await mkdir(launch, {recursive: true}); await mkdir(store, {recursive: true});
    await writeFile(join(launch, createHash('sha256').update(ws).digest('hex') + '.json'), JSON.stringify({state: 'confirmed', workspace: ws, session_id: sid, tool: 'claude'}), {mode: 0o600});
    await writeFile(join(store, sid + '.jsonl'), JSON.stringify({type: 'assistant', timestamp: new Date().toISOString(), message: {model: 'claude-opus-5-5', stop_reason: 'tool_use',
      content: [{type: 'tool_use', id: 'tu-todo', name: 'TodoWrite', input: {todos: [{content: 'PRIVATE_CANARY secret step', status: 'completed'}, {content: 'PRIVATE_CANARY next', status: 'pending'}]}}]}}) + '\n');
    const act = await readActivities([{id: 'spruce:t1', host: 'spruce', workspace: ws}], {}, {home, vault: join(home, 'vault')});
    assert.deepEqual([act.facts['spruce:t1'].todoDone, act.facts['spruce:t1'].todoTotal], [1, 2]);
    const collected = await collectOnce('spruce', {}, {home, vault: join(home, 'vault'), progress: {program: ''},
      query: async (_h, src) => src === 'terminals' ? {terminals: [{handle: 't1', worktreePath: ws, agentIdentity: 'claude', connected: true}]} : src === 'runs' ? {runs: []} : {messages: []}});
    assert.deepEqual([collected.snapshot.sessions[0].todoDone, collected.snapshot.sessions[0].todoTotal], [1, 2]);
    assert.ok(!JSON.stringify(collected.snapshot).includes('PRIVATE_CANARY'));
    assert.ok(!JSON.stringify(collected.cursor).includes('PRIVATE_CANARY'));
  } finally { await rm(home, {recursive: true}); }
});
