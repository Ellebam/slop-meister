import test from 'node:test';
import assert from 'node:assert/strict';
import {mkdtemp, rm, realpath} from 'node:fs/promises';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {INTERVAL, KEEP} from './progress.mjs';
import {runCollector} from './collect.mjs';
import {validateSnapshot} from './snapshot.mjs';
import {query, readHost, sourceReader, commandFor} from './source.mjs';
import {liveWorld} from './world.mjs';
// Every install names its host. These tests run as the viewer host.
process.env.IKARUS_HOST = 'spruce';

// The data faults of a loaded host: a failed timing reading, orphaned terminals, equal names, a queue of old events, a stream before its first sample, and bots.
const row = name => JSON.stringify({name, tool: 'claude', state: 'known', stage: 'implement', step_started_at: 1794000000, expected_finish_at: 1794003600,
  extra_rounds: 0, started_at: 1793990000, estimate_sessions: 6, manager: null, manager_host: null});
const START = Date.parse('2026-11-11T10:00:00Z');
const session = (id, extra = {}) => ({id: `spruce:${id}`, host: 'spruce', name: id, tool: 'Claude Code', status: 'connected', plot: 'fixture', projectId: 'spruce:project:fixture', ...extra});
const event = (id, kind, at, extra = {}) => ({id: `spruce:${id}`, host: 'spruce', sender: 'spruce:one', receiver: 'spruce', kind, status: 'completed', time: new Date(START + at).toISOString(), ...extra});
const state = (sessions, events) => ({sessions, events, aliases: {}, contexts: [{id: 'spruce:project:fixture', name: 'fixture'}], hosts: [{id: 'spruce', status: 'live', progress: {status: 'read'}}]});
function world() {
  let now = START;
  const W = liveWorld({seed: 3}, () => now); W.link = true;
  const run = seconds => { for (let i = 0; i < seconds * 20; i++) { now += 50; W.step(.05); } };
  return {W, run, agent: id => W.agents.find(agent => agent.id === 'spruce:' + id)};
}
const near = (value, expected) => assert.ok(Math.abs(value - expected) < .001, `${value} is not near ${expected}`);

test('a failed reading keeps the last good rows with their own identity, until five minutes after that reading', {timeout: 60000}, async t => {
  const directory = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-kept-'))), controller = new AbortController();
  const start = Date.now(); let now = start, reads = 0, scans = 0, native = 'native', lastReadAt = -Infinity, readDone = null; const seen = [];
  const sources = {initialized: true, refresh: async () => false, inputs: () => ({})};
  const awaitRead = () => new Promise(resolve => { if (controller.signal.aborted) return resolve(); readDone = resolve; controller.signal.addEventListener('abort', resolve, {once: true}); });
  t.signal.addEventListener('abort', () => controller.abort(), {once: true});
  try {
    await runCollector('spruce', {}, {directory, sources, signal: controller.signal, clock: () => now,
      progress: {program: '/fixture/slopmeister', run: async () => { const out = ++reads === 1 ? row('worker') : null; lastReadAt = now; const done = readDone; readDone = null; done?.(); return out; }},
      collect: async (_host, previous, options) => {
        const sessions = [{id: 'spruce:term', host: 'spruce', name: 'worker', tool: 'Claude Code', nativeId: native}];
        const host = {id: 'spruce', status: 'live', sources: {terminals: true, runs: true, inbox: true}};
        const progress = options.progressFor({sessions, host, cursors: {[native]: {}}});
        sessions[0].stage = progress.rows[0]?.stage;
        const value = validateSnapshot({version: 2, epoch: 'fixture', sequence: (previous.sequence ?? -1) + 1,
          sessions, contexts: [], aliases: {}, events: [], host: {...host, progress: {status: progress.status, sessions: progress.rows.length}}}, 'spruce');
        return {snapshot: value, cursor: {sequence: value.sequence}};
      },
      onError: () => assert.fail('The fixture must reach publication'),
      onSnapshot(value) {
        const step = [Math.round((now - start) / 1000), value.host.progress.status, value.sessions[0].stage ?? ''];
        if (!seen.length && step[1] !== 'read') return;
        if (JSON.stringify(seen.at(-1)?.slice(1)) !== JSON.stringify(step.slice(1))) seen.push(step);
        if (now - start >= KEEP + INTERVAL) controller.abort();
      },
      async pause() {
        if (lastReadAt === -Infinity) { await awaitRead(); await new Promise(setImmediate); return; }
        now += 30000;
        if (now - lastReadAt >= INTERVAL) await awaitRead();
        await new Promise(setImmediate);
        if (++scans > 40) controller.abort();
      }
    });
    // the failed readings after the first keep its row; at five minutes after that reading it expires
    assert.deepEqual(seen.map(s => s.slice(1)), [['read', 'implement'], ['kept', 'implement'], ['unavailable', '']]);
    assert.ok(seen[2][0] >= KEEP / 1000 && seen[2][0] <= KEEP / 1000 + 30, JSON.stringify(seen));
    assert.ok(reads > 2);
  } finally { controller.abort(); await rm(directory, {recursive: true}); }
});

