import test from 'node:test';
import assert from 'node:assert/strict';
import {mkdtemp, writeFile, mkdir, realpath, rm} from 'node:fs/promises';
import {createHash} from 'node:crypto';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {readHost, sourceReader} from './source.mjs';
import {runCollector} from './collect.mjs';
// Every install names its host. These tests run as the viewer host.
process.env.IKARUS_HOST = 'spruce';

test('slow bot or progress reads do not block core Orca refreshes, and failed terminals stay partial while native scans continue', async () => {
  const home = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-decouple-')));
  const workspace = join(home, 'ws'), sessionId = '11111111-2222-3333-4444-555555555555';
  const launchDir = join(home, '.local/state/slopmeister/launch'), claudeDir = join(home, '.claude/projects/p');
  await mkdir(workspace, {recursive: true}); await mkdir(launchDir, {recursive: true}); await mkdir(claudeDir, {recursive: true});
  await writeFile(join(launchDir, createHash('sha256').update(workspace).digest('hex') + '.json'), JSON.stringify({state: 'confirmed', workspace, session_id: sessionId, tool: 'claude'}), {mode: 0o600});
  const nativeFile = join(claudeDir, `${sessionId}.jsonl`);
  await writeFile(nativeFile, '');
  let now = 10000, failTerminals = false;
  const reader = sourceReader('spruce', {clock: () => now, query: async (_host, source) => {
    if (source === 'terminals' && failTerminals) throw Error('timeout');
    return source === 'terminals' ? {terminals: [{handle: 'term-1', worktreePath: workspace, agentIdentity: 'claude', connected: true}]}
      : source === 'runs' ? {runs: []} : source === 'bots' ? {bots: []} : {messages: []};
  }});
  try {
    for (let i = 0; i < 6; i++) await reader.refresh();
    const first = await readHost('spruce', {}, {...reader.inputs(), home, vault: join(home, 'vault')});
    assert.equal(first.host.sources.terminals, true);
    // Terminals fails transiently: host.sources.terminals MUST read false (partial), yet retained terminals still scan new native events.
    failTerminals = true; now += 11000;
    for (let i = 0; i < 5; i++) await reader.refresh();
    const evLine = JSON.stringify({type: 'assistant', timestamp: new Date().toISOString(), message: {id: 'msg_1', content: [{type: 'tool_use', id: 'tu_1', name: 'Bash', input: {command: 'git status'}}]}}) + '\n';
    await writeFile(nativeFile, evLine);
    const second = await readHost('spruce', first.cursors, {...reader.inputs(), home, vault: join(home, 'vault')});
    assert.equal(second.host.sources.terminals, false, 'failed terminal read must stay reported as unavailable');
    assert.equal(second.host.status, 'partial');
    assert.deepEqual(second.sessions.map(s => s.id), ['spruce:term-1'], 'transient terminal failure must retain last good sessions within 90 s TTL');
    assert.ok(second.events.some(e => e.sourceId === 'tu_1'), 'retained terminal inventory must keep native activity events flowing');
    // Sustained terminal failure past the 90 s retain TTL expires retained sessions instead of keeping dead workers forever.
    now += 95000;
    for (let i = 0; i < 5; i++) await reader.refresh();
    const expired = await readHost('spruce', second.cursors, {...reader.inputs(), home, vault: join(home, 'vault')});
    assert.equal(expired.host.sources.terminals, false);
    assert.deepEqual(expired.sessions, [], 'retained terminals must expire after 90 s TTL');

    // Independent lanes: a pending bots read must not delay a due terminals inventory refresh.
    let releaseBots, termDuringBots = false;
    const laneReader = sourceReader('spruce', {clock: () => 50000, query: async (_host, source) => {
      if (source === 'bots') return new Promise(resolve => { releaseBots = () => resolve({bots: []}); });
      if (source === 'terminals' && releaseBots) termDuringBots = true;
      return source === 'terminals' ? {terminals: []} : source === 'runs' ? {runs: []} : {messages: []};
    }});
    const pendingBots = laneReader.refreshBots();
    assert.ok(releaseBots, 'bots read must be in flight');
    await laneReader.refreshCore();
    assert.equal(termDuringBots, true, 'due terminal refresh must run while bots read is pending');
    releaseBots(); await pendingBots;

    // Decoupled collector loops: a genuinely started, blocked progress read must not prevent sourceLoop from refreshing Orca.
    let releaseProgress, progressStarted = false, progressDone = false, sourceRefreshesWhileBlocked = 0;
    const controller = new AbortController();
    const running = runCollector('spruce', {}, {
      directory: home, home, vault: join(home, 'vault'), signal: controller.signal,
      query: async (_host, source) => {
        await new Promise(r => setTimeout(r, 5));
        if (progressStarted && !progressDone && source === 'terminals') {
          sourceRefreshesWhileBlocked++;
          if (sourceRefreshesWhileBlocked >= 2) controller.abort();
        }
        return source === 'terminals' ? {terminals: [{handle: 'term-1', worktreePath: workspace, agentIdentity: 'claude', connected: true}]}
          : source === 'runs' ? {runs: []} : source === 'bots' ? {bots: []} : {messages: []};
      },
      clock: () => now,
      progress: {program: '/fixture/slopmeister', run: () => { progressStarted = true; return new Promise(resolve => {
        releaseProgress = v => { progressDone = true; resolve(v); };
        controller.signal.addEventListener('abort', () => resolve(null), {once: true});
      }); }},
      pause: async () => { now += 11000; await new Promise(r => setTimeout(r, 15)); },
    });
    await running;
    releaseProgress?.('');
    assert.equal(progressStarted, true, 'blocked progress read must actually start');
    assert.ok(sourceRefreshesWhileBlocked >= 2, 'source refreshes must keep running while progress read is blocked');
  } finally { await rm(home, {recursive: true}); }
});

