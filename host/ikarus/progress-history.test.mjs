import test from 'node:test';
import assert from 'node:assert/strict';
import {mkdtemp, mkdir, writeFile, readFile, rm, realpath, utimes, chmod, symlink} from 'node:fs/promises';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {INTERVAL} from './progress.mjs';
import {createProgressPoller} from './progress-cache.mjs';
import {readTranscriptHead, scanFreeformMedians, readMedianCache, writeMedianCache, CACHE_FILE} from './progress-history.mjs';
import {readCheckOwners} from './native-children.mjs';

const SID1 = '11111111-2222-4333-8444-555555555555';
const SID2 = '22222222-3333-4444-8555-666666666666';
const SID3 = '33333333-4444-4555-8666-777777777777';
const SID4 = '44444444-5555-4666-8777-888888888888';

test('readTranscriptHead reads Codex Mode and startedAt past 200 KiB preamble without leaking private text', async () => {
  const root = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-head-')));
  try {
    const startIso = '2026-12-10T10:00:00.000Z', startEpoch = Math.round(Date.parse(startIso) / 1000);
    const codexFile = join(root, `rollout-${SID1}.jsonl`);
    const lines = [
      JSON.stringify({type: 'session_meta', timestamp: startIso, payload: {originator: 'codex-tui', cwd: '/fixture/dev/hollow-1', pad: 'A'.repeat(40000)}}),
      JSON.stringify({type: 'response_item', timestamp: startIso, payload: {type: 'message', role: 'developer', content: [{text: 'B'.repeat(90000)}]}}),
      JSON.stringify({type: 'response_item', timestamp: startIso, payload: {type: 'message', role: 'user', content: [{text: 'AGENTS_PREAMBLE ' + 'C'.repeat(85000)}]}}),
      JSON.stringify({type: 'response_item', timestamp: startIso, payload: {type: 'message', role: 'user', content: [{text: 'Mode: freeform\nPRIVATE_CANARY task text'}]}}),
    ];
    await writeFile(codexFile, lines.join('\n') + '\n');
    const budget = {remaining: 512 * 1024};
    const res = await readTranscriptHead(codexFile, root, budget);
    assert.deepEqual(res, {ok: true, mode: 'freeform', startedAt: startEpoch});
    assert.ok(budget.remaining > 0 && budget.remaining < 512 * 1024);
    assert.ok(!JSON.stringify(res).includes('PRIVATE_CANARY'));
  } finally { await rm(root, {recursive: true, force: true}); }
});