test('a kept reading does not give its stage to a terminal that bound a new session, also beside the orphaned old one', {timeout: 60000}, async t => {
  const directory = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-rebind-'))), controller = new AbortController();
  let now = Date.now(), reads = 0, scans = 0, native = 'native', lastReadAt = -Infinity, readDone = null; const seen = [];
  const sources = {initialized: true, refresh: async () => false, inputs: () => ({})};
  const awaitRead = () => new Promise(resolve => { if (controller.signal.aborted) return resolve(); readDone = resolve; controller.signal.addEventListener('abort', resolve, {once: true}); });
  t.signal.addEventListener('abort', () => controller.abort(), {once: true});
  try {
    await runCollector('spruce', {}, {directory, sources, signal: controller.signal, clock: () => now,
      progress: {program: '/fixture/slopmeister', run: async () => { const out = ++reads === 1 ? row('worker') : null; lastReadAt = now; const done = readDone; readDone = null; done?.(); return out; }},
      collect: async (_host, previous, options) => {
        // the replacement is a new terminal, and the old one stays orphaned beside it
        const sessions = [{id: native === 'native' ? 'spruce:term' : 'spruce:new', host: 'spruce', name: 'worker', tool: 'Claude Code', nativeId: native, status: 'connected'},
          ...native === 'native' ? [] : [{id: 'spruce:term', host: 'spruce', name: 'worker', tool: 'Claude Code', nativeId: 'native', status: 'orphaned'}]];
        const host = {id: 'spruce', status: 'live', sources: {terminals: true, runs: true, inbox: true}};
        const progress = options.progressFor({sessions, host, cursors: {native: {}, replacement: {}}});
        sessions[0].stage = progress.rows[0]?.stage;
        const value = validateSnapshot({version: 2, epoch: 'fixture', sequence: (previous.sequence ?? -1) + 1,
          sessions, contexts: [], aliases: {}, events: [], host: {...host, progress: {status: progress.status, sessions: progress.rows.length}}}, 'spruce');
        return {snapshot: value, cursor: {sequence: value.sequence}};
      },
      onError: () => assert.fail('The fixture must reach publication'),
      onSnapshot(value) {
        const step = value.host.progress.status + ':' + (value.sessions[0].stage ?? '');
        if (!seen.length && step !== 'read:implement') return;
        if (seen.at(-1) !== step) seen.push(step);
        // rebind after the first failed reading
        if (step === 'kept:implement') native = 'replacement';
        if (seen.length >= 3 || reads > 4) controller.abort();
      },
      async pause() {
        if (lastReadAt === -Infinity) { await awaitRead(); await new Promise(setImmediate); return; }
        now += 30000;
        if (now - lastReadAt >= INTERVAL) await awaitRead();
        await new Promise(setImmediate);
        if (++scans > 40) controller.abort();
      }
    });
    assert.deepEqual(seen, ['read:implement', 'kept:implement', 'kept:']);
  } finally { controller.abort(); await rm(directory, {recursive: true}); }
});

