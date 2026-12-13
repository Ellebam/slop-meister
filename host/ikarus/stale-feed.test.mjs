import test from 'node:test';
import assert from 'node:assert/strict';
import {mkdtemp, rm, realpath, open, readFile} from 'node:fs/promises';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {spawn} from 'node:child_process';
import {setTimeout as delay} from 'node:timers/promises';
import {validateSnapshot} from './snapshot.mjs';
import {LiveState, HOST_AGE} from './live-state.mjs';
import {runCollector} from './collect.mjs';
import {sendSnapshot} from './send.mjs';
import {runChild} from './progress.mjs';
import {liveWorld} from './world.mjs';
// These tests run as the sender called mac, which sends to a test viewer.
Object.assign(process.env, {IKARUS_HOST: 'mac', IKARUS_SEND_TARGET: 'viewer@viewer.example.test', IKARUS_SEND_HOST_KEY_ALIAS: '192.0.2.1'});

function snapshot(host = 'mac', sequence = 0) {
  return {version: 2, epoch: 'fixture-epoch', sequence, sessions: [], contexts: [], aliases: {}, events: [],
    host: {id: host, status: 'live', sources: {terminals: true, runs: true, inbox: true}, sampledAt: new Date().toISOString()}};
}

test('a turn that never ends logs its stage and stops the collector, so its supervisor starts a fresh one', async t => {
  const root = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-stall-')));
  const sources = {initialized: false, refresh: async () => false, inputs: () => ({})};
  const never = () => new Promise(() => {});
  t.mock.timers.enable({apis: ['setTimeout']});
  try {
    // A stalled send is a real child in its own process group, as every reader is. The bound must kill it before the exit.
    let reader;
    const hold = (_, signal) => { const read = runChild('/bin/sleep', ['30'], {timeout: 60000, maxBuffer: 1024, signal});
      reader = read.catch(() => 'cancelled'); queueMicrotask(() => t.mock.timers.tick(50)); return read; };
    for (const [stage, collect, send] of [['collect', () => { queueMicrotask(() => t.mock.timers.tick(50)); return never(); }, async () => {}],
      ['send', async () => ({snapshot: validateSnapshot(snapshot('mac'), 'mac'), cursor: {sequence: 0}}), hold]]) {
      const controller = new AbortController();
      const stalled = await new Promise(resolve => runCollector('mac', {}, {directory: root, sources, signal: controller.signal,
        stall: 50, collect, send, onStall: resolve}));
      assert.equal(stalled, stage);
      if (stage === 'send') assert.equal(await Promise.race([reader, delay(15000, 'running', {ref: false})]), 'cancelled');
      controller.abort();
    }
    // The default kills its own process after one timed line with the stage. A healthy turn rearms the bound and never trips it.
    const kill = t.mock.method(process, 'kill', () => true), lines = [];
    t.mock.method(process.stderr, 'write', line => { lines.push(line); return true; });
    const controller = new AbortController(); let turns = 0;
    await new Promise(resolve => {
      kill.mock.mockImplementation(resolve);
      runCollector('mac', {}, {directory: root, sources, signal: controller.signal, stall: 80, send: async () => {},
        collect: async () => { if (++turns === 6) { queueMicrotask(() => t.mock.timers.tick(80)); return never(); }
          return {snapshot: validateSnapshot(snapshot('mac', turns), 'mac'), cursor: {sequence: turns}}; },
        pause: async () => { t.mock.timers.tick(50); }});
    });
    controller.abort();
    assert.equal(turns, 6); assert.deepEqual(kill.mock.calls.map(call => call.arguments), [[process.pid, 'SIGKILL']]);
    assert.equal(lines.length, 1); assert.match(lines[0], /^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z Snapshot stalled: collect\n$/);
  } finally { t.mock.timers.reset(); await rm(root, {recursive: true}); }
});

test('a stall ends the collector by a kill, also with an exit that never returns', async () => {
  const root = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-hang-')));
  // On the Mac, process.exit waited for good to join libuv's idle worker threads. Blocking the main thread stands in for that.
  const script = `import {runCollector} from ${JSON.stringify(new URL('./collect.mjs', import.meta.url).href)};
    process.exit = () => Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0);
    await runCollector('mac', {}, {directory: process.argv[1], stall: 50, collect: () => new Promise(() => {}),
      sources: {initialized: false, refresh: async () => false, inputs: () => ({})}});`;
  // Launchd writes stderr to a file, which Node writes synchronously.
  const log = join(root, 'ikarus.log'), file = await open(log, 'w');
  const child = spawn(process.execPath, ['--input-type=module', '-e', script, root], {stdio: ['ignore', 'ignore', file.fd]});
  const ended = new Promise(resolve => child.once('exit', (_, signal) => resolve(signal)));
  try {
    // Only an end before this deadline counts. A kill in the cleanup below proves nothing.
    assert.equal(await Promise.race([ended, delay(30000, 'running', {ref: false})]), 'SIGKILL');
    assert.match(await readFile(log, 'utf8'), /^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z Snapshot stalled: collect\n$/);
  } finally { child.kill('SIGKILL'); await ended; await file.close(); await rm(root, {recursive: true}); }
});

