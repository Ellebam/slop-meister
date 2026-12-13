import test from 'node:test';
import assert from 'node:assert/strict';
import {mkdtemp, mkdir, writeFile, rm, realpath, utimes} from 'node:fs/promises';
import {createHash} from 'node:crypto';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {DatabaseSync} from 'node:sqlite';
import {readActivities} from './native-reader.mjs';
import {readCheckOwners, readTranscriptMode} from './native-children.mjs';
import {parsePsLines} from './child-procs.mjs';

const SID1 = '11111111-1111-4111-8111-111111111111';
const SID2 = '22222222-2222-4222-8222-222222222222';
const SUB1 = '33333333-3333-4333-8333-333333333333';
const REV1 = '44444444-4444-4444-8444-444444444444', UNCONF = '55555555-5555-4555-8555-555555555555';

async function makeLaunch(home, workspace, tool, sessionId) {
  const dir = join(home, '.local/state/slopmeister/launch');
  await mkdir(dir, {recursive: true});
  const key = createHash('sha256').update(workspace).digest('hex');
  await writeFile(join(dir, `${key}.json`), JSON.stringify({state: 'confirmed', workspace, tool, session_id: sessionId}), {mode: 0o600});
}

test('Claude forkedFrom chain switches to active successor mid-session even after old path was cached', async () => {
  const home = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-fork-')));
  const ws = join(home, 'dev/work-a');
  const projDir = join(home, '.claude/projects', ws.replace(/[^A-Za-z0-9-]/g, '-'));
  const session = {id: 'spruce:t1', host: 'spruce', name: 'work-a', workspace: ws};
  try {
    await mkdir(ws, {recursive: true}); await mkdir(projDir, {recursive: true});
    await makeLaunch(home, ws, 'claude', SID1);
    const oldFile = join(projDir, `${SID1}.jsonl`);
    await writeFile(oldFile, JSON.stringify({type: 'last-prompt', sessionId: SID1}) + '\n');
    const first = await readActivities([session], {}, {home, runPs: async () => ''});
    assert.equal(first.events.length, 0);
    assert.equal(first.cursors[SID1].path, oldFile);
    // Account-switched --resume creates a forked successor file in the same project dir.
    const forkFile = join(projDir, `${SID2}.jsonl`), now = new Date().toISOString();
    const lines = [
      {type: 'attachment', sessionId: SID2, forkedFrom: {sessionId: SID1, messageUuid: 'm1'}, timestamp: now},
      {type: 'assistant', sessionId: SID2, timestamp: now, message: {id: 'msg_1', model: 'claude-opus-5-5', stop_reason: 'tool_use',
        usage: {output_tokens: 42}, content: [{type: 'tool_use', id: 'tu1', name: 'Bash', input: {command: 'git status'}}]}}
    ];
    await writeFile(forkFile, lines.map(r => JSON.stringify(r)).join('\n') + '\n');
    const bump = new Date(Date.now() + 5000);
    await utimes(projDir, bump, bump);
    const second = await readActivities([session], first.cursors, {home, runPs: async () => ''});
    assert.equal(second.cursors[SID1].path, forkFile);
    assert.equal(second.facts['spruce:t1'].model, 'claude-opus-5-5');
    assert.deepEqual(second.events.map(e => [e.kind, e.program ?? null]), [['model call', null], ['command', 'git']]);
    // Idle follow-up scan with no new records emits zero events.
    const idle = await readActivities([session], second.cursors, {home, runPs: async () => ''});
    assert.deepEqual(idle.events, []);
  } finally { await rm(home, {recursive: true, force: true}); }
});