test('Antigravity sessions map to Antigravity and sourceReader retains bots across transient failures until a fresh read clears them', async () => {
  const home = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-bots-retain-')));
  let now = 10000, botsMode = 'ok';
  const reader = sourceReader('mac', {clock: () => now, query: async (_host, source) => {
    if (source === 'terminals') return {terminals: [{handle: 'term-ag', worktreePath: join(home, 'ws'), agentIdentity: 'antigravity', connected: true}]};
    if (source === 'runs') return {runs: []};
    if (source === 'bots') {
      if (botsMode === 'fail') throw Error('orca bot list timed out');
      if (botsMode === 'empty') return {bots: []};
      return {bots: [{name: 'Arlo', agent: 'antigravity', paused: false}]};
    }
    return {messages: []};
  }});
  try {
    for (let i = 0; i < 6; i++) await reader.refresh();
    const first = await readHost('mac', {}, {...reader.inputs(), home, vault: join(home, 'vault')});
    const ag = first.sessions.find(s => s.id === 'mac:term-ag'), bot = first.bots.find(s => s.name === 'Arlo');
    assert.equal(ag?.tool, 'Antigravity', 'antigravity terminal identity must map to Antigravity');
    assert.equal(bot?.role, 'bot'); assert.equal(bot?.tool, 'Antigravity');
    // Transient bots read failure after cache expiry retains last good bots within 5 min TTL.
    botsMode = 'fail'; now += 70000;
    for (let i = 0; i < 6; i++) await reader.refresh();
    const duringFail = await readHost('mac', first.cursors, {...reader.inputs(), home, vault: join(home, 'vault')});
    assert.ok(duringFail.bots.some(s => s.name === 'Arlo'), 'transient bot list failure must not drop known bots');
    // Sustained failure past the 5-minute TTL expires retained bots instead of keeping deleted bots forever.
    now += 240000;
    for (let i = 0; i < 6; i++) await reader.refresh();
    const expired = await readHost('mac', duringFail.cursors, {...reader.inputs(), home, vault: join(home, 'vault')});
    assert.equal(expired.bots.some(s => s.name === 'Arlo'), false, 'retained bots must expire after 5-minute TTL');
    // Re-seed bots, then verify a fresh successful empty bots response clears them immediately.
    botsMode = 'ok'; now += 20000;
    for (let i = 0; i < 6; i++) await reader.refresh();
    const restored = await readHost('mac', expired.cursors, {...reader.inputs(), home, vault: join(home, 'vault')});
    assert.ok(restored.bots.some(s => s.name === 'Arlo'), 'recovered bot list must restore bots');
    botsMode = 'empty'; now += 70000;
    for (let i = 0; i < 6; i++) await reader.refresh();
    const cleared = await readHost('mac', restored.cursors, {...reader.inputs(), home, vault: join(home, 'vault')});
    assert.equal(cleared.bots.some(s => s.name === 'Arlo'), false, 'successful empty bot list must clear bots');
  } finally { await rm(home, {recursive: true}); }
});