test('an orphaned terminal fades and leaves every count, and agents with one folder name and tool all count', () => {
  const {W, run, agent} = world();
  const sessions = [session('twin-a', {name: 'twin', status: 'orphaned', state: 'working'}), session('twin-b', {name: 'twin', state: 'working'}), session('twin-c', {name: 'twin', state: 'working'}),
    session('lost', {status: 'orphaned'}), session('lost-2', {name: 'lost', status: 'orphaned'}), session('solo', {state: 'working'}), session('twin-codex', {name: 'twin', tool: 'Codex', state: 'working'})];
  W.apply(state(sessions, [])); run(.05);
  assert.deepEqual(W.agents.filter(a => a.faded).map(a => a.id.slice(7)).sort(), ['lost', 'lost-2', 'twin-a']);
  near(agent('twin-a').tvis, .55); near(agent('twin-c').tvis, 1);
  assert.equal(W.busy(), 4); assert.equal(W.projText(W.projects[0]), '4 sessions, 4 unknown'); assert.equal(W.countText(W.agents), '4 unknown');
  // a faded agent at a permission prompt needs nobody, and a faded worker leaves its manager's team
  W.apply(state([session('twin-b', {name: 'twin', manager: 'boss', managerHost: 'spruce', stage: 'proof', stepStartedAt: START / 1000 - 60, startedAt: START / 1000 - 900}), session('twin-a', {name: 'twin', status: 'orphaned', turn: 'approval', manager: 'boss', managerHost: 'spruce'}),
    session('boss', {role: 'manager'}), session('gone', {status: 'orphaned', manager: 'boss', managerHost: 'spruce'})], [])); run(.05);
  assert.deepEqual([W.needs().length, W.waveText(agent('boss'))], [0, '']);
  // without the feed, the host line and the rows no longer name the old reading
  W.apply(state([session('twin-b', {name: 'twin', stage: 'proof', stepStartedAt: START / 1000 - 60, startedAt: START / 1000 - 900}), session('gone', {status: 'orphaned'})], []));
  run(.05); assert.match(W.metaText(agent('twin-b')), /^proof/); assert.equal(W.hostText(agent('twin-b').machine), 'live · progress read'); W.link = false;
  assert.deepEqual([W.hostText(agent('twin-b').machine), W.metaText(agent('twin-b'))], ['host unknown', 'fixture']); W.link = true;
  // an orphan stays faded while its host's snapshot is stale
  W.apply(state([session('twin-b', {name: 'twin', status: 'stale'}), session('gone', {status: 'stale'})], [])); run(.05);
  assert.deepEqual([agent('gone').faded, agent('twin-b').faded], [true, false]);
});

test('a session that left the snapshot leaves every count at once, while its last actions still fly', () => {
  const {W, run, agent} = world(), pair = [session('one', {state: 'working'}), session('two', {state: 'working'})];
  W.apply(state(pair, [])); run(.05); assert.equal(W.busy(), 2);
  const actions = Array.from({length: 100}, (_, n) => event('act-' + n, 'command', n));
  W.apply(state(pair.slice(1), [...actions, event('bye', 'session end', 200)])); run(.05);
  assert.deepEqual([W.busy(), W.projText(W.projects[0]), W.stats.flights < 100], [1, '1 session, 1 unknown', true]);
  run(5); assert.equal(W.busy(), 1);
  // the session can come back before its last picture
  W.apply(state(pair, [])); run(.05); assert.deepEqual([W.busy(), agent('one').faded], [2, false]);
});

test('a stream that opens before the first sample of a host is no known zero', () => {
  const {W, run} = world(), empty = {...state([], []), hosts: [{id: 'spruce', status: 'unavailable'}]};
  W.apply(empty); run(.05); assert.deepEqual([W.hasState, W.tag()], [false, 'no host has sent yet']);
  W.applyPatch({hosts: [{id: 'spruce', status: 'live'}]}); assert.deepEqual([W.hasState, W.tag()], [true, '1 of 1 hosts · quiet']);
  const old = world().W; old.apply({...empty, sessions: [session('one', {status: 'stale'})]}); assert.equal(old.hasState, true);
});

