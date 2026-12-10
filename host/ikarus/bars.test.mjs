// The session bars and the totals of the live world: working time, pauses, unknown readings and Board membership.
import test from 'node:test';
import assert from 'node:assert/strict';
import {liveWorld, STAGES} from './world.mjs';
import {STAGES as collectorStages} from './snapshot.mjs';

const START = Date.parse('2026-11-11T10:00:00Z');
const session = (id, extra = {}) => ({id: `spruce:${id}`, host: 'spruce', name: id, tool: 'Claude Code', status: 'connected', plot: 'fixture', projectId: 'spruce:project:fixture', ...extra});
const event = (id, kind, at, extra = {}) => ({id: `spruce:${id}`, host: 'spruce', sender: 'spruce:one', receiver: 'spruce', kind, status: 'completed', time: new Date(START + at).toISOString(), ...extra});
const state = (sessions, events, aliases = {}) => ({sessions, events, aliases, contexts: [{id: 'spruce:project:fixture', name: 'fixture'}], hosts: [{id: 'spruce', status: 'live'}]});

function world() {
  let now = START;
  const W = liveWorld({seed: 3}, () => now); W.link = true;
  // one second of world time per call, in frame-sized steps, with the wall clock moving with it
  const run = seconds => { for (let i = 0; i < seconds * 20; i++) { now += 50; W.step(.05); } };
  // the wall clock alone, as in a hidden tab that receives feed updates but draws no frame
  const skip = seconds => { now += seconds * 1000; };
  return {W, run, skip, agent: id => W.agents.find(agent => agent.id === 'spruce:' + id)};
}
const near = (value, expected) => assert.ok(Math.abs(value - expected) < .001, `${value} is not near ${expected}`);
// times in seconds before the start of the test: the task start, the step start and the expected finish after the step start
const timed = (started, step, rest) => ({startedAt: START / 1000 - started, stepStartedAt: START / 1000 - step, expectedFinishAt: START / 1000 - step + rest});

test('a bar fills with the working time up to the usual end of its step, and a session without a full reading reads unknown and does not count', () => {
  assert.deepEqual(STAGES, collectorStages);
  const {W, run, agent} = world(), other = {plot: 'other', projectId: 'spruce:project:other'}, dark = {plot: 'dark', projectId: 'spruce:project:dark'};
  W.apply({...state([session('half', {stage: 'implement', ...timed(600, 500, 7000)}), session('none'), session('done', {stage: 'accept', ...timed(3000, 1000, 0)}),
    session('late', {stage: 'answer', ...timed(14400, 13200, 10200), ...other}), session('bare', {stage: 'proof', ...other}),
    session('odd', {stage: 'PRIVATE_CANARY', ...timed(600, 500, 7000), ...dark})], []),
    contexts: ['fixture', 'other', 'dark'].map(name => ({id: 'spruce:project:' + name, name}))});
  run(.05);
  // 600 s worked of 100 s before the step plus 7000 s to acceptance. The late session holds at 1200 s plus one of nine equal shares of its 10200 s rest.
  near(agent('half').progress, 600 / 7100); assert.equal(agent('done').progress, 1); near(agent('late').progress, (1200 + 10200 / 9) / 11400);
  assert.equal(agent('late').late, true); assert.equal(agent('half').late, false);
  assert.equal(W.metaText(agent('late')).split(' · ').slice(0, 3).join(' · '), 'answer · 3 h 40 min in step · late, step usually 18 min');
  assert.equal(agent('none').progress, null); assert.equal(agent('bare').progress, null); assert.equal(agent('odd').progress, null); assert.equal(agent('odd').stage, '');
  // each session weighs with its expected working time, a finished one with the time it took
  const [fixture, second, third] = ['fixture', 'other', 'dark'].map(name => W.projects.find(project => project.name === name));
  near(W.projProgress(fixture), (600 + 2000) / 9100); assert.equal(W.projText(fixture), '3 sessions, 1 finished, 1 unknown');
  near(W.projProgress(second), (1200 + 10200 / 9) / 11400); assert.equal(W.projText(second), '2 sessions, 1 late, 1 unknown');
  assert.equal(W.projProgress(third), null); assert.equal(W.projText(third), '1 session, 1 unknown');
  near(W.fleetProgress(), (600 + 2000 + 1200 + 10200 / 9) / (7100 + 2000 + 11400)); assert.equal(W.groupProgress([agent('none'), agent('odd')]), null);
  // a stale host snapshot and a lost feed read unknown and leave every total, and the value comes back when the data does
  W.link = false; run(.05); assert.equal(agent('half').progress, null); assert.equal(agent('done').progress, null); assert.equal(W.fleetProgress(), null);
  W.link = true; run(.05); near(agent('half').progress, 600.1 / 7100);
  W.apply(state([session('half', {stage: 'implement', status: 'stale', ...timed(600, 500, 7000)}), session('done', {stage: 'accept', ...timed(3000, 1000, 0)})], [])); run(.05);
  assert.equal(agent('half').progress, null); near(W.fleetProgress(), 1);
  // a stage after acceptance stays the whole task, also without times, and nothing known is an unknown total
  W.apply(state([session('last', {stage: 'finalize'})], [])); run(.05); assert.equal(agent('last').progress, 1); near(W.fleetProgress(), 1);
  W.apply(state([session('none')], [])); run(.05); assert.equal(W.fleetProgress(), null);
});

