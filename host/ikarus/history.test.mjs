import test from 'node:test';
import assert from 'node:assert/strict';
import {mkdtemp, writeFile, rm, realpath} from 'node:fs/promises';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {readFinished, parseFinished, finishedFor, ROW_LIMIT, HISTORY_INTERVAL, HISTORY_AGE, HISTORY_OUTPUT_LIMIT, RUN_LIMIT, DEADLINE} from './progress.mjs';
import {runCollector} from './collect.mjs';
import {validateSnapshot} from './snapshot.mjs';
import {liveWorld} from './world.mjs';

const row = name => JSON.stringify({name, tool: 'claude', state: 'known', stage: 'implement', step_started_at: 1794000000,
  expected_finish_at: 1794003600, extra_rounds: 0, started_at: 1793990000, estimate_sessions: 6, manager: null, manager_host: null});
async function program(root, body) {
  const path = join(root, 'history-' + Math.random().toString(36).slice(2));
  await writeFile(path, '#!/bin/sh\n' + body + '\n', {mode: 0o700});
  return path;
}

// A history row as Slopmeister prints it. The fields beyond the published ones never leave the host.
const NOW = 1795300000000, END = NOW / 1000 - 600;
const record = (name, extra = {}) => JSON.stringify({host: 'Mac', tool: 'claude', model: 'PRIVATE_CANARY', session: 'native-' + name, name, repo: 'fixture', resumed: false,
  start: END - 3600, end: END, stages: {implement: {model: 600, tool: 300, gate: 60, wait_process: 30, approval: 10, operator: 5000}}, entered: {implement: END - 3600, finalize: END - 60},
  tokens: {input: 1}, cost_usd: 1, ...extra});

test('history fragments of one task join by tool and name, and only a harvest that ended in the last day counts its working time', () => {
  const tasks = parseFinished([
    record('joined', {session: 'native-first', start: END - 9000, end: END - 5400, entered: {implement: END - 9000}}),
    record('joined', {session: 'native-second', resumed: true}),
    record('joined', {tool: 'codex', session: 'native-codex'}),
    record('running', {entered: {implement: END - 3600}}),
    record('old', {start: END - 172000, end: NOW / 1000 - 26 * 3600 - 1}),
    // A 25-hour day at a clock change still holds a harvest from its first hour.
    record('long-day', {start: NOW / 1000 - 26 * 3600, end: NOW / 1000 - 25 * 3600}),
    record('bare', {repo: ''}),
    record('mixed', {session: 'native-mixed-1'}), record('mixed', {session: 'native-mixed-2', repo: 'other'})].join('\n'), NOW);
  assert.deepEqual(tasks.map(t => [t.name, t.tool, t.project, t.start, t.end, t.seconds, t.earlier, t.sessions]), [
    ['long-day', 'claude', 'fixture', NOW / 1000 - 26 * 3600, NOW / 1000 - 25 * 3600, 1000, false, ['native-long-day']],
    ['joined', 'claude', 'fixture', END - 9000, END, 2000, false, ['native-first', 'native-second']],
    ['joined', 'codex', 'fixture', END - 3600, END, 1000, false, ['native-codex']],
    ['bare', 'claude', '', END - 3600, END, 1000, false, ['native-bare']],
    ['mixed', 'claude', null, END - 3600, END, 2000, false, ['native-mixed-1', 'native-mixed-2']]]);
  // The earliest fragment in the window resumed an earlier one, so the task started before it.
  assert.equal(parseFinished([record('late', {resumed: true}), record('late', {session: 'native-later', start: END - 60})].join('\n'), NOW)[0].earlier, true);
  assert.ok(!JSON.stringify(tasks).includes('PRIVATE_CANARY'));
});

test('a name or repository Slopmeister withheld reads private, and each private fragment is its own task', () => {
  const tasks = parseFinished([record(null, {session: 'native-a', repo: null}), record(null, {session: 'native-b', repo: null, resumed: true}),
    record('bad name; rm', {session: 'native-c', repo: '../fixture'})].join('\n'), NOW);
  assert.deepEqual(tasks.map(t => [t.name, t.project, t.earlier, t.sessions]), [[null, null, false, ['native-a']], [null, null, true, ['native-b']], [null, null, false, ['native-c']]]);
});