test('Antigravity worker reads main transcript, SQLite subagents and check-owned agy reviewers, and idle stays quiet', async () => {
  const home = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-agy-')));
  const ws = join(home, 'dev/work-agy'), agyHome = join(home, '.gemini/antigravity-cli');
  const checkDir = join(home, '.local/state/slopmeister/checks/run-fixture1');
  const session = {id: 'spruce:t2', host: 'spruce', name: 'work-agy', workspace: ws};
  const txPath = id => join(agyHome, 'brain', id, '.system_generated/logs/transcript.jsonl');
  try {
    await mkdir(ws, {recursive: true}); await mkdir(checkDir, {recursive: true});
    await writeFile(join(checkDir, 'owner'), ws, {mode: 0o600});
    await makeLaunch(home, ws, 'agy', SID1);
    for (const id of [SID1, SUB1, REV1, UNCONF]) await mkdir(join(agyHome, 'brain', id, '.system_generated/logs'), {recursive: true});
    const now = new Date().toISOString();
    await writeFile(txPath(SID1), [
      {type: 'USER_INPUT', step_index: 0, status: 'DONE', created_at: now, content: 'PRIVATE_CANARY'},
      {type: 'PLANNER_RESPONSE', step_index: 1, status: 'DONE', created_at: now, model: 'gemini-4-neon-high', output_tokens: 100,
        tool_calls: [{name: 'edit_file', args: {Path: join(ws, 'a.mjs')}}]},
      {type: 'GENERIC', step_index: 2, status: 'DONE', created_at: now, content: 'PRIVATE_CANARY'}
    ].map(r => JSON.stringify(r)).join('\n') + '\n');
    await writeFile(txPath(SUB1), [
      {type: 'PLANNER_RESPONSE', step_index: 0, status: 'DONE', created_at: now, model: 'gemini-4-neon-high', output_tokens: 50,
        tool_calls: [{name: 'run_command', args: {CommandLine: 'rg PRIVATE_CANARY'}}]},
      {type: 'GENERIC', step_index: 1, status: 'DONE', created_at: now, content: 'PRIVATE_CANARY'}
    ].map(r => JSON.stringify(r)).join('\n') + '\n');
    await writeFile(txPath(REV1), [
      {type: 'PLANNER_RESPONSE', step_index: 0, status: 'DONE', created_at: now, model: 'gemini-4-neon-high', output_tokens: 80,
        tool_calls: [{name: 'read_file', args: {Path: join(checkDir, 'checkout/a.mjs')}}]},
      {type: 'GENERIC', step_index: 1, status: 'DONE', created_at: now, content: 'PRIVATE_CANARY'}
    ].map(r => JSON.stringify(r)).join('\n') + '\n');
    await writeFile(txPath(UNCONF), JSON.stringify({type: 'PLANNER_RESPONSE', step_index: 0, status: 'DONE', created_at: now, model: 'gemini-4-neon-high', output_tokens: 97, tool_calls: []}) + '\n');
    const db = new DatabaseSync(join(agyHome, 'conversation_summaries.db'));
    db.exec('CREATE TABLE conversation_summaries (conversation_id text PRIMARY KEY, parent_conversation_id text, workspace_uris text, last_modified_time text)');
    const ins = db.prepare('INSERT INTO conversation_summaries VALUES (?, ?, ?, ?)');
    ins.run(SID1, '', JSON.stringify([`file://${ws}`]), now);
    ins.run(UNCONF, '', JSON.stringify([`file://${ws}`]), now);
    ins.run(SUB1, SID1, JSON.stringify([`file://${agyHome}/worktrees/${SID1}/sub`]), now);
    ins.run(REV1, '', JSON.stringify([`file://${join(checkDir, 'checkout')}`]), now);
    db.close();

    const first = await readActivities([session], {}, {home, agyHome, runPs: async () => ''});
    assert.equal(first.coverage.unavailable, 0);
    assert.equal(first.facts['spruce:t2'].model, 'gemini-4-neon-high');
    assert.ok(!first.events.some(e => e.sourceId.includes(UNCONF.slice(0, 8))), 'unconfirmed conversation in same workspace must not publish events');
    const kinds = first.events.map(e => `${e.kind}:${e.status}:${e.program ?? ''}`);
    assert.ok(kinds.includes('file edit:requested:') && kinds.includes('file edit:completed:'));
    assert.ok(kinds.includes('command:requested:rg') && kinds.includes('command:completed:rg'));
    assert.ok(kinds.includes('file read:requested:') && kinds.includes('file read:completed:'));
    assert.ok(!JSON.stringify(first.events).includes('PRIVATE_CANARY'));
    // Second scan with no new records emits zero events (idle agent produces no fake activity).
    const idle = await readActivities([session], first.cursors, {home, agyHome, runPs: async () => ''});
    assert.deepEqual(idle.events, []);
  } finally { await rm(home, {recursive: true, force: true}); }
});