test('a send failure logs ssh exit status or a kill as a fixed word, never what ssh wrote', async t => {
  const root = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-send-'))), controller = new AbortController(), lines = [];
  t.mock.method(process.stderr, 'write', line => { lines.push(line); return true; });
  const sources = {initialized: false, refresh: async () => false, inputs: () => ({})};
  // The real child runner stands in for ssh: its own exit status, an exit after a refusal, a hold past the send bound,
  // a clean exit after too much output, and a program that cannot start (null).
  const ends = ['echo PRIVATE_CANARY >&2; exit 255', 'echo PRIVATE_CANARY >&2; exit 1', 'exec sleep 60', 'head -c 20000 /dev/zero; exit 0', null];
  let attempt = 0;
  try {
    await runCollector('mac', {}, {directory: root, sources, signal: controller.signal, clock: () => attempt * 60000,
      collect: async () => ({snapshot: validateSnapshot(snapshot('mac'), 'mac'), cursor: {sequence: 1}}),
      send: value => sendSnapshot(value, controller.signal, (_, __, options) =>
        runChild(ends[attempt] === null ? join(root, 'missing') : '/bin/sh', ['-c', `cat >/dev/null; ${ends[attempt]}`], {...options, timeout: attempt === 2 ? 300 : 10000})),
      pause: async () => { if (++attempt === ends.length) controller.abort(); }});
    assert.deepEqual(lines.map(line => line.slice(25)), ['Snapshot failed: send (exit 255)\n',
      'Snapshot failed: send (exit 1)\n', 'Snapshot failed: send (killed)\n', 'Snapshot failed: send (killed)\n', 'Snapshot failed: send (local)\n']);
    assert.ok(!lines.join('').includes('PRIVATE_CANARY'));
    // ssh can exit 0 before the output-limit kill lands. The send still failed, so no exit status is named.
    await assert.rejects(sendSnapshot(validateSnapshot(snapshot('mac'), 'mac'), undefined, async () => { throw Object.assign(Error(), {exitCode: 0}); }),
      {sendCause: 'killed'});
  } finally { controller.abort(); await rm(root, {recursive: true}); }
});

test('a send whose spawn fails without a close logs local at once and the collector lives on', async () => {
  // A full descriptor table makes the real ssh spawn fail without pipes, and a missing program fails with them. The Mac then sends no close, so this run drops every close.
  const url = name => JSON.stringify(new URL(name, import.meta.url).href);
  const script = `import {ChildProcess} from 'node:child_process'; import {openSync, closeSync} from 'node:fs';
    const emit = ChildProcess.prototype.emit;
    ChildProcess.prototype.emit = function (name, ...rest) { return name === 'close' ? false : emit.call(this, name, ...rest); };
    const {runChild} = await import(${url('./progress.mjs')}), {runCollector} = await import(${url('./collect.mjs')});
    const {validateSnapshot} = await import(${url('./snapshot.mjs')}), held = [];
    const missing = await runChild('/nonexistent/ssh', ['-V'], {input: 'x', timeout: 60000, maxBuffer: 1024}).catch(error => error);
    try { for (;;) held.push(openSync('/dev/null', 'r')); } catch {}
    const failure = await runChild('/usr/bin/ssh', ['-V'], {input: 'x', timeout: 60000, maxBuffer: 1024}).catch(error => error);
    const controller = new AbortController(), value = ${JSON.stringify(snapshot('mac'))};
    await runCollector('mac', {}, {directory: '/nonexistent', signal: controller.signal, sources: {initialized: false, refresh: async () => false, inputs: () => ({})},
      collect: async () => ({snapshot: validateSnapshot(value, 'mac'), cursor: {sequence: 1}}), pause: async () => controller.abort()});
    for (const fd of held) closeSync(fd);
    process.stdout.write(JSON.stringify([failure, missing].map(({message, exitCode}) => ({message, exitCode}))));`;
  const child = spawn('/bin/sh', ['-c', 'ulimit -n 64; exec "$0" --input-type=module -e "$1"', process.execPath, script]);
  const out = [], err = []; child.stdout.on('data', part => out.push(part)); child.stderr.on('data', part => err.push(part));
  const ended = new Promise(resolve => child.on('close', resolve));
  try {
    assert.equal(await Promise.race([ended, delay(30000, 'running', {ref: false})]), 0, Buffer.concat(err).toString());
    for (const result of JSON.parse(Buffer.concat(out).toString())) { assert.equal(result.message, 'Source process did not start'); assert.ok(result.exitCode < 0); }
    assert.match(Buffer.concat(err).toString(), /^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z Snapshot failed: send \(local\)\n$/);
  } finally { child.kill('SIGKILL'); await ended; }
  // A spawn that throws at once, here for a NUL byte, did not start either.
  await assert.rejects(runChild('/bin/true', ['a\0b'], {timeout: 1000, maxBuffer: 1024}), {message: 'Source process did not start', exitCode: -1});
});

