import test from 'node:test';
import assert from 'node:assert/strict';
import {liveWorld} from './world.mjs';

const START = Date.parse('2026-11-11T10:00:00Z');
const session = (id, extra = {}) => ({id: `spruce:${id}`, host: 'spruce', name: id, tool: 'Claude Code', status: 'connected', plot: 'fixture', projectId: 'spruce:project:fixture', ...extra});
const event = (id, kind, at, extra = {}) => ({id: `spruce:${id}`, host: 'spruce', sender: 'spruce:one', receiver: 'spruce', kind, status: 'completed', time: new Date(START + at).toISOString(), ...extra});
const state = (sessions, events, aliases = {}) => ({sessions, events, aliases, contexts: [{id: 'spruce:project:fixture', name: 'fixture'}], hosts: [{id: 'spruce', status: 'live', progress: {status: 'read'}}]});

function world() {
  let now = START;
  const W = liveWorld({seed: 3}, () => now); W.link = true;
  // one second of world time per call, in frame-sized steps, with the wall clock moving with it
  const run = seconds => { for (let i = 0; i < seconds * 20; i++) { now += 50; W.step(.05); } };
  return {W, run, agent: id => W.agents.find(agent => agent.id === 'spruce:' + id)};
}

test('a current native event starts its flight on the next drive without a replay hold', () => {
  const {W, run} = world();
  W.apply(state([session('one')], [event('prompt', 'command', 0)]));
  run(.05);
  assert.equal(W.traced('spruce:prompt').flown, true);
  assert.equal(W.stats.flights, 1);
});

test('every flight is one event of the feed, and a quiet feed gives a quiet picture', () => {
  const {W, run} = world();
  W.apply(state([session('one'), session('two')], []));
  run(120);
  assert.equal(W.flights.length, 0); assert.deepEqual(W.stats, {events: 0, flights: 0, returns: 0, history: 0, unplaced: 0});
  assert.ok(W.agents.every(agent => agent.state === 'idle'));
  const at = 120000, call = event('call', 'command', at, {status: 'requested', program: 'git'});
  W.apply(state([session('one'), session('two')], [call]));
  run(.05); assert.equal(W.stats.flights, 1); assert.equal(W.flights.length, 1);
  assert.equal(W.flights[0].label, 'run · git'); assert.equal(W.flights[0].from.id, 'spruce:one'); assert.equal(W.flights[0].to.name, 'fixture');
  // an action alone makes nobody working, Orca's state does
  assert.equal(W.busy(), 0);
  // the same event in a later frame is not a second flight, and no way back starts before the real result
  W.apply(state([session('one'), session('two')], [call]));
  run(30); assert.equal(W.stats.flights, 1); assert.equal(W.stats.returns, 0); assert.equal(W.flights.length, 0);
  W.apply(state([session('one'), session('two')], [{...call, status: 'completed', time: new Date(START + at + 40000).toISOString()}]));
  run(30); assert.deepEqual(W.stats, {events: 1, flights: 1, returns: 1, history: 0, unplaced: 0});
  assert.deepEqual(W.traced('spruce:call').returned, true);
});

