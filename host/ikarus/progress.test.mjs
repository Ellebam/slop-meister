import test from 'node:test';
import assert from 'node:assert/strict';
import {mkdtemp, writeFile, readFile, rm, realpath} from 'node:fs/promises';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {setTimeout as delay} from 'node:timers/promises';
import {readProgress, parseProgress, parseFinished, finishedFor, INTERVAL, OUTPUT_LIMIT, ROW_LIMIT, DEADLINE} from './progress.mjs';
import {runCollector} from './collect.mjs';
import {validateSnapshot} from './snapshot.mjs';

const row = (name, extra = {}) => JSON.stringify({name, tool: 'claude', state: 'known', stage: 'implement', step_started_at: 1794000000,
  expected_finish_at: 1794003600, extra_rounds: 0, started_at: 1793990000, estimate_sessions: 6, step_usual_seconds: 1800, step_usual_sessions: 6, manager: null, manager_host: null, session: 'PRIVATE_CANARY', plot: 'PRIVATE_CANARY', ...extra});
const alive = pid => { try { process.kill(pid, 0); return true; } catch { return false; } };

test('session starts and ends retain other stages, while a rebound identity alone becomes unknown', {timeout: 3000}, async t => {
  const directory = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-binding-'))), controller = new AbortController();
  const sources = {initialized: true, refresh: async () => false, inputs: () => ({})};
  let now = Date.now(), phase = 0, scans = 0, reads = 0; const seen = [];
  t.signal.addEventListener('abort', () => controller.abort(), {once: true});
  try {
    await runCollector('spruce', {}, {directory, sources, signal: controller.signal, clock: () => now,
      progress: {program: '/test/slopmeister', run: async () => { reads++; return ['alpha', 'beta', 'gamma', null].map(name => row(name)).join('\n'); }},
      collect: async (_host, previous, options) => {
        const names = phase === 1 ? ['alpha', 'beta', 'gamma'] : ['alpha', 'beta'];
        const sessions = names.map(name => ({id: 'spruce:' + name, host: 'spruce', name, workspace: '/test/' + name,
          tool: 'Claude Code', nativeId: name === 'alpha' && phase === 3 ? 'replacement' : name}));
        const host = {id: 'spruce', status: 'live', sources: {terminals: true, runs: true, inbox: true}};
        const progress = options.progressFor({sessions, host, cursors: Object.fromEntries(sessions.map(s => [s.nativeId, {}]))});
        for (const session of sessions) session.stage = progress.rows.find(r => r.name === session.name)?.stage;
        return {snapshot: validateSnapshot({version: 2, epoch: 'test', sequence: (previous.sequence ?? -1) + 1,
          sessions, contexts: [], aliases: {}, events: [], host: {...host, progress: {status: progress.status, sessions: progress.rows.length}}}, 'spruce'), cursor: {}};
      },
      onError: () => assert.fail('Collection must succeed'),
      onSnapshot(value) {
        if (!phase && value.sessions[0].stage !== 'implement') return;
        seen.push([value.host.progress.status, ...value.sessions.map(s => s.stage)]);
        if (phase++ === 3) controller.abort();
      },
      async pause() { now += 2000; await new Promise(resolve => setTimeout(resolve, 10)); if (++scans > 100) controller.abort(); }
    });
    assert.equal(phase, 4); assert.equal(reads, 1);
    assert.deepEqual(seen, [['read', 'implement', 'implement'], ['read', 'implement', 'implement', ''],
      ['read', 'implement', 'implement'], ['read', '', 'implement']]);
  } finally { controller.abort(); await rm(directory, {recursive: true}); }
});