test('the last chat activity of a bot leaves the host as a time, and no chat text does', async () => {
  const start = Date.parse('2026-11-29T10:00:00Z'); let now = start; const asked = [];
  const chats = {Bobbin: [{id: 'c1', title: 'PRIVATE_CANARY', lastActivityAt: start - 30000, lastAsked: 'PRIVATE_CANARY', lastSaid: 'PRIVATE_CANARY'}, {id: 'c2', lastActivityAt: start - 900000}],
    Emery: [{id: 'c3', lastActivityAt: start - 600000, lastAsked: 'PRIVATE_CANARY'}], Future: [{id: 'c4', lastActivityAt: start + 3600000}]};
  const reader = sourceReader('spruce', {clock: () => now, query: async (_host, source, _runner, _signal, bot) => {
    if (source === 'chats') { asked.push(bot); return {bot: {name: bot}, chats: chats[bot]}; }
    return source === 'terminals' ? {terminals: []} : source === 'runs' ? {runs: []} : source === 'messages' ? {messages: []}
      : {bots: ['Bobbin', 'Emery', 'Future'].map(name => ({name, agent: 'claude'})).concat({name: 'Remote', agent: 'claude', server: 'paired'})};
  }});
  // one bot per visit, at most every five seconds, and never the bot of a paired host
  for (let n = 0; n < 30; n++) { await reader.refresh(); now += 2000; }
  assert.deepEqual(asked.slice(0, 3), ['Bobbin', 'Emery', 'Future']); assert.ok(!asked.includes('Remote') && asked.length <= 12, asked.join());
  const last = now;
  const value = await readHost('spruce', {}, {...reader.inputs(), home: '/nonexistent', botHome: '/nonexistent'});
  assert.deepEqual(value.bots.slice(0, 2).map(b => [b.name, b.activeAt]), [['Bobbin', (start - 30000) / 1000], ['Emery', (start - 600000) / 1000]]);
  // a time in the future reads as the time of the reading
  assert.ok(value.bots[2].activeAt > start / 1000 && value.bots[2].activeAt <= last / 1000);
  const snapshot = validateSnapshot({version: 2, epoch: 'fixture', sequence: 0, sessions: [...value.bots, {id: 'spruce:term', host: 'spruce', name: 'w', activeAt: start / 1000}],
    contexts: [], aliases: {}, events: [], host: {id: 'spruce', status: 'live'}}, 'spruce');
  assert.ok(!JSON.stringify(snapshot).includes('PRIVATE_CANARY')); assert.equal(snapshot.sessions.find(s => s.id === 'spruce:term').activeAt, undefined);
  // a reading older than ten minutes is gone
  now = last + 600000; assert.equal(reader.inputs().botActivity.size, 0);
});

test('a slow or failing chats read is bounded and leaves the other sources reading', async () => {
  assert.deepEqual(commandFor('spruce', 'chats', 'linux', 'Emery')[1], ['bot', 'chats', '--json', '--bot', 'Emery']);
  assert.throws(() => commandFor('spruce', 'chats', 'linux', '--all'), /Unsupported read/); assert.throws(() => commandFor('spruce', 'chats', 'linux'), /Unsupported read/);
  let limits; await query('spruce', 'chats', async (_binary, _args, options) => { limits = [options.timeout, options.maxBuffer]; return {stdout: JSON.stringify({ok: true, result: {chats: []}})}; }, undefined, 'Emery');
  assert.deepEqual(limits, [6000, 256 * 1024]);
  let now = 0, slow = false, lost = 0; const read = [];
  const reader = sourceReader('spruce', {clock: () => now, query: async (_host, source) => { read.push([source, now]);
    // the terminal list must still be in date at the end of its own next read
    if (slow) { now += source === 'chats' ? 3000 : 5700; if (source === 'terminals') await reader.inputs().query('spruce', 'terminals').catch(() => lost++); }
    if (source === 'chats') throw Error('timed out');
    return source === 'terminals' ? {terminals: []} : source === 'runs' ? {runs: []} : source === 'messages' ? {messages: []} : {bots: [{name: 'Emery', agent: 'claude'}]}; }});
  for (let n = 0; n < 40; n++) { await reader.refresh(); now += 1000; }
  const at = name => read.filter(([source]) => source === name).map(([, time]) => time), chats = at('chats');
  assert.ok(chats.length >= 2 && at('messages').length >= 2, read.join());
  // A chat read waits while an inventory source is due, so it never comes 10 s or more after that source's last read.
  for (const name of ['terminals', 'runs', 'bots']) for (const t of chats) assert.ok(t - Math.max(...at(name).filter(time => time <= t)) < 10000, name + ' ' + t);
  // on a loaded host each read takes 5.7 s and a chat read its whole 3 s: the terminal list never expires
  slow = true; for (let n = 0; n < 30; n++) await reader.refresh();
  assert.equal(lost, 0);
  assert.equal(reader.inputs().botActivity.size, 0); assert.ok(reader.initialized);
});