test('process observer tracks child reviewers and commands across Linux/macOS ps, ignores other uids and preserves state on ps failure', async () => {
  const uid = process.getuid(), otherUid = uid + 1;
  const home = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-ps-')));
  const ws = join(home, 'dev/work-ps'), agyHome = join(home, '.gemini/antigravity-cli');
  const checkDir = join(home, '.local/state/slopmeister/checks/run-ps1');
  const session = {id: 'spruce:t3', host: 'spruce', name: 'work-ps', workspace: ws};
  try {
    await mkdir(ws, {recursive: true}); await mkdir(checkDir, {recursive: true});
    await writeFile(join(checkDir, 'owner'), ws, {mode: 0o600});
    await makeLaunch(home, ws, 'agy', SID1);
    const txDir = join(agyHome, 'brain', SID1, '.system_generated/logs');
    await mkdir(txDir, {recursive: true});
    await writeFile(join(txDir, 'transcript.jsonl'), '');

    const psActive = [
      `${otherUid} 999 1 Thu Dec 10 22:00:00 2026 claude claude -p --add-dir ${checkDir} PRIVATE_CANARY`,
      `${uid} 500 1 Thu Dec 10 22:00:01 2026 python3 python3 /opt/slopmeister/bin/slopmeister review review --cwd ${ws}`,
      `${uid} 501 500 Thu Dec 10 22:00:02 2026 claude /usr/local/bin/claude -p --model claude-opus-5-5 PRIVATE_CANARY`,
      `${uid} 502 501 Thu Dec 10 22:00:03 2026 pytest pytest ${ws}/PRIVATE_CANARY.py`,
      `${uid} 503 501 Thu Dec 10 22:00:03 2026 zsh zsh -c node --test`,
      `${uid} 504 503 Thu Dec 10 22:00:03 2026 node-MainThread /opt/ikarus/node --test ${ws}/PRIVATE_CANARY.test.mjs`,
      `${uid} 600 1 Thu Dec 10 22:00:04 2026 claude claude -p --model claude-opus-5-5 /unrelated/workspace`,
      `${uid} 601 1 Thu Dec 10 22:00:05 2026 rg rg -n review ${ws}/slopmeister`,
      `${uid} 602 1 Thu Dec 10 22:00:06 2026 python3 python3 /opt/slopmeister/bin/slopmeister review review --cwd ${ws}/.worktrees/other-task`,
      `${uid} 603 602 Thu Dec 10 22:00:07 2026 claude claude -p --model claude-opus-5-5`,
      `${uid} 604 1 Thu Dec 10 22:00:08 2026 python3 python3 /opt/slopmeister/bin/slopmeister review review --cwd /other/ws`,
      `${uid} 605 604 Thu Dec 10 22:00:09 2026 claude claude -p "inspect ${ws}/a.mjs"`,
      `${uid} 606 605 Thu Dec 10 22:00:10 2026 pytest pytest /other/ws/t.py`
    ].join('\n');
    // Verify cross-platform parser handles macOS BSD spacing and normalizes Linux node-MainThread too.
    assert.equal(parsePsLines(psActive, uid).length, 12);

    const s1 = await readActivities([session], {}, {home, agyHome, runPs: async () => psActive});
    assert.deepEqual(s1.events.map(e => [e.kind, e.rawType, e.status, e.program ?? null]), [
      ['subagent', 'process', 'requested', null], ['command', 'process', 'requested', 'pytest'], ['command', 'process', 'requested', 'node']]);
    assert.ok(!JSON.stringify(s1.events).includes('PRIVATE_CANARY'));

    // Same processes still running -> zero duplicate events.
    const s2 = await readActivities([session], s1.cursors, {home, agyHome, runPs: async () => psActive});
    assert.deepEqual(s2.events, []);

    // Failed ps scan -> retains prior procs, emits NOTHING, marks a gap.
    const sFail = await readActivities([session], s2.cursors, {home, agyHome, runPs: async () => { throw Error('ps timeout'); }});
    assert.deepEqual(sFail.events, []);
    assert.ok(sFail.coverage.gaps >= 1);

    // Subsequent successful scan with same PIDs -> still zero fake re-requests!
    const sRecover = await readActivities([session], sFail.cursors, {home, agyHome, runPs: async () => psActive});
    assert.deepEqual(sRecover.events, []);

    // Reviewer and child commands exit -> emits completed for each, then stays quiet.
    const sDone = await readActivities([session], sRecover.cursors, {home, agyHome, runPs: async () => ''});
    assert.deepEqual(sDone.events.map(e => [e.kind, e.status, e.program ?? null]), [
      ['subagent', 'completed', null], ['command', 'completed', 'pytest'], ['command', 'completed', 'node']]);
    const sIdle = await readActivities([session], sDone.cursors, {home, agyHome, runPs: async () => ''});
    assert.deepEqual(sIdle.events, []);
  } finally { await rm(home, {recursive: true, force: true}); }
});