test('a host silent past the host age keeps its last agents, contexts and aliases marked stale, keeps stale through a delayed replay, and reconciles on fresh data', () => {
  const live = new LiveState({host: 'spruce', senders: ['mac'], labels: {mac: 'Mac'}}), now = Date.now(), mac = () => live.value().hosts.find(host => host.id === 'mac');
  const input = (sequence, receivedAt, sampledAt = receivedAt, sessions = [{id: 'mac:term', host: 'mac', name: 'worker', tool: 'Claude Code', status: 'connected'}]) => {
    const value = snapshot('mac', sequence); value.host.sampledAt = new Date(sampledAt).toISOString(); value.sessions = sessions;
    value.contexts = [{id: 'mac:vault', kind: 'vault', name: 'Mac vault', agents: []}]; value.aliases = {'mac:run:one': 'mac:term'};
    return {...validateSnapshot(value, 'mac'), receivedAt};
  };
  const shown = () => [live.value().sessions.map(session => session.status), live.value().contexts.length, Object.keys(live.value().aliases).length, mac().status, Boolean(mac().staleSince)];
  live.apply(input(0, now), now); assert.deepEqual(shown(), [['connected'], 1, 1, 'live', false]);
  live.apply(input(0, now), now + HOST_AGE); assert.deepEqual(shown(), [['stale'], 1, 1, 'unavailable', true]);
  const outageAt = mac().staleSince;
  // Past HOST_AGE (5 min), last known agents, contexts and aliases stay visible and marked stale instead of vanishing.
  live.apply(input(0, now), now + HOST_AGE + 1); assert.deepEqual(shown(), [['stale'], 1, 1, 'unavailable', true]);
  assert.equal(mac().staleSince, outageAt);
  // A delayed higher-sequence replay sampled before the outage start keeps the original staleSince timestamp.
  const delayedAt = now + HOST_AGE + 68000;
  live.apply(input(1, delayedAt, now - 60000), delayedAt); assert.deepEqual(shown(), [['stale'], 1, 1, 'unavailable', true]);
  assert.equal(mac().staleSince, outageAt);
  // A delayed lower-sequence stale replay from the same epoch with an empty inventory must not wipe retained workers.
  live.apply(input(0, delayedAt + 500, delayedAt - 90000, []), delayedAt + 500);
  assert.deepEqual(shown(), [['stale'], 1, 1, 'unavailable', true]);
  assert.equal(mac().staleSince, outageAt);
  // A fresh snapshot reconciles live state and clears stale markers without a reload.
  live.apply(input(2, delayedAt + 2000), delayedAt + 2000); assert.deepEqual(shown(), [['connected'], 1, 1, 'live', false]);
  assert.equal(mac().staleSince, undefined);
  // An unreadable snapshot file marks stale without deleting sessions, and repeated missing calls stop bumping version once expired.
  live.missing('mac', delayedAt + 3000); assert.deepEqual(shown(), [['stale'], 1, 1, 'unavailable', true]);
  live.missing('mac', delayedAt + HOST_AGE + 3000); assert.deepEqual(shown(), [['stale'], 1, 1, 'unavailable', true]);
  const before = live.version; live.missing('mac', delayedAt + 2 * HOST_AGE); assert.equal(live.version, before);
  // A batch resent after a successful send arrives fresh on disk but keeps its old sample, so it stays stale.
  const later = delayedAt + 2 * HOST_AGE;
  live.apply(input(3, later), later); assert.deepEqual(shown(), [['connected'], 1, 1, 'live', false]);
  live.apply(input(3, later + HOST_AGE + 1, later), later + HOST_AGE + 1); assert.deepEqual(shown(), [['stale'], 1, 1, 'unavailable', true]);
});