test('a malformed history row or more rows than the bound invalidate the whole reading', () => {
  for (const hostile of ['{', '[]', record('x', {tool: 'gpt'}), record('x', {session: 'a b'}), record('x', {start: -1}), record('x', {end: END - 7200}),
    record('x', {stages: {implement: {model: -1}}}), record('x', {stages: {implement: {model: 1.5}}}), record('x', {stages: []}), record('x', {entered: null}),
    record('x', {tool: 'constructor', entered: {}}), record('x', {entered: {finalize: 'today'}})])
    assert.throws(() => parseFinished(record('fine') + '\n' + hostile, NOW), /history|JSON|Unexpected|Expected/i, hostile);
  assert.equal(parseFinished(Array.from({length: ROW_LIMIT}, (_, n) => record('task-' + n)).join('\n'), NOW).length, ROW_LIMIT);
  assert.throws(() => parseFinished(Array.from({length: ROW_LIMIT + 1}, (_, n) => record('task-' + n)).join('\n'), NOW), /History row limit/);
});

test('the history reading asks for two days, serves five minutes, and a failed or oversize read is unavailable, never empty', async () => {
  const root = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-history-')));
  try {
    assert.deepEqual(await readFinished(null, {program: 'relative/slopmeister', now: NOW}), {at: NOW, status: 'off', tasks: []});
    const asked = [];
    const first = await readFinished(null, {program: '/fixture/slopmeister', now: NOW, history: async (_program, limit, _signal, since) => { asked.push([limit, since]); return record('done'); }});
    assert.deepEqual(asked, [[RUN_LIMIT, new Date(NOW - 48 * 3600 * 1000).toISOString()]]);
    assert.deepEqual([first.status, first.tasks.map(t => t.name)], ['read', ['done']]);
    assert.equal(await readFinished(first, {program: '/fixture/slopmeister', now: NOW + HISTORY_INTERVAL - 1, history: () => assert.fail('The reading is fresh')}), first);
    for (const output of [null, record('x', {tool: 'gpt'}), Array.from({length: ROW_LIMIT + 1}, () => record('x')).join('\n')])
      assert.deepEqual(await readFinished(first, {program: '/fixture/slopmeister', now: NOW + HISTORY_INTERVAL, history: async () => output}), {at: NOW + HISTORY_INTERVAL, status: 'unavailable', tasks: []});
    // The real child: it gets the fixed arguments, and an output above the bound or a failed exit reads unavailable.
    const echo = await program(root, `[ "$1" = spine-timing ] && [ "$2" = --since ] && [ "$3" = "${new Date(NOW - 48 * 3600 * 1000).toISOString()}" ] && [ $# -eq 3 ] || exit 2\nprintf '%s\\n' '${record('child')}'`);
    assert.deepEqual((await readFinished(null, {program: echo, now: NOW})).tasks.map(t => t.name), ['child']);
    const flood = await program(root, `head -c ${HISTORY_OUTPUT_LIMIT + 1} /dev/zero | tr '\\0' a`), fail = await program(root, 'echo "ValueError: native read limit" >&2; exit 1');
    for (const path of [flood, fail]) assert.deepEqual(await readFinished(null, {program: path, now: NOW}), {at: NOW, status: 'unavailable', tasks: []});
  } finally { await rm(root, {recursive: true}); }
});

test('a harvested task is published only when no current session is it, on a complete inventory, and the native IDs stay on the host', () => {
  const tasks = parseFinished([record('gone'), record('by-name'), record('by-id', {session: 'native-current'}), record(null, {session: 'native-private', repo: null})].join('\n'), NOW);
  const reading = {at: NOW, status: 'read', tasks}, current = [{name: 'by-name', tool: 'Claude Code', nativeId: 'native-other'}, {name: 'renamed', tool: 'Claude Code', nativeId: 'native-current'}];
  const result = (sessions, inventoryComplete = true) => ({sessions, inventoryComplete});
  const published = finishedFor(reading, result(current), NOW);
  assert.deepEqual(published, {status: 'read', tasks: [{name: 'gone', tool: 'Claude Code', project: 'fixture', start: END - 3600, end: END, seconds: 1000, earlier: false},
    {name: null, tool: 'Claude Code', project: null, start: END - 3600, end: END, seconds: 1000, earlier: false}]});
  assert.ok(!JSON.stringify(published).includes('native-'));
  assert.deepEqual(finishedFor(reading, result([...current, {name: 'by-name', tool: 'Codex', nativeId: 'native-private'}]), NOW).tasks.map(t => t.name), ['gone']);
  // A task cannot be known gone without the whole inventory, and a private task not without a native ID on every current session.
  assert.deepEqual(finishedFor(reading, result(current, false), NOW), {status: 'unavailable', tasks: []});
  assert.deepEqual(finishedFor(reading, result([...current, {name: 'unbound', tool: 'Codex'}]), NOW), {status: 'unavailable', tasks: []});
  assert.equal(finishedFor({...reading, tasks: tasks.slice(0, 1)}, result([...current, {name: 'unbound', tool: 'Codex'}]), NOW).status, 'read');
  assert.deepEqual(finishedFor(reading, result(current), NOW + HISTORY_AGE), {status: 'unavailable', tasks: []});
  assert.deepEqual(finishedFor(reading, result(current), NOW - 1), {status: 'unavailable', tasks: []});
  assert.deepEqual(finishedFor({at: NOW, status: 'off', tasks: []}, result(current), NOW), {status: 'off', tasks: []});
});