test('each fixed kind flies to its own target with a fixed word, and names from the feed never become flight text', () => {
  const {W, run} = world(), sessions = [session('one'), session('two', {tool: 'Codex'}), session('three', {tool: 'Antigravity', model: 'gemini-4-neon-high'})];
  W.apply(state(sessions, [event('m1', 'model call', 0, {receiver: 'spruce:model', rawType: 'usage', tokens: 1234}),
    event('m2', 'model call', 500, {sender: 'spruce:two', receiver: 'spruce:model', rawType: 'token_count', tokens: 77}),
    event('m3', 'model call', 1000, {receiver: 'spruce:model', rawType: 'usage', tokens: null}),
    event('m4', 'model call', 1200, {sender: 'spruce:three', receiver: 'spruce:model', rawType: 'planner_response', tokens: 1500, model: 'gemini-4-neon-high'}),
    event('m5', 'model call', 1300, {sender: 'spruce:three', receiver: 'spruce:model', rawType: 'planner_response', tokens: 900, model: 'claude-opus-5-5'}),
    event('m6', 'model call', 1350, {sender: 'spruce:three', receiver: 'spruce:model', rawType: 'planner_response', tokens: 500, model: 'gpt-5'}),
    event('m7', 'model call', 1400, {sender: 'spruce:three', receiver: 'spruce:model', rawType: 'planner_response', tokens: 300, model: 'other-model'}),
    event('v', 'vault read', 1500), event('w', 'external tool', 2000), event('s', 'subagent', 2500), event('t', 'tool', 3000),
    event('c', 'command', 3500, {program: '<img src=x>'}), event('talk', 'dispatch', 4000, {receiver: 'spruce:run:r1'}),
    event('self', 'message', 4500, {receiver: 'spruce:one'}), event('ghost', 'command', 5000, {sender: 'spruce:nobody'}), event('odd', 'unheard kind', 5500)],
    {'spruce:run:r1': 'spruce:two'}));
  const seen = []; const launch = W.launch;
  W.launch = (from, to, kc, label, o) => { seen.push([from.id, to.id, kc, label]); return launch(from, to, kc, label, o); };
  run(40);
  assert.deepEqual(seen, [['spruce:one', '#claude', 'model', 'Claude · 1.2k tokens'], ['spruce:two', '#gpt', 'model', 'GPT · 77 tokens'], ['spruce:one', '#claude', 'model', 'Claude'],
    ['spruce:three', '#gemini', 'model', 'Gemini · 1.5k tokens'], ['spruce:three', '#claude', 'model', 'Claude · 900 tokens'],
    ['spruce:three', '#gpt', 'model', 'GPT · 500 tokens'], ['spruce:three', '#gemini', 'model', 'Gemini · 300 tokens'],
    ['spruce:one', '#vault', 'files', 'read · vault note'], ['spruce:one', '#web', 'world', 'external tool'], ['spruce:one', '#p:fixture', 'run', 'subagent'],
    ['spruce:one', '#p:fixture', 'run', 'tool'], ['spruce:one', '#p:fixture', 'run', 'command'], ['spruce:one', 'spruce:two', 'talk', 'dispatch']]);
  assert.equal(W.stats.events, 16); assert.equal(W.stats.flights, 13); assert.equal(W.stats.unplaced, 3);
  // Every hub, including Gemini, has finite coordinates across both layouts.
  for (const mode of ['project', 'boss']) {
    W.layout(mode);
    for (const hub of Object.values(W.hubs)) assert.ok(Number.isFinite(hub.tx) && Number.isFinite(hub.ty) && Number.isFinite(hub.tz), `${mode}:${hub.key}`);
  }
});

test('the life cycle comes from facts: a session appears, changes and leaves with the state, and an old event is history', () => {
  const {W, run} = world();
  W.apply(state([session('one')], [event('old', 'command', -200000)]));
  run(1); assert.equal(W.stats.history, 1); assert.equal(W.stats.flights, 0);
  assert.deepEqual(W.agents.map(agent => [agent.id, agent.name, agent.tool, agent.project.name]), [['spruce:one', 'one', 'claude', 'fixture']]);
  W.apply(state([session('one', {status: 'disconnected', plot: 'unknown'}), session('late', {host: 'elsewhere'})], []));
  assert.equal(W.agents.length, 1); assert.equal(W.stateWord(W.agents[0]), 'disconnected');
  assert.deepEqual(W.projects.map(project => project.name), ['planet unknown']);
  W.apply(state([], []));
  assert.equal(W.agents.length, 0); assert.equal(W.projects.length, 0);
  W.apply({sessions: 'broken'}); W.apply(null); assert.equal(W.agents.length, 0);
});