test('a Mac outage keeps agents and bots visible in their last animated state marked stale, preserves active duplicates, and reconciles on return', () => {
  let now = Date.parse('2026-11-06T12:00:00Z');
  const W = liveWorld({seed: 3}, () => now); W.link = true;
  const step = s => { for (let i = 0; i < s * 20; i++) { now += 50; W.step(.05); } };
  const bot = {id: 'mac:bot:Arlo', host: 'mac', name: 'Arlo', tool: 'Claude Code', role: 'bot', status: 'connected', plot: 'bots', activeAt: Math.floor(now / 1000) - 5};
  const worker = {id: 'mac:w1', host: 'mac', name: 'w1', tool: 'Claude Code', role: 'worker', status: 'connected', plot: 'hollow', turn: 'open', manager: 'Arlo', managerHost: 'mac'};
  const workEv = {id: 'mac:e1', host: 'mac', sender: 'mac:w1', receiver: 'mac', kind: 'command', status: 'completed', time: new Date(now - 1000).toISOString()};
  W.apply({sessions: [bot, worker], contexts: [], events: [workEv], aliases: {}, hosts: [{id: 'mac', status: 'live'}, {id: 'spruce', status: 'live'}]});
  step(.2);
  assert.equal(W.agents.find(a => a.id === 'mac:w1').state, 'work');
  assert.equal(W.agents.find(a => a.id === 'mac:bot:Arlo').state, 'work');
  const stoppedAt = new Date(now).toISOString();
  now += 600000;
  W.apply({sessions: [{...bot, status: 'stale'}, {...worker, status: 'stale'}], contexts: [], events: [], aliases: {},
    hosts: [{id: 'mac', status: 'unavailable', staleSince: stoppedAt}, {id: 'spruce', status: 'live'}]});
  step(.2);
  const staleW = W.agents.find(a => a.id === 'mac:w1'), staleBot = W.agents.find(a => a.id === 'mac:bot:Arlo');
  assert.equal(staleW.state, 'work'); assert.equal(W.stateWord(staleW), 'stale · working');
  assert.equal(staleBot.state, 'work'); assert.equal(W.stateWord(staleBot), 'stale · working');
  const W2 = liveWorld({seed: 3}, () => now); W2.link = true;
  W2.apply({sessions: [{...bot, status: 'stale'}, {...worker, status: 'stale'}], contexts: [], events: [], aliases: {},
    hosts: [{id: 'mac', status: 'unavailable', staleSince: stoppedAt}, {id: 'spruce', status: 'live'}]});
  W2.step(.05);
  assert.equal(W2.agents.find(a => a.id === 'mac:bot:Arlo').state, 'work');
  assert.equal(W2.agents.find(a => a.id === 'mac:w1').state, 'think');
  W.apply({sessions: [{...bot, status: 'connected', activeAt: Math.floor(now / 1000) - 5}, {...worker, status: 'connected', turn: 'ended'},
    {id: 'mac:w2', host: 'mac', name: 'w2', tool: 'Codex', role: 'worker', status: 'connected', plot: 'hollow', turn: 'open'}],
    contexts: [], events: [], aliases: {}, hosts: [{id: 'mac', status: 'live'}, {id: 'spruce', status: 'live'}]});
  step(.2);
  assert.equal(W.agents.find(a => a.id === 'mac:w1').state, 'idle');
  assert.equal(W.stateWord(W.agents.find(a => a.id === 'mac:w1')), 'turn ended');
  assert.ok(W.agents.find(a => a.id === 'mac:w2'));
  const dupOld = {id: 'mac:dup-old', host: 'mac', name: 'dup', tool: 'Claude Code', role: 'worker', status: 'disconnected', plot: 'hollow'};
  const dupCur = {id: 'mac:dup-cur', host: 'mac', name: 'dup', tool: 'Claude Code', role: 'worker', status: 'connected', plot: 'hollow', turn: 'open'};
  W.apply({sessions: [dupOld, dupCur], contexts: [], events: [], aliases: {}, hosts: [{id: 'mac', status: 'live'}, {id: 'spruce', status: 'live'}]});
  step(.1);
  assert.equal(W.agents.find(a => a.id === 'mac:dup-cur').faded, false);
  assert.equal(W.agents.find(a => a.id === 'mac:dup-old').faded, true);
  now += 600000;
  W.apply({sessions: [{...dupOld, status: 'stale'}, {...dupCur, status: 'stale'}], contexts: [], events: [], aliases: {},
    hosts: [{id: 'mac', status: 'unavailable', staleSince: new Date(now - 600000).toISOString()}, {id: 'spruce', status: 'live'}]});
  step(.1);
  assert.equal(W.agents.find(a => a.id === 'mac:dup-cur').faded, false);
  assert.equal(W.agents.find(a => a.id === 'mac:dup-cur').state, 'think');
  assert.equal(W.agents.find(a => a.id === 'mac:dup-old').faded, true);
});