test('the continuous collector expires a valid stage while another reading has not completed', {timeout: 3000}, async t => {
  const directory = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-expiry-'))), controller = new AbortController();
  let now = Date.now(), known = false, expired = false, scans = 0, reads = 0;
  const sources = {initialized: true, refresh: async () => false, inputs: () => ({})};
  t.signal.addEventListener('abort', () => controller.abort(), {once: true});
  try {
    await runCollector('spruce', {}, {directory, sources, signal: controller.signal, clock: () => now,
      progress: {program: '/fixture/slopmeister', run: async () => {
        if (++reads === 1) return row('worker');
        return new Promise(resolve => controller.signal.addEventListener('abort', () => resolve(null), {once: true}));
      }},
      collect: async (_host, previous, options) => {
        const sessions = [{id: 'spruce:term', host: 'spruce', name: 'worker', tool: 'Claude Code', nativeId: 'native'}];
        const host = {id: 'spruce', status: 'live', sources: {terminals: true, runs: true, inbox: true}};
        const progress = options.progressFor({sessions, host, cursors: {native: {}}});
        sessions[0].stage = progress.rows[0]?.stage;
        const value = validateSnapshot({version: 2, epoch: 'fixture', sequence: (previous.sequence ?? -1) + 1,
          sessions, contexts: [], aliases: {}, events: [], host: {...host, progress: {status: progress.status, sessions: progress.rows.length}}}, 'spruce');
        return {snapshot: value, cursor: {sequence: value.sequence}};
      },
      onError: () => assert.fail('The fixture must reach publication'),
      onSnapshot(value) {
        if (value.sessions[0].stage === 'implement') known = true;
        else if (known) { expired = true; assert.equal(value.host.progress.sessions, 0); controller.abort(); }
      },
      async pause() { now += known ? 72000 : 2000; await new Promise(resolve => setTimeout(resolve, 10)); if (++scans > 100) controller.abort(); }
    });
    assert.equal(known, true); assert.equal(expired, true);
  } finally { controller.abort(); await rm(directory, {recursive: true}); }
});

async function program(root, body) {
  const path = join(root, 'timing-' + Math.random().toString(36).slice(2));
  await writeFile(path, '#!/bin/sh\n' + body + '\n', {mode: 0o700});
  return path;
}

test('a reading gives checked rows, serves one minute and never passes on a field it does not know', async () => {
  const root = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-progress-')));
  try {
    const lines = [row('worker-1', {manager: 'lead', manager_host: 'mac'}), row('worker-2', {stage: 'invented', expected_finish_at: 'soon', extra_rounds: -1, started_at: 1e11 + 1, estimate_sessions: 10001, step_usual_seconds: -5, step_usual_sessions: 10001, manager: '../x', manager_host: '../elsewhere'}),
      row('twin'), row('twin', {stage: 'ship'}), row('twin', {tool: 'codex', state: 'unknown', stage: null}), row(null, {tool: 'codex', stage: 'plan-review'})];
    const good = await program(root, `[ "$1" = spine-timing ] && [ "$2" = --live ] || exit 2\ncat <<'EOF'\n${lines.join('\n')}\nEOF`);
    const first = await readProgress(null, {program: good, now: 1000});
    assert.equal(first.status, 'read');
    assert.deepEqual(first.rows, [
      {name: 'worker-1', tool: 'claude', state: 'known', stage: 'implement', stepStartedAt: 1794000000, expectedFinishAt: 1794003600, extraRounds: 0, startedAt: 1793990000, estimateSessions: 6, stepUsualSeconds: 1800, stepUsualSessions: 6, manager: 'lead', managerHost: 'mac'},
      {name: 'worker-2', tool: 'claude', state: 'unknown', stage: null, stepStartedAt: 1794000000, expectedFinishAt: null, extraRounds: null, startedAt: null, estimateSessions: null, stepUsualSeconds: null, stepUsualSessions: null, manager: null, managerHost: null},
      {name: 'twin', tool: 'codex', state: 'unknown', stage: null, stepStartedAt: 1794000000, expectedFinishAt: 1794003600, extraRounds: 0, startedAt: 1793990000, estimateSessions: 6, stepUsualSeconds: 1800, stepUsualSessions: 6, manager: null, managerHost: null}]);
    assert.ok(!JSON.stringify(first).includes('PRIVATE_CANARY'));
    const never = () => assert.fail('A cached reading must not run the program');
    assert.equal(await readProgress(first, {program: good, now: 1000 + INTERVAL - 1, run: never}), first);
    assert.equal((await readProgress(first, {program: good, now: 1000 + INTERVAL})).at, 1000 + INTERVAL);
    assert.deepEqual(await readProgress(first, {program: 'slopmeister', now: 2000, run: never}), {at: 2000, status: 'off', rows: []});
    assert.deepEqual(await readProgress(null, {program: good, now: 2000, elapsed: DEADLINE - 500, run: never}), {at: 0, status: 'unavailable', rows: []});
    // A reading that takes 16 s on a loaded host still counts.
    const limits = []; await readProgress(null, {program: good, now: 3000, run: async (_program, limit) => { limits.push(limit); return null; }});
    assert.ok(limits[0] >= 16000, String(limits));
  } finally { await rm(root, {recursive: true}); }
});

