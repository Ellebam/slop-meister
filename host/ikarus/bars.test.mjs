// The session bars and the totals of the live world: working time, pauses, unknown readings and Board membership.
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

test('a spine bar follows step_usual_seconds when the plot has samples and falls back to equal split without them', () => {
  const {W, run, agent} = world();
  // implement has DONE - rank = 7 stages left; equal split of 7000 s rest would be 1000 s, real median is 4200 s.
  W.apply(state([
    session('real', {stage: 'implement', ...timed(3100, 3000, 7000), stepUsualSeconds: 4200, stepUsualSessions: 10}),
    session('real-late', {stage: 'implement', ...timed(5000, 4900, 7000), stepUsualSeconds: 4200, stepUsualSessions: 10}),
    session('zero-sec', {stage: 'implement', ...timed(3100, 3000, 7000), stepUsualSeconds: 0, stepUsualSessions: 5}),
    session('zero-samples', {stage: 'implement', ...timed(3100, 3000, 7000), stepUsualSeconds: 4200, stepUsualSessions: 0}),
    session('no-median', {stage: 'implement', ...timed(3100, 3000, 7000), stepUsualSeconds: null, stepUsualSessions: 0}),
  ], []));
  run(.05);
  // With real median (4200 s): 3100 s worked is within 100 + 4200, so not late and fills to 3100 / 7100.
  near(agent('real').progress, 3100 / 7100); assert.equal(agent('real').late, false); assert.equal(agent('real').usual, 4200);
  // Past 100 + 4200: holds at 4300 / 7100, late, and metaText reports the real median (1 h 10 min).
  near(agent('real-late').progress, 4300 / 7100); assert.equal(agent('real-late').late, true);
  assert.match(W.metaText(agent('real-late')), /late, step usually 1 h 10 min/);
  // Sampled zero-second median is valid (holds at step start instead of falling back to equal split).
  near(agent('zero-sec').progress, 100 / 7100); assert.equal(agent('zero-sec').late, true); assert.equal(agent('zero-sec').usual, 0);
  assert.match(W.metaText(agent('zero-sec')), /late, step usually under 1 min/);
  // Without usable median samples: falls back to equal split (7000 / 7 = 1000 s), so 3100 s holds at 1100 / 7100 and is late.
  for (const id of ['zero-samples', 'no-median']) {
    near(agent(id).progress, (100 + 1000) / 7100); assert.equal(agent(id).late, true); assert.equal(agent(id).usual, 1000);
  }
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

test('freeform and zero-history sessions get checklist bars, growing totals never move backward, and no step text reaches snapshots', async () => {
  const {W, run, agent} = world();
  W.apply(state([
    session('free-list', {mode: 'freeform', todoDone: 2, todoTotal: 4}),
    session('free-empty', {mode: 'freeform'}),
    session('zero-hist', {mode: 'spine', stage: 'implement', estimateSessions: 0, todoDone: 3, todoTotal: 4}),
    session('spine-unknown', {mode: 'spine', stage: '', todoDone: 4, todoTotal: 4}),
  ], []));
  run(.05);
  near(agent('free-list').progress, .5); assert.equal(agent('free-empty').progress, null);
  near(agent('zero-hist').progress, .75); assert.equal(agent('spine-unknown').progress, .98, 'spine session without stage never shows 100% before acceptance');
  // Wrong input: TodoWrite total grows mid-task (2/4 -> 2/8) must NEVER move the bar backward; later 5/8 advances.
  W.apply(state([session('free-list', {mode: 'freeform', todoDone: 2, todoTotal: 8}), session('zero-hist', {mode: 'spine', stage: 'implement', todoDone: 4, todoTotal: 4})], []));
  run(.05);
  near(agent('free-list').progress, .5); assert.equal(agent('zero-hist').progress, .98);
  W.apply(state([session('free-list', {mode: 'freeform', todoDone: 5, todoTotal: 8})], [])); run(.05); near(agent('free-list').progress, 5 / 8);
  // Completed freeform list (3/3 -> 1.0): growing (3/5) and reopening an item (2/6) hold at 1.0; fresh list at zero (0/4) resets cleanly.
  W.apply(state([session('free-list', {mode: 'freeform', todoDone: 3, todoTotal: 3})], [])); run(.05); assert.equal(agent('free-list').progress, 1);
  W.apply(state([session('free-list', {mode: 'freeform', todoDone: 3, todoTotal: 5})], [])); run(.05); assert.equal(agent('free-list').progress, 1);
  W.apply(state([session('free-list', {mode: 'freeform', todoDone: 2, todoTotal: 6})], [])); run(.05); assert.equal(agent('free-list').progress, 1);
  W.apply(state([session('free-list', {mode: 'freeform', todoDone: 0, todoTotal: 4})], [])); run(.05); assert.equal(agent('free-list').progress, 0);
  // Freeform elapsed-median fallback: bare freeform with no history stays null; seeded freeform fills monotonically capped at 98%, pauses on asks, and yields to checklists.
  const ft = START / 1000;
  W.apply(state([
    session('free-no-hist', {mode: 'freeform', startedAt: ft - 600}),
    session('free-timed', {mode: 'freeform', turn: 'open', startedAt: ft - 600, expectedFinishAt: ft + 600, estimateSessions: 5}),
    session('free-late', {mode: 'freeform', turn: 'open', startedAt: ft - 2000, expectedFinishAt: ft - 200, estimateSessions: 3}),
    session('free-both', {mode: 'freeform', turn: 'open', startedAt: ft - 600, expectedFinishAt: ft + 600, estimateSessions: 5, todoDone: 3, todoTotal: 4}),
  ], []));
  run(.05);
  assert.equal(agent('free-no-hist').progress, null);
  near(agent('free-timed').progress, .5); assert.equal(agent('free-timed').late, false);
  near(agent('free-late').progress, .98); assert.equal(agent('free-late').late, true);
  near(agent('free-both').progress, .75, 'checklist takes priority over elapsed-median fallback');
  W.apply(state([session('free-timed', {mode: 'freeform', turn: 'asks', startedAt: ft - 600, expectedFinishAt: ft + 600, estimateSessions: 5})], []));
  const pausedAt = agent('free-timed').progress; run(60); near(agent('free-timed').progress, pausedAt);
  // Snapshot boundary: only bounded integers cross; invalid/hostile counts become null.
  const base = {version: 2, epoch: 'f', sequence: 0, contexts: [], aliases: {}, events: [], host: {id: 'spruce', status: 'live', sources: {terminals: true, runs: true, inbox: true}}};
  const checked = extra => validateSnapshot({...base, sessions: [{id: 'spruce:t', host: 'spruce', name: 'w', ...extra}]}, 'spruce').sessions[0];
  assert.deepEqual([checked({stepUsualSeconds: 420, stepUsualSessions: 5, todoDone: 2, todoTotal: 5}).stepUsualSeconds, checked({stepUsualSeconds: 420, stepUsualSessions: 5}).stepUsualSessions,
    checked({todoDone: 2, todoTotal: 5}).todoDone, checked({todoDone: 2, todoTotal: 5}).todoTotal], [420, 5, 2, 5]);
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