test('the bar pauses while the session asks, keeps waits out of its expected time and never goes back', () => {
  const {W, run, skip, agent} = world(), lead = session('lead', {role: 'manager'});
  const q = extra => session('q', {stage: 'implement', turn: 'open', ...timed(600, 300, 3000), ...extra});
  const w = turn => session('w', {stage: 'implement', turn, manager: 'lead', managerHost: 'spruce', ...timed(600, 300, 3000)});
  W.apply(state([lead, q(), w('open')], [])); run(.05); near(agent('q').progress, 600 / 3300);
  // a question of the session, and one a worker sends through its manager: the time of the wait is no work
  W.apply(state([lead, q({turn: 'asks'}), w('asks')], [])); run(100);
  near(agent('q').progress, 600 / 3300); near(agent('w').progress, 600 / 3300); assert.equal(agent('w').state, 'idle');
  // the feed changes while no frame is drawn: 50 s of work between two waits count, the waits do not
  W.apply(state([lead, q(), w('open')], [])); skip(50); W.apply(state([lead, q({turn: 'asks'}), w('open')], [])); skip(30);
  W.apply(state([lead, q(), w('open')], [])); run(.05); near(agent('q').progress, 650 / 3300); near(agent('w').progress, 680 / 3300);
  // the next step starts after 130 s of waits: they stay out of the time the task took so far
  const step = START / 1000 + 181;
  W.apply(state([lead, q({stage: 'proof', stepStartedAt: step, expectedFinishAt: step + 2000})], [])); run(.05);
  near(agent('q').weight, step - START / 1000 + 600 - 130 + 2000); near(agent('q').progress, 650.15 / agent('q').weight);
  // a later estimate that ends far later stops the fill and keeps the value shown
  const shown = agent('q').progress;
  W.apply(state([lead, q({stage: 'proof', stepStartedAt: step, expectedFinishAt: step + 20000})], [])); run(10); assert.equal(agent('q').progress, shown);
});