test('one bad row is left out and the good rows still read, so a session keeps its bar', async () => {
  const root = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-progress-')));
  try {
    const mixed = await program(root, `printf '%s\\n' '${row('worker-1')}' 'PRIVATE_CANARY' '${row('../../etc/passwd')}' '${row('worker-2', {tool: 'other'})}' 'null' '${row('worker-1', {stage: 7})}'`);
    const reading = await readProgress(null, {program: mixed, now: 5000});
    assert.equal(reading.status, 'read');
    assert.deepEqual(reading.rows.map(r => [r.name, r.stage]), [['worker-1', 'implement']]);
    assert.ok(!JSON.stringify(reading).includes('PRIVATE_CANARY') && !JSON.stringify(reading).includes('passwd'));
    // a row whose stage is not text is malformed, so it cannot make a good row of the same name ambiguous, and alone it cannot read
    assert.equal((await readProgress(null, {program: await program(root, `printf '%s\\n' '${row('worker-1', {stage: 7})}'`), now: 5000})).status, 'unavailable');
    // a host without tasks still reads, a withheld name is a valid row
    assert.deepEqual(await readProgress(null, {program: await program(root, 'true'), now: 5000}), {at: 5000, status: 'read', rows: []});
    assert.deepEqual(await readProgress(null, {program: await program(root, `printf '%s\\n' '${row(null)}'`), now: 5000}), {at: 5000, status: 'read', rows: []});
  } finally { await rm(root, {recursive: true}); }
});

test('hostile, failing, oversize and missing output reads unavailable, never a guess', async () => {
  const root = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-progress-')));
  try {
    const cases = {
      'only lines that are not JSON': `printf '%s\\n' 'PRIVATE_CANARY' '{'`,
      'a name with a path': `printf '%s\\n' '${row('../../etc/passwd')}'`,
      'an unknown tool': `printf '%s\\n' '${row('worker-1', {tool: 'other'})}'`,
      'an unnamed row with an unknown tool': `printf '%s\\n' '${row(null, {tool: 'other'})}'`,
      'a missing name': `printf '%s\\n' '${row('worker-1', {name: undefined})}'`,
      'a row that is no object': `echo null`,
      'a failed program': `printf '%s\\n' '${row('worker-1')}'; exit 3`,
      'too many rows': `i=0; while [ $i -le ${ROW_LIMIT} ]; do printf '{"name":"w%s","tool":"codex"}\\n' $i; i=$((i+1)); done`,
      'too much output': `i=0; while [ $i -lt 150 ]; do printf '{"name":"w%s","tool":"codex","pad":"%02000d"}\\n' $i 0; i=$((i+1)); done`};
    assert.ok(150 * 2000 > OUTPUT_LIMIT && 150 < ROW_LIMIT);
    for (const [title, body] of Object.entries(cases))
      assert.deepEqual(await readProgress(null, {program: await program(root, body), now: 5000}), {at: 5000, status: 'unavailable', rows: []}, title);
    assert.deepEqual(await readProgress(null, {program: join(root, 'absent'), now: 5000}), {at: 5000, status: 'unavailable', rows: []});
    const full = await program(root, `i=0; while [ $i -lt ${ROW_LIMIT} ]; do printf '{"name":"w%s","tool":"codex"}\\n' $i; i=$((i+1)); done`);
    assert.equal((await readProgress(null, {program: full, now: 5000})).rows.length, ROW_LIMIT);
    assert.deepEqual(parseProgress(''), []);
  } finally { await rm(root, {recursive: true}); }
});

test('zero earlier sessions is a count, and a count outside its bound reads unknown', () => {
  const count = value => parseProgress(row('worker', {estimate_sessions: value}))[0].estimateSessions;
  assert.equal(count(0), 0); assert.equal(count(10000), 10000);
  for (const bad of [-1, 1.5, '6', 10001, null]) assert.equal(count(bad), null, String(bad));
});