test('the history read follows a progress read inside the shared deadline, so a slow history never expires live progress', {timeout: 5000}, async t => {
  const directory = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-history-loop-'))), controller = new AbortController();
  let now = NOW, reads = 0, histories = 0, expired = false, finished = null, progressAt = 0; const spans = [];
  const sources = {initialized: true, refresh: async () => false, inputs: () => ({})};
  t.signal.addEventListener('abort', () => controller.abort(), {once: true});
  try {
    await runCollector('spruce', {}, {directory, sources, signal: controller.signal, clock: () => now,
      progress: {program: '/fixture/slopmeister', // A slow progress read leaves the history read only the rest of the shared deadline.
      run: async () => { reads++; progressAt = now; now += 11000; return row('worker'); },
        // The history read uses all the time it gets.
        history: async (_program, limit) => { histories++; now += limit; spans.push(now - progressAt); return record('harvested'); }},
      collect: async (_host, previous, options) => {
        const sessions = [{id: 'spruce:term', host: 'spruce', name: 'worker', tool: 'Claude Code', nativeId: 'native'}];
        const host = {id: 'spruce', status: 'live', sources: {terminals: true, runs: true, inbox: true}};
        const result = {sessions, host, cursors: {native: {}}, inventoryComplete: true}, progress = options.progressFor(result);
        sessions[0].stage = progress.rows[0]?.stage;
        const value = validateSnapshot({version: 2, epoch: 'fixture', sequence: (previous.sequence ?? -1) + 1, sessions, contexts: [], aliases: {}, events: [],
          host: {...host, progress: {status: progress.status, sessions: progress.rows.length}, finished: options.finishedFor(result)}}, 'spruce');
        return {snapshot: value, cursor: {sequence: value.sequence}};
      },
      onError: () => assert.fail('The fixture must reach publication'),
      onSnapshot(value) {
        if (value.host.finished.status === 'read') finished = value.host.finished;
        if (finished && value.sessions[0].stage !== 'implement') expired = true;
        if (reads >= 2) controller.abort();
      },
      // The background loop polls every 100 ms, so the fake clock moves at most four seconds in that time.
      async pause() { now += 1000; await new Promise(resolve => setTimeout(resolve, 25)); }
    });
    // The history ends inside the shared deadline after the progress read started, long before the next progress read is due.
    assert.equal(expired, false); assert.equal(histories, 1); assert.ok(spans[0] <= DEADLINE, String(spans));
    assert.deepEqual(finished.tasks.map(t => t.name), ['harvested']);
  } finally { controller.abort(); await rm(directory, {recursive: true}); }
});