test('scanFreeformMedians seeds finished freeform medians, skips active/short/codex_exec files, and restricts plot keys to knownPlots', async () => {
  const home = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-free-')));
  try {
    const now = Date.now(), oldMtime = new Date(now - 3600_000);
    const cDir = join(home, '.claude/projects/hollow-free');
    const dt = new Date(now - 86400_000);
    const xDir = join(home, '.codex/sessions', String(dt.getUTCFullYear()), String(dt.getUTCMonth() + 1).padStart(2, '0'), String(dt.getUTCDate()).padStart(2, '0'));
    const aDir = join(home, '.gemini/antigravity-cli/brain', SID3, '.system_generated/logs');
    await mkdir(cDir, {recursive: true}); await mkdir(xDir, {recursive: true}); await mkdir(aDir, {recursive: true});

    const mkIso = sec => new Date(sec * 1000).toISOString(), base = Math.round(now / 1000) - 7200;
    // Finished Claude freeform (dur = 1800s, known plot 'hollow') + short 2s run (must be skipped) + active run (must be skipped).
    const cGood = join(cDir, `${SID1}.jsonl`);
    await writeFile(cGood, [
      JSON.stringify({type: 'user', timestamp: mkIso(base), cwd: '/fixture/hollow-1-work', message: {content: 'Mode: freeform\nPRIVATE_CANARY ' + 'x'.repeat(500)}}),
      JSON.stringify({type: 'assistant', timestamp: mkIso(base + 1800), message: {stop_reason: 'end_turn', content: [{type: 'text', text: 'Done.'}]}})
    ].join('\n') + '\n');
    await utimes(cGood, oldMtime, oldMtime);

    const cShort = join(cDir, `${SID2}.jsonl`);
    await writeFile(cShort, [
      JSON.stringify({type: 'user', timestamp: mkIso(base), cwd: '/fixture/hollow-2-bench', message: {content: 'Mode: freeform\n' + 'x'.repeat(500)}}),
      JSON.stringify({type: 'assistant', timestamp: mkIso(base + 2), message: {stop_reason: 'end_turn', content: [{type: 'text', text: 'Fast.'}]}})
    ].join('\n') + '\n');
    await utimes(cShort, oldMtime, oldMtime);

    const cActive = join(cDir, `${SID4}.jsonl`);
    await writeFile(cActive, [
      JSON.stringify({type: 'user', timestamp: mkIso(base), cwd: '/fixture/hollow-3-live', message: {content: 'Mode: freeform\n' + 'x'.repeat(500)}}),
      JSON.stringify({type: 'assistant', timestamp: mkIso(base + 2400), message: {stop_reason: 'end_turn', content: [{type: 'text', text: 'Live.'}]}})
    ].join('\n') + '\n');
    await utimes(cActive, oldMtime, oldMtime);

    // Finished Codex codex_exec (must be skipped) + real Codex freeform (dur = 3000s, unknown plot 'secretclient' must NOT enter byPlot).
    const xExec = join(xDir, `rollout-${SID2}.jsonl`);
    await writeFile(xExec, [
      JSON.stringify({type: 'session_meta', timestamp: mkIso(base), payload: {originator: 'codex_exec', cwd: '/fixture/hollow-rev'}}),
      JSON.stringify({type: 'response_item', timestamp: mkIso(base + 600), payload: {type: 'message', role: 'user', content: [{text: 'Mode: freeform\n' + 'x'.repeat(500)}]}})
    ].join('\n') + '\n');
    await utimes(xExec, oldMtime, oldMtime);

    const xGood = join(xDir, `rollout-${SID1}.jsonl`);
    await writeFile(xGood, [
      JSON.stringify({type: 'session_meta', timestamp: mkIso(base), payload: {originator: 'codex-tui', cwd: '/fixture/secretclient-99-task'}}),
      JSON.stringify({type: 'response_item', timestamp: mkIso(base + 5), payload: {type: 'message', role: 'user', content: [{text: 'Mode: freeform\nPRIVATE_CANARY ' + 'x'.repeat(500)}]}}),
      JSON.stringify({type: 'event_msg', timestamp: mkIso(base + 3000), payload: {type: 'task_complete'}})
    ].join('\n') + '\n');
    await utimes(xGood, oldMtime, oldMtime);

    // Finished Agy freeform (dur = 900s).
    const aGood = join(aDir, 'transcript.jsonl');
    await writeFile(aGood, [
      JSON.stringify({type: 'USER_INPUT', created_at: mkIso(base), content: 'Mode: freeform\nPRIVATE_CANARY ' + 'x'.repeat(500)}),
      JSON.stringify({type: 'PLANNER_RESPONSE', created_at: mkIso(base + 900), model: 'gemini-4-neon-high', content: 'Done.', tool_calls: []})
    ].join('\n') + '\n');
    await utimes(aGood, oldMtime, oldMtime);

    // Note: in fresh tmpdir birthtimeMs ~= oldMtime -> mtimeMs - birthtimeMs < 0, which passes !(birthtimeMs > 0) only if mtime >= birthtime;
    // set now + 10 min after creation so mtimeMs is cleanly before idleFloor while passing real birthtime check when mtime > birthtime.
    const res = await scanFreeformMedians({home, now: now + 7200_000, idleMs: 1800_000, activeIds: new Set([SID4]), knownPlots: new Set(['hollow'])});
    // In tmpdir birthtimeMs is `now` while oldMtime is `now - 3600s` (backdated < birthtime), so re-run with forward-dated mtime > birthtime!
    const fwd = new Date(now + 120_000);
    for (const f of [cGood, cShort, cActive, xExec, xGood, aGood]) await utimes(f, fwd, fwd);
    const seeded = await scanFreeformMedians({home, now: now + 3600_000, idleMs: 1800_000, activeIds: new Set([SID4]), knownPlots: new Set(['hollow'])});
    assert.deepEqual(seeded.byPlot, {hollow: {medianSeconds: 1800, sessions: 1}});
    assert.deepEqual(seeded.byTool, {claude: {medianSeconds: 1800, sessions: 1}, codex: {medianSeconds: 3000, sessions: 1}, agy: {medianSeconds: 900, sessions: 1}});
    assert.deepEqual(seeded.fleet, {medianSeconds: 1800, sessions: 3});
    assert.ok(!JSON.stringify([res, seeded]).includes('PRIVATE_CANARY') && !JSON.stringify(seeded).includes('secretclient'));
  } finally { await rm(home, {recursive: true, force: true}); }
});