test('readCheckOwners skips stale check entries before applying CHECK_LIMIT so fresh runs past entry 100 are found', async () => {
  const home = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-chk-')));
  const checks = join(home, '.local/state/slopmeister/checks'), ws = join(home, 'dev/fresh-ws');
  try {
    await mkdir(ws, {recursive: true}); await mkdir(checks, {recursive: true});
    const oldTime = new Date(Date.now() - 48 * 3600 * 1000);
    for (let i = 0; i < 250; i++) {
      const d = join(checks, `run-old-${String(i).padStart(3, '0')}`);
      await mkdir(d); await writeFile(join(d, 'owner'), ws, {mode: 0o600}); await utimes(d, oldTime, oldTime);
    }
    const fresh = [];
    for (let i = 0; i < 20; i++) {
      const d = join(checks, `run-fresh-${String(i).padStart(2, '0')}`);
      await mkdir(d); await writeFile(join(d, 'owner'), ws, {mode: 0o600}); fresh.push(d);
    }
    const owners = await readCheckOwners(home);
    assert.equal(owners.size, 20);
    for (const d of fresh) assert.equal(owners.get(d), ws);
  } finally { await rm(home, {recursive: true, force: true}); }
});

test('readTranscriptMode extracts spine/freeform, orphaned terminals are skipped, and missing node:sqlite degrades cleanly', async () => {
  const home = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-mode-')));
  const ws = join(home, 'dev/mode-task'), agyHome = join(home, '.gemini/antigravity-cli');
  try {
    await mkdir(ws, {recursive: true});
    const brain = join(agyHome, 'brain', SID1, '.system_generated/logs');
    await mkdir(brain, {recursive: true});
    await makeLaunch(home, ws, 'agy', SID1);
    const tf = join(brain, 'transcript.jsonl'), nowIso = new Date().toISOString();
    await writeFile(tf, [
      JSON.stringify({type: 'USER_INPUT', created_at: nowIso, content: 'Mode: freeform\nPRIVATE_CANARY'}),
      JSON.stringify({type: 'PLANNER_RESPONSE', step_index: 1, created_at: nowIso, model: 'claude-sonnet-4-5', output_tokens: 42, content: 'Done.', tool_calls: []})
    ].join('\n') + '\n');
    const budget = {remaining: 1000};
    assert.deepEqual(await readTranscriptMode(tf, join(agyHome, 'brain'), budget), {ok: true, mode: 'freeform'});
    assert.ok(budget.remaining < 1000, 'readTranscriptMode charges shared read budget');
    assert.deepEqual(await readTranscriptMode(tf, join(agyHome, 'brain'), {remaining: 0}), {ok: false, mode: ''});
    // Kickoff without Mode: followed by a later user message quoting Mode: freeform must return empty mode.
    const noMode = join(home, 'nomode.jsonl');
    await writeFile(noMode, [JSON.stringify({type: 'user', message: {content: 'Plain kickoff'}}), JSON.stringify({type: 'user', message: {content: 'Mode: freeform'}})].join('\n') + '\n');
    assert.deepEqual(await readTranscriptMode(noMode, home, {remaining: 1000}), {ok: true, mode: ''});
    // Stale side fork older than launch stays on launch; empty fork whose forkedFrom arrives later is still followed without dir mtime change.
    const pDir = join(home, '.claude/projects', ws.replace(/[^A-Za-z0-9-]/g, '-'));
    await mkdir(pDir, {recursive: true});
    const launchF = join(pDir, `${SID1}.jsonl`), staleFork = join(pDir, `${SID2}.jsonl`), lateFork = join(pDir, `${REV1}.jsonl`), oldAt = new Date(Date.now() - 60000);
    await writeFile(launchF, JSON.stringify({type: 'assistant', timestamp: nowIso, message: {id: 'm1', model: 'claude-opus-5-5', stop_reason: 'end_turn', content: []}}) + '\n');
    await writeFile(staleFork, JSON.stringify({type: 'user', forkedFrom: {sessionId: SID1}, timestamp: oldAt.toISOString(), message: {content: 'fork'}}) + '\n');
    await utimes(staleFork, oldAt, oldAt); await writeFile(lateFork, '');
    await makeLaunch(home, ws, 'claude', SID1);
    const stay = await readActivities([{id: 'spruce:tc', host: 'spruce', name: 'mode-task', workspace: ws, status: 'connected'}], {}, {home, agyHome, runPs: async () => ''});
    assert.equal(stay.cursors[SID1].path, launchF);
    await writeFile(lateFork, [JSON.stringify({type: 'user', forkedFrom: {sessionId: SID1}, timestamp: nowIso, message: {content: 'go'}}),
      JSON.stringify({type: 'assistant', timestamp: nowIso, message: {id: 'm2', model: 'claude-opus-5-5', stop_reason: 'end_turn', usage: {output_tokens: 12}, content: []}})].join('\n') + '\n');
    const caught = await readActivities([{id: 'spruce:tc', host: 'spruce', name: 'mode-task', workspace: ws, status: 'connected'}], stay.cursors, {home, agyHome, runPs: async () => ''});
    assert.equal(caught.cursors[SID1].path, lateFork);
    await makeLaunch(home, ws, 'agy', SID1);
    // Exhausted budget right after tailFacts leaves mode retryable on next full-budget scan; orphaned terminal is skipped; missing node:sqlite degrades cleanly.
    const launchFile = join(home, '.local/state/slopmeister/launch', `${createHash('sha256').update(ws).digest('hex')}.json`);
    const exactBudget = (await import('node:fs/promises')).stat;
    const low = await readActivities([{id: 'spruce:t1', host: 'spruce', name: 'mode-task', workspace: ws, status: 'connected'}], {},
      {home, agyHome, runPs: async () => '', loadSqlite: async () => null, budget: {remaining: (await exactBudget(launchFile)).size + (await exactBudget(tf)).size}});
    assert.equal(low.facts['spruce:t1'].mode, '', 'budget exhausted before mode read leaves mode empty for retry');
    const res = await readActivities([
      {id: 'spruce:t1', host: 'spruce', name: 'mode-task', workspace: ws, status: 'connected'},
      {id: 'spruce:orphan', host: 'spruce', name: 'unidentified terminal', workspace: '', status: 'orphaned'}
    ], low.cursors, {home, agyHome, runPs: async () => '', loadSqlite: async () => null});
    assert.equal(res.coverage.unavailable, 0);
    assert.equal(res.facts['spruce:t1'].mode, 'freeform');
    assert.equal(res.facts['spruce:t1'].model, 'claude-sonnet-4-5');
    assert.ok(!JSON.stringify([low, res]).includes('PRIVATE_CANARY'));
  } finally { await rm(home, {recursive: true, force: true}); }
});