const START = Date.parse('2026-11-11T10:00:00Z');
const state = sessions => ({sessions, events: [], aliases: {}, contexts: [{id: 'spruce:project:fixture', name: 'fixture'}], hosts: [{id: 'spruce', status: 'live'}]});
test('the tasks harvested on the viewer\'s day stay apart from the running work, and an unread history never reads as nothing done', () => {
  let now = START; const W = liveWorld({seed: 3}, () => now); W.link = true;
  const midnight = new Date(START).setHours(0, 0, 0, 0) / 1000, end = START / 1000;
  const tasks = [{name: 'harvested', tool: 'Claude Code', project: 'fixture', start: end - 7200, end, seconds: 3600, earlier: false},
    {name: null, tool: 'Codex', project: null, start: end - 900, end, seconds: 300, earlier: true},
    {name: 'yesterday', tool: 'Claude Code', project: 'fixture', start: midnight - 7200, end: midnight - 1, seconds: 60, earlier: false}];
  const sessions = [{id: 'spruce:busy', host: 'spruce', name: 'busy', tool: 'Claude Code', status: 'connected', plot: 'fixture', projectId: 'spruce:project:fixture',
    stage: 'proof', turn: 'open', startedAt: end - 600, stepStartedAt: end - 300, expectedFinishAt: end + 2700}];
  W.apply({...state(sessions), hosts: [{id: 'mac', label: 'Mac'}, {id: 'spruce', role: 'viewer', status: 'live', progress: {status: 'read', sessions: 1}}]}); W.step(.05);
  const before = [W.fleetProgress(), W.agents.length, W.countText(W.agents)];
  W.apply({...state(sessions), hosts: [{id: 'mac', label: 'Mac'}, {id: 'spruce', role: 'viewer', status: 'live', progress: {status: 'read', sessions: 1}, finished: {status: 'read', tasks}}]}); W.step(.05);
  assert.deepEqual([W.fleetProgress(), W.agents.length, W.countText(W.agents)], before);
  let done = W.doneToday();
  assert.deepEqual(done.tasks.map(t => t.name), ['harvested', null]);
  assert.deepEqual(done.hosts.map(h => W.doneHost(h, done.tasks)), ['Mac · host unknown', 'spruce · 2 harvested']);
  assert.equal(done.complete, false);
  assert.deepEqual(W.doneSums(done), ['fixture · 1 task · at least 1 h 00 min', 'private project · 1 task · at least 5 min']);
  assert.match(W.doneText(done.tasks[1]), /^Codex · spruce · private project · .+ · at least 5 min worked · started earlier$/);
  W.apply({...state(sessions), hosts: [{id: 'mac', label: 'Mac', status: 'partial', finished: {status: 'off'}}, {id: 'spruce', status: 'live', finished: {status: 'read', tasks}}]}); W.step(.05);
  done = W.doneToday();
  assert.deepEqual(done.hosts.map(h => W.doneHost(h, done.tasks)), ['Mac · history off', 'spruce · 2 harvested']);
  W.apply({...state(sessions), hosts: [{id: 'mac', label: 'Mac', status: 'partial', finished: {status: 'read', tasks: []}}, {id: 'spruce', status: 'live', finished: {status: 'read', tasks}}]}); W.step(.05);
  done = W.doneToday();
  assert.equal(done.complete, true); assert.deepEqual(W.doneSums(done), ['fixture · 1 task · 1 h 00 min', 'private project · 1 task · at least 5 min']);
  // A task that ends after the viewer's now is not done today, and a lost feed reads every host unknown.
  const future = {name: 'future', tool: 'Claude Code', project: 'fixture', start: end, end: end + 60, seconds: 60, earlier: false};
  W.apply({...state(sessions), hosts: [{id: 'mac', label: 'Mac', status: 'partial', finished: {status: 'read', tasks: []}}, {id: 'spruce', status: 'live', finished: {status: 'read', tasks: [...tasks, future]}}]}); W.step(.05);
  assert.deepEqual(W.doneToday().tasks.map(t => t.name), ['harvested', null]);
  W.link = false; done = W.doneToday();
  assert.deepEqual([done.hosts.map(h => W.doneHost(h, done.tasks)), done.tasks.length, done.complete], [['Mac · host unknown', 'spruce · host unknown'], 0, false]);
  W.link = true;
  // At the viewer's next midnight the day's tasks leave, and both hosts read with nothing harvested.
  now = (midnight + 86400) * 1000 + 1000; done = W.doneToday();
  assert.deepEqual([done.tasks.length, done.complete], [0, true]); assert.deepEqual(W.doneSums(done), []);
  W.apply({...state(sessions), hosts: [{id: 'mac', label: 'Mac', status: 'partial', finished: {status: 'unavailable', tasks}}, {id: 'spruce', status: 'unavailable', finished: {status: 'read', tasks}}]}); W.step(.05);
  done = W.doneToday();
  assert.deepEqual(done.hosts.map(h => W.doneHost(h, done.tasks)), ['Mac · history unavailable', 'spruce · host unknown']);
});