test('median cache enforces owner-only permissions and rejects symlinks/hostile keys, and readCheckOwners invalidates on new check dir', async () => {
  const dir = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-cache-')));
  const home = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-chkcache-')));
  try {
    await writeMedianCache(dir, {version: 1, updatedAt: 1000,
      spine: {'hollow:frame': {toFinish: 5000, estimateSessions: 4, stepUsualSeconds: 300, stepUsualSessions: 4, updatedAt: 1000},
        'hollow:frame:PRIVATE_CANARY': {toFinish: 5000, estimateSessions: 4, stepUsualSeconds: 300, stepUsualSessions: 4, updatedAt: 1000},
        'secretclient:frame': {toFinish: 5000, estimateSessions: 4, stepUsualSeconds: 300, stepUsualSessions: 4, updatedAt: 1000},
        '../bad:frame': {toFinish: 1}},
      fleet: {frame: {toFinish: 5000, estimateSessions: 4, stepUsualSeconds: 300, stepUsualSessions: 4, updatedAt: 1000}},
      freeform: {byPlot: {hollow: {medianSeconds: 2000, sessions: 2}, secretclient: {medianSeconds: 2000, sessions: 2}, '../evil': {medianSeconds: 2000, sessions: 2}},
        byTool: {claude: {medianSeconds: 2000, sessions: 2}}, fleet: {medianSeconds: 2000, sessions: 2}}});
    const loaded = await readMedianCache(dir, new Set(['hollow']));
    assert.deepEqual(Object.keys(loaded.spine), ['hollow:frame']);
    assert.deepEqual(Object.keys(loaded.freeform.byPlot), ['hollow']);
    assert.ok(!JSON.stringify(loaded).includes('PRIVATE_CANARY') && !JSON.stringify(loaded).includes('secretclient'));
    // Empty confirmed plot set suppresses all per-plot entries while preserving fleet and tool medians.
    const emptyPlots = await readMedianCache(dir, new Set());
    assert.deepEqual(Object.keys(emptyPlots.spine), []);
    assert.deepEqual(Object.keys(emptyPlots.freeform.byPlot), []);
    assert.equal(emptyPlots.freeform.fleet.medianSeconds, 2000);
    // World-readable file is refused.
    await chmod(join(dir, CACHE_FILE), 0o644);
    assert.equal(await readMedianCache(dir), null);
    // Symlink is refused.
    await rm(join(dir, CACHE_FILE));
    await writeFile(join(dir, 'target.json'), '{}', {mode: 0o600});
    await symlink(join(dir, 'target.json'), join(dir, CACHE_FILE));
    assert.equal(await readMedianCache(dir), null);
    // Missing or unwritable directory fails silently instead of rejecting.
    await assert.doesNotReject(() => writeMedianCache(join(dir, 'missing-subdir'), {version: 1, updatedAt: 1000, spine: {}, fleet: {}, freeform: {byPlot: {}, byTool: {}, fleet: null}}));

    // readCheckOwners cache hits while unchanged and invalidates when a new run-* dir arrives.
    const checks = join(home, '.local/state/slopmeister/checks'), ws = join(home, 'ws');
    await mkdir(ws, {recursive: true}); await mkdir(join(checks, 'run-a'), {recursive: true});
    await writeFile(join(checks, 'run-a/owner'), ws, {mode: 0o600});
    const first = await readCheckOwners(home);
    assert.equal(first.size, 1);
    // Add second dir and bump mtime so directory mtime signature changes cleanly even on coarse filesystems.
    await mkdir(join(checks, 'run-b'), {recursive: true});
    await writeFile(join(checks, 'run-b/owner'), ws, {mode: 0o600});
    const later = new Date(Date.now() + 2000);
    await utimes(checks, later, later);
    const second = await readCheckOwners(home);
    assert.equal(second.size, 2);
  } finally {
    await rm(dir, {recursive: true, force: true});
    await rm(home, {recursive: true, force: true});
  }
});