test('a harvest step, a talk to GitHub and a file class get their own fixed word and target', () => {
  const {W, run} = world();
  W.apply(state([session('one')], [event('a', 'command', 0, {step: 'merge', program: 'gh', github: true}), event('b', 'command', 500, {step: 'vault commit'}),
    event('c', 'command', 1000, {step: 'remove worktree', program: 'git'}), event('d', 'command', 1500, {program: 'git', github: true}), event('e', 'command', 2000, {github: true}),
    event('f', 'command', 2500, {step: 'PRIVATE_CANARY', program: 'git'}), event('g', 'command', 3000, {program: 'gh', github: 'yes'}),
    event('h', 'file edit', 3500, {fileClass: 'test'}), event('i', 'file read', 4000, {fileClass: 'PRIVATE_CANARY'}), event('j', 'vault edit', 4500, {fileClass: 'code'})]));
  const seen = []; const launch = W.launch;
  W.launch = (from, to, kc, label, o) => { seen.push([to.id, kc, label]); return launch(from, to, kc, label, o); };
  run(40);
  assert.deepEqual(seen, [['#github', 'world', 'merge · GitHub'], ['#vault', 'files', 'commit · vault'], ['#p:fixture', 'run', 'remove · worktree'], ['#github', 'world', 'run · git · GitHub'],
    ['#p:fixture', 'run', 'command'], ['#p:fixture', 'run', 'run · git'], ['#p:fixture', 'run', 'run · gh'], ['#p:fixture', 'files', 'edit · test file'], ['#p:fixture', 'files', 'read · file'],
    ['#vault', 'files', 'edit · vault note']]);
});

test('a session start and end play when the replay reaches them, and more rounds and a reached acceptance play once', () => {
  const {W, run, agent} = world(), change = (id, kind, at, extra) => event(id + kind.slice(8), kind, at, {sender: 'spruce:' + id, status: 'observed', ...extra});
  const one = extra => session('one', {stage: 'implement', rounds: 0, ...extra});
  // a start that is long past shows its session at once
  W.apply(state([one(), session('old')], [change('old', 'session start', -200000)])); run(1);
  assert.ok(!agent('old').hidden); assert.equal(W.life.born, 0);
  const start = change('two', 'session start', 2000);
  W.apply(state([one(), session('old'), session('two', {turn: 'open'})], [start]));
  assert.equal(agent('two').hidden, true); assert.equal(agent('two').tvis, 0); assert.equal(W.stats.events, 0);
  run(.5); assert.equal(agent('two').hidden, true);
  run(.6); assert.equal(agent('two').hidden, false); assert.equal(agent('two').phase, 'born'); assert.equal(agent('two').tvis, 1); assert.equal(W.life.born, 1);
  W.apply(state([one(), session('old'), session('two', {turn: 'open'})], [start])); assert.equal(agent('two').hidden, false);
  // the first light of a new session shows it before its start time
  W.apply(state([one(), session('old'), session('two', {turn: 'open'}), session('three')], [change('three', 'session start', 27000), event('first', 'command', W.t * 1000, {sender: 'spruce:three'})]));
  run(2); assert.equal(agent('three').hidden, false); assert.equal(W.stats.flights, 1); assert.equal(W.life.born, 2);
  // an end after harvest steps: the session stays until the replay reaches its end, plays the harvest and leaves
  const two = agent('two');
  W.apply(state([one(), session('old'), session('three')], [change('two', 'session end', W.t * 1000 + 1000, {reason: 'harvest'})]));
  run(.5); assert.equal(agent('two'), two); assert.notEqual(two.state, 'gone');
  run(2); assert.equal(two.state, 'gone'); assert.equal(W.stateWord(two), 'docked', 'the end word replaces the turn word'); assert.equal(W.life.harvest, 1); assert.ok(W.agents.includes(two));
  run(11); assert.ok(!W.agents.includes(two)); assert.ok(!W.objs.includes(two));
  // any other end: nobody knows who stopped it
  const old = agent('old');
  W.apply(state([one(), session('three')], [change('old', 'session end', W.t * 1000)]));
  run(1); assert.equal(old.state, 'gone'); assert.equal(W.stateWord(old), 'ended'); assert.equal(W.life.delete, 1);
  // a session that comes back before its end plays stays
  W.apply(state([session('three')], [change('one', 'session end', W.t * 1000 + 10000)])); run(5);
  W.apply(state([one(), session('three')], [])); run(12);
  assert.equal(agent('one').state, 'idle'); assert.equal(W.life.delete, 1); assert.deepEqual(W.agents.map(a => a.name), ['one', 'three']);
  // more rounds and a reached acceptance play once, and a failed reading replays nothing
  W.apply(state([one({rounds: 1}), session('three')], [])); W.apply(state([one({rounds: undefined}), session('three')], [])); W.apply(state([one({rounds: 1}), session('three')], []));
  assert.equal(W.life.over, 1); assert.equal(agent('one').over, 1); assert.equal(W.life.finish, 0);
  W.apply(state([one({rounds: 1, stage: ''}), session('three')], [])); W.apply(state([one({rounds: 1, stage: 'accept'}), session('three')], []));
  W.apply(state([one({rounds: 1, stage: 'finalize'}), session('three'), session('four', {rounds: 3, stage: 'accept'})], []));
  assert.equal(W.life.finish, 1); assert.equal(W.life.over, 1); assert.equal(agent('four').over, 3);
});