test('a slow reading is killed with its helpers at the limit and is reaped before the call returns', async () => {
  const root = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-progress-')));
  try {
    const pids = join(root, 'pids');
    const slow = await program(root, `sleep 30 &\necho $$ $! > '${pids}'\nsleep 30`);
    const started = Date.now(), result = await readProgress(null, {program: slow, now: 5000, elapsed: DEADLINE - 1500});
    assert.deepEqual(result, {at: 5000, status: 'unavailable', rows: []});
    assert.ok(Date.now() - started < 5000);
    const [parent, helper] = (await readFile(pids, 'utf8')).trim().split(' ').map(Number);
    assert.ok(parent > 1 && helper > 1); assert.equal(alive(parent), false);
    for (let wait = 0; wait < 20 && alive(helper); wait++) await new Promise(resolve => setTimeout(resolve, 50));
    assert.equal(alive(helper), false);
  } finally { await rm(root, {recursive: true}); }
});

test('a killed reading whose output a process outside its group keeps open ends after the grace', async () => {
  const root = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-progress-'))), pids = join(root, 'pids'), helper = join(root, 'holder.py');
  const holders = async () => (await readFile(pids, 'utf8').catch(() => '')).split('\n').filter(Boolean).map(Number);
  try {
    // The holder starts its own session, so the group kill misses it, and it keeps the reading's output pipe open.
    // It records its PID only after it left the group. Python starts fast enough to escape well within the 3 s limit on a loaded host.
    await writeFile(helper, `import os, sys
if os.fork(): sys.exit(0)
os.setsid()
with open(sys.argv[1], 'a') as pids: pids.write(f'{os.getpid()}\\n')
os.execvp('sleep', ['sleep', '30'])
`);
    const held = await program(root, `python3 -I '${helper}' '${pids}'\nsleep 30`);
    for (const kill of ['timeout', 'abort']) {
      const controller = new AbortController(), guard = new AbortController(), started = Date.now(), before = (await holders()).length;
      const reading = readProgress(null, kill === 'timeout' ? {program: held, now: 5000, elapsed: DEADLINE - 3000} : {program: held, now: 5000, signal: controller.signal});
      for (let wait = 0; wait < 100 && (await holders()).length === before; wait++) await delay(50);
      controller.abort();
      const result = await Promise.race([reading, delay(6000, 'still waiting', {signal: guard.signal})]);
      guard.abort();
      assert.deepEqual(result, {at: 5000, status: 'unavailable', rows: []}, kill);
      assert.ok(Date.now() - started < 6000, kill);
      const holder = (await holders())[before];
      assert.ok(holder > 1 && alive(holder), kill + ' holder must outlive the group kill');
    }
  } finally {
    for (const pid of await holders()) try { process.kill(pid, 'SIGKILL'); } catch { /* Already gone. */ }
    await rm(root, {recursive: true});
  }
});

test('identical duplicate progress rows collapse to one, agy rows are accepted, and orphaned terminals do not block private finished history', () => {
  const same = row('worker-same', {stage: 'accept', plot: 'slopmeister'});
  const parsed = parseProgress([same, same, row('worker-diff', {step_usual_seconds: 60}), row('worker-diff', {step_usual_seconds: 120}),
    row('worker-agy', {tool: 'agy', stage: 'implement', plot: 'hollow'})].join('\n'));
  assert.deepEqual(parsed.map(r => [r.tool, r.name, r.stage]), [['claude', 'worker-same', 'accept'], ['agy', 'worker-agy', 'implement']]);
  const now = 1794005000000;
  const hist = JSON.stringify({name: 'private session', tool: 'agy', session: 's1', repo: 'hollow', start: 1794000000, end: 1794004000,
    stages: {implement: {model: 120}}, entered: {finalize: 1794003900}});
  const reading = {at: now - 1000, status: 'read', tasks: parseFinished(hist, now)};
  assert.equal(reading.tasks.length, 1);
  assert.equal(finishedFor(reading, {inventoryComplete: true, sessions: [{status: 'connected', nativeId: 'n1', tool: 'Antigravity', name: 'w1'},
    {status: 'orphaned', tool: 'Claude Code', name: 'unidentified terminal'}]}, now).status, 'read');
  assert.equal(finishedFor(reading, {inventoryComplete: true, sessions: [{status: 'connected', tool: 'Claude Code', name: 'missing-id'}]}, now).status, 'unavailable');
});