test('reused worktrees ignore prior completed sessions, disabled timing suppresses synthetic frame, unchanged cursors skip --since, and warm real polls stay non-blocking', async () => {
  const dir = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-fix-')));
  const since = (name, session, entered, extra = {}) => JSON.stringify({name, session, tool: 'codex', plot: 'hollow', start: 1794000450, end: 1794001000, entered, ...extra});
  const live = (name, stage, extra = {}) => JSON.stringify({name, tool: 'codex', plot: 'hollow', state: 'known', stage, step_started_at: 1794000450, expected_finish_at: 1794003600, extra_rounds: 0, started_at: 1794000450, estimate_sessions: 8, step_usual_seconds: 900, step_usual_sessions: 8, manager: null, manager_host: null, session: 'new-codex', ...extra});
  try {
    // 1. Reused worktree: new Codex spine session at frame must not inherit an older completed session's accept stage or start time.
    const sessions = [{id: 'spruce:cx', name: 'reused-wt', workspace: '/reused-wt', tool: 'Codex', nativeId: 'new-codex', status: 'connected', mode: 'spine', plot: 'hollow', startedAt: 1794000450}];
    const cid = new Map([['spruce:cx', '["/reused-wt","Codex","new-codex"]']]);
    let now = 1_800_000_000_000, fastCalls = 0;
    const poller = createProgressPoller({program: '/fixture/slopmeister', directory: dir, clock: () => now, scanFreeform: false,
      run: async () => live('reused-wt', 'frame'),
      fast: async () => { fastCalls++; return [since('reused-wt', 'old-codex', {frame: 1794000000, accept: 1794000400}, {start: 1794000000}), since('reused-wt', 'new-codex', {frame: 1794000450})].join('\n'); }});
    // Seed a hostile cache file first so rewrite privacy is proved in the same flow.
    await writeFile(join(dir, CACHE_FILE), JSON.stringify({version: 1, updatedAt: now,
      spine: {'hollow:frame': {toFinish: 3000, estimateSessions: 5, stepUsualSeconds: 300, stepUsualSessions: 5, updatedAt: now},
        'hollow:frame:PRIVATE_CANARY': {toFinish: 3000, estimateSessions: 5, stepUsualSeconds: 300, stepUsualSessions: 5, updatedAt: now}},
      fleet: {frame: {toFinish: 3000, estimateSessions: 5, stepUsualSeconds: 300, stepUsualSessions: 5, updatedAt: now}},
      freeform: {byPlot: {secretclient: {medianSeconds: 2000, sessions: 2}}, byTool: {}, fleet: null}}), {mode: 0o600});
    poller.forResult({sessions, cursors: {'new-codex': {ino: 1, offset: 512}}, host: {sources: {terminals: true}}}, cid);
    await poller.poll(cid); await poller.flush();
    const res = poller.forResult({sessions, cursors: {'new-codex': {ino: 1, offset: 512}}, host: {sources: {terminals: true}}}, cid);
    const cx = res.rows.find(r => r.name === 'reused-wt');
    assert.deepEqual([cx.stage, cx.startedAt], ['frame', 1794000450]);
    assert.deepEqual(res.freeform.byPlot, {}, 'unknown plot key from disk must never be exposed');
    // 2. Unchanged cursor offsets reuse last good rows without invoking --since, and advancing offset triggers a refresh.
    assert.equal(fastCalls, 1);
    now += INTERVAL;
    poller.forResult({sessions, cursors: {'new-codex': {ino: 1, offset: 512}}, host: {sources: {terminals: true}}}, cid);
    await poller.poll(cid);
    assert.equal(fastCalls, 1, 'unchanged cursor offsets must reuse last good rows without spawning --since');
    now += INTERVAL;
    poller.forResult({sessions, cursors: {'new-codex': {ino: 1, offset: 1024}}, host: {sources: {terminals: true}}}, cid);
    await poller.poll(cid);
    assert.equal(fastCalls, 2, 'changed cursor offset must trigger fresh --since');
    now += 31 * 60 * 1000;
    poller.forResult({sessions, cursors: {'new-codex': {ino: 1, offset: 1024}}, host: {sources: {terminals: true}}}, cid);
    await poller.poll(cid); await poller.flush();
    const rewritten = await readFile(join(dir, CACHE_FILE), 'utf8');
    assert.ok(!rewritten.includes('PRIVATE_CANARY') && !rewritten.includes('secretclient'));
    // 3. Disabled timing (status: 'off') with saved median cache must never emit synthetic frame rows.
    const offStart = Math.floor(now / 1000) - 60;
    const offSessions = [{id: 'spruce:off1', name: 'fresh-off', workspace: '/off', tool: 'Codex', nativeId: 'noff', status: 'connected', mode: 'spine', plot: 'hollow', startedAt: offStart}];
    const offId = new Map([['spruce:off1', '["/off","Codex","noff"]']]);
    const offPoller = createProgressPoller({program: '', directory: dir, clock: () => now, scanFreeform: false});
    offPoller.forResult({sessions: offSessions, host: {sources: {terminals: true}}}, offId);
    await offPoller.poll(offId);
    const offRes = offPoller.forResult({sessions: offSessions, host: {sources: {terminals: true}}}, offId);
    assert.equal(offRes.status, 'off');
    assert.equal(offRes.rows.length, 0, 'disabled timing must not emit synthetic frame row');
    // 4. Real child-process warm poll runs slow --since outside the awaited path so warm poll stays well under 200 ms.
    const slowBin = join(dir, 'slow-slopmeister');
    const rowJson = since('reused-wt', 'new-codex', {frame: 1794000450});
    await writeFile(slowBin, `#!/bin/sh\nsleep 0.35\nif [ "$2" = "--since" ]; then printf '%s\\n' '${rowJson}'; fi\n`, {mode: 0o700});
    const realPoller = createProgressPoller({program: slowBin, directory: dir, clock: () => now, scanFreeform: false});
    realPoller.forResult({sessions, cursors: {'new-codex': {ino: 1, offset: 100}}, host: {sources: {terminals: true}}}, cid);
    await realPoller.poll(cid);
    now += INTERVAL;
    realPoller.forResult({sessions, cursors: {'new-codex': {ino: 1, offset: 200}}, host: {sources: {terminals: true}}}, cid);
    const t0 = performance.now();
    await realPoller.poll(cid);
    assert.ok(performance.now() - t0 < 150, 'warm real poll must stay non-blocking (<150ms)');
    await realPoller.flush();
  } finally { await rm(dir, {recursive: true, force: true}); }
});