test('a burst above the pace loses no light, a session ends after its waiting lights, and only a full queue makes history', () => {
  const {W, run, agent} = world(), burst = (name, count, at) => Array.from({length: count}, (_, n) => event(name + n, 'command', at + n));
  // 600 fresh events need 90 seconds at the pace of this test: the last ones wait more than a minute and still fly
  W.apply(state([session('one')], burst('a', 600, 0))); run(92);
  assert.equal(W.stats.flights, 600); assert.equal(W.stats.history, 0); assert.equal(W.stats.unplaced, 0);
  // the end of a session waits for the lights that are older than the end, not for a later one
  W.apply(state([session('one'), session('two')], [...burst('b', 60, 120000), event('later', 'command', 200000, {sender: 'spruce:two'})]));
  W.apply(state([session('two')], [event('end', 'session end', 122000, {status: 'observed'})]));
  run(32); assert.notEqual(agent('one').state, 'gone'); assert.ok(W.stats.flights < 660);
  run(8); assert.equal(agent('one').state, 'gone'); assert.equal(W.stats.flights, 660); assert.equal(W.stats.unplaced, 0);
  // the queue has a bound: an event that finds it full counts as history
  W.apply(state([session('two')], burst('c', 6000, 150000))); assert.equal(W.stats.history, 1); assert.equal(W.stats.events, 6661);
});


test('a host named like a hub, the heart or a project keeps its own object, so its card is the one a reload restores', () => {
  const {W} = world(), names = ['web', 'you', 'core', 'vault', 'p-fixture'];
  W.apply({...state([session('one', {id: 'web:one', host: 'web', projectId: 'web:project:fixture'})], []), contexts: [{id: 'web:project:fixture', name: 'fixture'}],
    hosts: names.map(id => ({id, status: 'live', progress: {status: 'read'}}))});
  const ids = W.objs.map(o => o.id);
  assert.equal(new Set(ids).size, ids.length, ids.join(' '));
  for (const id of names) assert.equal(W.objs.find(o => o.id === id)?.type, 'machine', id);
  assert.ok(W.projects.some(p => p.name === 'fixture'));
});

test('a recorded command shows the current program name without rewriting the event', () => {
  const {W, run} = world(), old = event('old', 'command', 0, {program: 'slopmeister'});
  W.apply(state([session('one')], [old]));
  const labels = [];
  W.launch = (from, to, kind, label) => labels.push(label);
  run(2);
  assert.deepEqual(labels, ['run · ikarus']);
  assert.equal(old.program, 'slopmeister');
});
