import test from 'node:test';
import assert from 'node:assert/strict';
import {mkdtemp, rm, realpath, stat, readFile} from 'node:fs/promises';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {INTERVAL} from './progress.mjs';
import {createProgressPoller, MEDIAN_INTERVAL} from './progress-cache.mjs';
import {CACHE_FILE} from './progress-history.mjs';
import {joinProgress} from './facts.mjs';

const liveRow = (name, stage, extra = {}) => JSON.stringify({name, tool: 'claude', plot: 'hollow', state: 'known', stage,
  step_started_at: 1794000000, expected_finish_at: 1794003600, extra_rounds: 0, started_at: 1793990000, estimate_sessions: 8,
  step_usual_seconds: 900, step_usual_sessions: 8, manager: null, manager_host: null, session: 'live-id', ...extra});
const sinceRow = (name, session, entered, extra = {}) => JSON.stringify({name, session, tool: 'claude', plot: 'hollow',
  start: 1793990000, end: 1794001000, entered, ...extra});

function harness(sessions, extra = {}) {
  const calls = []; let now = 1_800_000_000_000, liveOut = '', recentOut = '';
  const poller = createProgressPoller({program: '/fixture/slopmeister', clock: () => now,
    run: async () => { calls.push('live'); return liveOut; },
    fast: async (_p, _l, _s, since) => { calls.push('since:' + since); return recentOut; }, ...extra});
  const step = async (delta = 0, {flush = true} = {}) => {
    now += delta;
    const id = new Map(sessions.map(s => [s.id, JSON.stringify([s.workspace, s.tool, s.nativeId])]));
    poller.forResult({sessions, host: {sources: {terminals: true}}}, id);
    await poller.poll(id);
    if (flush) await poller.flush();
    return poller.forResult({sessions, host: {sources: {terminals: true}}}, id);
  };
  return {poller, calls, step, setLive: v => { liveOut = v; }, setRecent: v => { recentOut = v; }};
}

test('plot medians cache across 30-min intervals, 60s polls accept new workers via --since without regressing resumed stages, and misses refresh in background', async () => {
  const sessions = [
    {id: 'spruce:a', name: 'w1', workspace: '/w1', tool: 'Claude Code', nativeId: 'n1', status: 'connected', plot: 'hollow'},
    {id: 'spruce:b', name: 'w2', workspace: '/w2', tool: 'Claude Code', nativeId: 'n2', status: 'connected', plot: 'hollow'},
  ];
  const h = harness(sessions);
  h.setRecent([sinceRow('w1', 'n1', {implement: 1794000000}), sinceRow('w2', 'n2', {proof: 1794000000})].join('\n'));
  h.setLive([liveRow('w1', 'implement'), liveRow('w2', 'proof', {expected_finish_at: 1794001200, step_usual_seconds: 300, step_usual_sessions: 5})].join('\n'));
  let res = await h.step(); assert.deepEqual(h.calls.map(c => c.split(':')[0]), ['since', 'live']); assert.equal(res.rows.length, 2);
  // 60s later: w1 advances into cached (hollow, proof); resumed fragment at 'resume' must not move w2 backward.
  h.setRecent([sinceRow('w1', 'n1', {implement: 1794000000, proof: 1794000500}), sinceRow('w2', 'n2', {resume: 1794000400}, {resumed: true})].join('\n'));
  res = await h.step(INTERVAL); assert.equal(h.calls.at(-1).split(':')[0], 'since');
  const w1 = res.rows.find(r => r.name === 'w1'), w2 = res.rows.find(r => r.name === 'w2');
  assert.deepEqual([w1.stage, w1.stepStartedAt, w1.expectedFinishAt, w1.stepUsualSeconds, w1.stepUsualSessions], ['proof', 1794000500, 1794001700, 300, 5]);
  assert.deepEqual([w2.stage, w2.stepStartedAt], ['proof', 1794000000]);
  // Uncached (plot, stage) triggers background --live; zero-sample stage caches 0 without rescanning on next poll.
  h.setRecent(sinceRow('w1', 'n1', {proof: 1794000500, ship: 1794000900}));
  h.setLive([liveRow('w1', 'ship', {expected_finish_at: null, estimate_sessions: 0, step_usual_seconds: null, step_usual_sessions: 0}), liveRow('w2', 'proof')].join('\n'));
  res = await h.step(INTERVAL); assert.deepEqual(h.calls.slice(-2).map(c => c.split(':')[0]), ['since', 'live']); assert.equal(res.rows.find(r => r.name === 'w1').estimateSessions, 0);
  h.setRecent(sinceRow('w1', 'n1', {ship: 1794000900})); res = await h.step(INTERVAL); assert.equal(h.calls.at(-1).split(':')[0], 'since');
  // Ended session in --since does not trigger --live; new live worker is accepted directly via --since using cached medians.
  h.setRecent(sinceRow('ended-task', 'n9', {implement: 1794000100})); res = await h.step(INTERVAL); assert.equal(h.calls.at(-1).split(':')[0], 'since');
  sessions.push({id: 'spruce:c', name: 'w3', workspace: '/w3', tool: 'Claude Code', nativeId: 'n3', status: 'connected', plot: 'hollow', mode: 'spine'});
  h.setRecent(sinceRow('w3', 'n3', {implement: 1794001100}));
  res = await h.step(INTERVAL); assert.equal(h.calls.at(-1).split(':')[0], 'since');
  assert.deepEqual([res.rows.find(r => r.name === 'w3').stage, res.rows.find(r => r.name === 'w3').stepUsualSeconds], ['implement', 900]);
  // After MEDIAN_INTERVAL (30 min), refresh via background --live; failed fast poll keeps rows as 'kept'.
  res = await h.step(MEDIAN_INTERVAL); assert.equal(h.calls.at(-1), 'live');
  h.setRecent(null); res = await h.step(INTERVAL); assert.equal(res.status, 'kept'); assert.equal(res.rows.length, 3);
});