test('a late step start counts only the waits before it, a cut reading keeps them, and a question or a start replay holds no new value', () => {
  const {W, run, skip, agent} = world(), at = (step, rest) => ({startedAt: START / 1000 - 120, stepStartedAt: START / 1000 + step, expectedFinishAt: START / 1000 + step + rest});
  const row = (id, extra) => session(id, {stage: 'implement', turn: 'open', ...at(-60, 700), ...extra});
  // the answer and the next step arrive in one update 90 s after the question: the step began after 60 s of it
  W.apply(state([row('a', {turn: 'asks'}), row('b', {turn: 'asks'})], [])); skip(45);
  W.apply(state([row('a', {turn: 'asks'}), row('b', {stage: '', startedAt: null, stepStartedAt: null, expectedFinishAt: null})], [])); skip(45);
  W.apply(state([row('a', {stage: 'proof', ...at(60, 300)}), row('b')], [])); run(.05);
  near(agent('a').weight, 120 + 60 - 60 + 300);
  // a cut reading between two readings of the same step: the 45 s wait after the step start stays out of the time before it
  near(agent('b').weight, 760);
  // a shorter estimate while the session asks holds the shown value, the answer lets it fill again
  W.apply(state([row('c', {turn: 'asks'})], [])); run(.05); const shown = agent('c').progress;
  W.apply(state([row('c', {turn: 'asks', ...at(-60, 300)})], [])); run(1); assert.equal(agent('c').progress, shown);
  W.apply(state([row('c', at(-60, 300))], [])); run(.05); assert.ok(agent('c').progress > shown);
  // an estimate revised before the start replay: the first shown value is the current one
  const later = world(), change = event('d-start', 'session start', 2000, {sender: 'spruce:d', status: 'observed'});
  later.W.apply(state([row('d', {startedAt: START / 1000 - 600, ...at(-60, 40)})], [change])); later.run(.05); assert.equal(later.agent('d').hidden, true);
  later.W.apply(state([row('d', {startedAt: START / 1000 - 600, ...at(-60, 1940)})], [change])); later.run(3);
  assert.equal(later.agent('d').hidden, false); assert.ok(later.agent('d').progress < .3, `${later.agent('d').progress} keeps the value of the old estimate`);
});

test('the total counts the sessions on the Board: a finished one until it leaves, never one before its start plays, nor a manager', () => {
  const {W, run, agent} = world(), change = (id, kind, at, extra) => event(id + kind.slice(8), kind, at, {sender: 'spruce:' + id, status: 'observed', ...extra});
  const busy = session('busy', {stage: 'implement', turn: 'open', estimateSessions: 4, ...timed(600, 300, 3000)}), done = session('done', {stage: 'finalize', turn: 'ended', ...timed(5000, 1000, 0)});
  const lead = session('lead', {role: 'manager', stage: 'implement', turn: 'open', ...timed(600, 300, 3000)}), fresh = session('fresh', {stage: 'frame', turn: 'open', estimateSessions: 2, ...timed(10, 10, 9000)});
  // on the first load a finished session counts in full with the 4000 s it took, and a manager stays out and is named, even with times of its own
  W.apply(state([busy, done, lead, fresh], [change('fresh', 'session start', 2000)])); run(.05);
  assert.equal(agent('fresh').hidden, true); near(W.fleetProgress(), (600 + 4000) / 7300);
  assert.equal(W.countText(W.agents), '1 finished, 1 manager'); assert.match(W.lastFinish(), /^last finish about \d\d:\d\d · at least 4 earlier sessions$/);
  run(2); assert.equal(agent('fresh').hidden, false); assert.ok(W.fleetProgress() < (600 + 4000) / 7300); assert.match(W.lastFinish(), / · at least 2 earlier sessions$/);
  // a harvested session leaves the total once its end plays
  W.apply(state([busy, lead, fresh], [change('done', 'session end', W.t * 1000 + 1000, {reason: 'harvest'})])); run(.5); assert.equal(W.countText(W.agents), '1 finished, 1 manager');
  run(2); assert.equal(agent('done').state, 'gone'); near(W.fleetProgress(), (agent('busy').progress * 3300 + agent('fresh').progress * 9000) / 12300);
  assert.equal(W.countText(W.agents), '1 manager');
});