test('disconnected terminals stay fast, reattached idle spine terminals restore via background --live, rebound terminals ignore old sessions, and cached zero-sample misses stay fast', async () => {
  const sessions = [
    {id: 'spruce:a', name: 'w1', workspace: '/w1', tool: 'Claude Code', nativeId: 'n1', status: 'connected', mode: 'spine', plot: 'hollow'},
    {id: 'spruce:b', name: 'w2', workspace: '/w2', tool: 'Claude Code', nativeId: 'n2', status: 'connected', mode: 'spine', plot: 'hollow'},
    {id: 'spruce:d', name: 'disc', workspace: '/disc', tool: 'Claude Code', nativeId: 'nd', status: 'disconnected', mode: 'spine', plot: 'hollow'},
  ];
  const h = harness(sessions);
  h.setRecent([sinceRow('w1', 'n1', {implement: 1794000000}), sinceRow('w2', 'n2', {implement: 1794000000})].join('\n'));
  h.setLive([liveRow('w1', 'implement', {step_usual_seconds: 45, step_usual_sessions: 3}),
    liveRow('w2', 'implement', {step_usual_seconds: 45, step_usual_sessions: 3})].join('\n'));
  await h.step();
  // Disconnected terminal present in --since never triggers repeated --live scans.
  h.setRecent(sinceRow('disc', 'nd', {implement: 1794000100}));
  await h.step(INTERVAL); await h.step(INTERVAL);
  assert.deepEqual(h.calls.slice(-2).map(c => c.split(':')[0]), ['since', 'since']);
  // Reattaching an idle spine terminal (empty --since) triggers background --live and restores its stage.
  sessions[2].status = 'connected'; h.setRecent('');
  h.setLive([liveRow('w1', 'implement', {step_usual_seconds: 45, step_usual_sessions: 3}),
    liveRow('w2', 'implement', {step_usual_seconds: 45, step_usual_sessions: 3}), liveRow('disc', 'implement')].join('\n'));
  let res = await h.step(INTERVAL);
  assert.equal(h.calls.at(-1), 'live'); assert.equal(res.rows.find(r => r.name === 'disc').stage, 'implement');
  res = await h.step(INTERVAL); assert.equal(h.calls.at(-1).split(':')[0], 'since');
  // Terminal rebound to a new freeform/unknown session ignores the previous session's accept row in --since.
  sessions[2] = {...sessions[2], nativeId: 'nd-new', mode: 'unknown'};
  h.setRecent(sinceRow('disc', 'nd', {implement: 1794000100, accept: 1794000900}));
  h.setLive([liveRow('w1', 'implement', {step_usual_seconds: 45, step_usual_sessions: 3}),
    liveRow('w2', 'implement', {step_usual_seconds: 45, step_usual_sessions: 3}),
    liveRow('disc', null, {state: 'unknown', step_started_at: null, expected_finish_at: null, estimate_sessions: null, step_usual_seconds: null, step_usual_sessions: null})].join('\n'));
  res = await h.step(INTERVAL);
  const rebound = [{id: 'spruce:d', name: 'disc', tool: 'Claude Code', mode: 'unknown'}];
  joinProgress(rebound, res.rows); assert.equal(rebound[0].stage, undefined);
  // Cached zero-sample miss advances a second session's stage without rescanning --live.
  h.setRecent(sinceRow('w1', 'n1', {implement: 1794000000, proof: 1794001000}));
  h.setLive([liveRow('w1', 'proof', {state: 'unknown', step_started_at: 1794001000, expected_finish_at: null, estimate_sessions: null, step_usual_seconds: null, step_usual_sessions: null}),
    liveRow('w2', 'implement', {step_usual_seconds: 45, step_usual_sessions: 3})].join('\n'));
  await h.step(INTERVAL); assert.deepEqual(h.calls.slice(-2).map(c => c.split(':')[0]), ['since', 'live']);
  h.setRecent(sinceRow('w2', 'n2', {implement: 1794000000, proof: 1794001100}));
  res = await h.step(INTERVAL); assert.equal(h.calls.at(-1).split(':')[0], 'since', 'cached zero-sample miss must not trigger --live');
  const second = [{id: 'spruce:b', name: 'w2', tool: 'Claude Code', mode: 'spine'}];
  joinProgress(second, res.rows);
  assert.deepEqual([second[0].stage, second[0].expectedFinishAt, second[0].estimateSessions, second[0].stepUsualSeconds, second[0].stepUsualSessions], ['proof', null, null, null, null]);
});

test('20 worker launches never block or fall to status:kept when --live hangs, persisted medians survive restarts, fleet fallback covers zero-history plots, and freeform uses seeded medians', async () => {
  const dir = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-med-')));
  try {
    // 1. Seed persisted cache via an initial poller, including monotonic guard against a smaller truncated --live read.
    const seedSessions = [
      {id: 'spruce:s0', name: 'seed', workspace: '/seed', tool: 'Antigravity', nativeId: 'n0', status: 'connected', mode: 'spine', plot: 'hollow', startedAt: 1793999000},
      {id: 'spruce:s1', name: 'oak-seed', workspace: '/oak-seed', tool: 'Claude Code', nativeId: 'n0b', status: 'connected', mode: 'freeform', plot: 'oak', startedAt: 1793999000},
    ];
    const s1 = harness(seedSessions, {directory: dir, scanFreeform: async () => ({byPlot: {oak: {medianSeconds: 3600, sessions: 3}, secretclient: {medianSeconds: 9999, sessions: 9}}, byTool: {claude: {medianSeconds: 4200, sessions: 7}}, fleet: {medianSeconds: 4000, sessions: 8}})});
    s1.setRecent(sinceRow('seed', 'n0', {frame: 1793999000}, {tool: 'agy'}));
    s1.setLive(liveRow('seed', 'frame', {tool: 'agy', estimate_sessions: 25, step_usual_seconds: 400, step_usual_sessions: 25, expected_finish_at: 1794005000}));
    await s1.step();
    // Truncated 5-session --live refresh within 2h must NOT overwrite the 25-session cached median.
    s1.setLive(liveRow('seed', 'frame', {tool: 'agy', estimate_sessions: 5, step_usual_seconds: 999, step_usual_sessions: 5, expected_finish_at: 1794099000}));
    let res = await s1.step(MEDIAN_INTERVAL);
    assert.equal(res.rows.find(r => r.name === 'seed').stepUsualSeconds, 400);
    assert.equal(res.rows.find(r => r.name === 'seed').estimateSessions, 25);
    // Persisted cache file is owner-only 0o600 and contains zero private text or unconfirmed plot keys.
    const cachePath = join(dir, CACHE_FILE), info = await stat(cachePath);
    assert.equal(info.mode & 0o077, 0);
    const cacheBody = await readFile(cachePath, 'utf8');
    assert.ok(cacheBody.includes('"hollow:frame"') && !cacheBody.includes('live-id') && !cacheBody.includes('secretclient'));

    // 2. Restart poller with a HANGING --live (never resolves until abort) and launch 20 workers across 20 polls: 0 timeouts, 0 status:kept!
    const ctrl = new AbortController();
    const sessions = [{id: 'spruce:oak', name: 'oak-live', workspace: '/oak-live', tool: 'Claude Code', nativeId: 'nid-oak', status: 'connected', mode: 'freeform', plot: 'oak', startedAt: 1794000000}];
    let liveStarted = 0;
    const h2 = harness(sessions, {directory: dir, signal: ctrl.signal, scanFreeform: false,
      run: () => { liveStarted++; return new Promise(resolve => ctrl.signal.addEventListener('abort', () => resolve(null), {once: true})); }});
    for (let i = 1; i <= 20; i++) {
      const tool = i % 3 === 0 ? 'Codex' : i % 2 === 0 ? 'Antigravity' : 'Claude Code';
      const toolKey = tool === 'Codex' ? 'codex' : tool === 'Antigravity' ? 'agy' : 'claude';
      const plot = i === 1 ? 'newplot' : 'hollow';
      sessions.push({id: `spruce:w${i}`, name: `task-${i}`, workspace: `/w${i}`, tool, nativeId: `nid-${i}`, status: 'connected', mode: 'spine', plot, startedAt: 1794000000 + i});
      h2.setRecent(sessions.map(s => sinceRow(s.name, s.nativeId, {frame: s.startedAt}, {tool: s.tool === 'Codex' ? 'codex' : s.tool === 'Antigravity' ? 'agy' : 'claude', plot: s.plot})).join('\n'));
      res = await h2.step(i === 1 ? 0 : INTERVAL, {flush: false});
      assert.equal(res.status, 'read', `poll #${i} must stay read, never kept`);
      const row = res.rows.find(r => r.name === `task-${i}`);
      assert.ok(row && row.stage === 'frame' && row.expectedFinishAt > row.stepStartedAt, `worker #${i} (${toolKey}, plot=${plot}) must get immediate bar`);
    }
    assert.ok(liveStarted <= 1, 'single-flight hanging --live must not pile up across 20 launches');
    // Freeform session with seeded medians gets expectedFinishAt; without history stays null.
    // Also verify a newly launched Codex spine worker gets an immediate 'frame' bar even when cached medians only contain a later stage ('answer'),
    // while an old idle spine session (> FAST_WINDOW) or a stale progress reading never gets mislabeled as 'frame'.
    const laterOnly = harness([{id: 'spruce:c1', name: 'later', workspace: '/later', tool: 'Claude Code', nativeId: 'nl', status: 'connected', mode: 'spine', plot: 'hollow', startedAt: 1793999000}]);
    laterOnly.setRecent(sinceRow('later', 'nl', {answer: 1793999500}));
    laterOnly.setLive(liveRow('later', 'answer', {estimate_sessions: 6, step_usual_seconds: 500, step_usual_sessions: 6, expected_finish_at: 1794004000}));
    await laterOnly.step();
    const freshNowSec = 1_800_000_000;
    const codexNew = [
      {id: 'spruce:cx', name: 'codex-fresh', workspace: '/cx', tool: 'Codex', nativeId: 'ncx', status: 'connected', mode: 'spine', plot: 'hollow', startedAt: freshNowSec - 120},
      {id: 'spruce:old', name: 'idle-old', workspace: '/old', tool: 'Claude Code', nativeId: 'nold', status: 'connected', mode: 'spine', plot: 'hollow', startedAt: freshNowSec - 3 * 3600},
    ];
    const cxRes = laterOnly.poller.forResult({sessions: codexNew, host: {sources: {terminals: true}}}, new Map([['spruce:cx', '["/cx","Codex","ncx"]'], ['spruce:old', '["/old","Claude Code","nold"]']]));
    assert.ok(cxRes.rows.some(r => r.name === 'codex-fresh' && r.stage === 'frame' && r.expectedFinishAt > r.stepStartedAt));
    assert.ok(!cxRes.rows.some(r => r.name === 'idle-old'), 'old idle spine session must not be relabeled as frame');
    // Stale reading also suppresses synthetic frame rows.
    const stalePoll = harness([], {run: () => new Promise(() => {})});
    const staleRes = stalePoll.poller.forResult({sessions: [codexNew[0]], host: {sources: {terminals: true}}}, new Map([['spruce:cx', '["/cx","Codex","ncx"]']]));
    assert.equal(staleRes.rows.length, 0, 'stale reading must not emit synthetic frame row');
    const freeSessions = [
      {id: 'spruce:f1', name: 'oak-free', tool: 'Claude Code', status: 'connected', mode: 'freeform', plot: 'oak', startedAt: 1794000000},
      {id: 'spruce:f2', name: 'other-free', tool: 'Codex', status: 'connected', mode: 'freeform', plot: 'other', startedAt: 1794000000},
      {id: 'spruce:f3', name: 'todo-free', tool: 'Claude Code', status: 'connected', mode: 'freeform', plot: 'oak', startedAt: 1794000000, todoDone: 1, todoTotal: 3},
    ];
    joinProgress(freeSessions, [], res.freeform);
    assert.deepEqual([freeSessions[0].expectedFinishAt, freeSessions[0].estimateSessions], [1794003600, 3]);
    assert.deepEqual([freeSessions[1].expectedFinishAt, freeSessions[1].estimateSessions], [1794004000, 8]);
    assert.equal(freeSessions[2].expectedFinishAt, undefined, 'checklist freeform session keeps checklist priority');
    const unseeded = [{id: 'spruce:f4', name: 'bare-free', tool: 'Claude Code', status: 'connected', mode: 'freeform', plot: 'oak', startedAt: 1794000000}];
    joinProgress(unseeded, [], {byPlot: {}, byTool: {}, fleet: null});
    assert.equal(unseeded[0].expectedFinishAt, undefined);
    ctrl.abort();
    await h2.poller.flush();
  } finally { await rm(dir, {recursive: true, force: true}); }
});
