import test from 'node:test';
import assert from 'node:assert/strict';
import {mkdtemp, mkdir, writeFile, rm, realpath} from 'node:fs/promises';
import {createHash} from 'node:crypto';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {readActivities} from './native-reader.mjs';
import {readTranscriptMode} from './native-children.mjs';
import {optionPaths} from './child-procs.mjs';

const SID1 = '11111111-1111-4111-8111-111111111111';
const SID2 = '22222222-2222-4222-8222-222222222222';

async function makeLaunch(home, workspace, tool, sessionId) {
  const dir = join(home, '.local/state/slopmeister/launch');
  await mkdir(dir, {recursive: true});
  const key = createHash('sha256').update(workspace).digest('hex');
  await writeFile(join(dir, `${key}.json`), JSON.stringify({state: 'confirmed', workspace, tool, session_id: sessionId}), {mode: 0o600});
}

test('optionPaths ignores flags inside prose prompts and wrapped review keeps wrapper identity across child CLI lifecycle', async () => {
  const uid = process.getuid(), home = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-cp-')));
  const ws = join(home, 'dev/work-cp'), agyHome = join(home, '.gemini/antigravity-cli');
  const session = {id: 'spruce:t1', host: 'spruce', name: 'work-cp', workspace: ws, status: 'connected'};
  assert.deepEqual(optionPaths(['claude', '-p', '--model', 'opus', `Review --cwd ${ws} and --add-dir ${ws}`]), []);
  assert.deepEqual(optionPaths(['python3', '/opt/slopmeister/bin/slopmeister', 'review', 'review', '--cwd', ws]), [ws]);
  assert.deepEqual(optionPaths(['codex', 'exec', '-s', 'read-only', '-C', ws, 'check']), [ws]);
  assert.deepEqual(optionPaths(['codex', 'exec', '--sandbox', 'workspace-write', '-C', ws, 'check']), [ws]);
  assert.deepEqual(optionPaths(['codex', 'exec', '-s', 'read-only', `Review -C ${ws}`]), []);
  try {
    await mkdir(join(agyHome, 'brain', SID1, '.system_generated/logs'), {recursive: true});
    await mkdir(ws, {recursive: true});
    await makeLaunch(home, ws, 'agy', SID1);
    await writeFile(join(agyHome, 'brain', SID1, '.system_generated/logs/transcript.jsonl'), '');

    // Prompt containing `--cwd <ws>` must never attribute an unrelated reviewer on Linux (/proc cmdline) OR macOS (flattened ps string).
    const psPrompt = `${uid} 700 1 Thu Dec 10 22:00:00 2026 claude claude -p --model opus Review --cwd ${ws}`;
    const sPrompt = await readActivities([session], {}, {home, agyHome, runPs: async () => psPrompt,
      readArgv: async () => ['claude', '-p', '--model', 'opus', `Review --cwd ${ws}`]});
    assert.deepEqual(sPrompt.events, []);
    const sPromptFlat = await readActivities([session], {}, {home, agyHome, runPs: async () => psPrompt});
    assert.deepEqual(sPromptFlat.events, []);

    // Wrapped review lifecycle: scan 1 sees wrapper preparing, scan 2 sees wrapper + claude -p + pytest, scan 3 sees wrapper finishing, scan 4 sees exit.
    const wLine = `${uid} 500 1 Thu Dec 10 22:00:01 2026 python3 python3 /opt/slopmeister/bin/slopmeister review review --cwd ${ws}`;
    const cLine = `${uid} 501 500 Thu Dec 10 22:00:02 2026 claude /usr/local/bin/claude -p --model opus`;
    const tLine = `${uid} 502 501 Thu Dec 10 22:00:03 2026 pytest pytest ${ws}/t.py`;
    const s1 = await readActivities([session], {}, {home, agyHome, runPs: async () => wLine});
    assert.deepEqual(s1.events.map(e => [e.kind, e.status, e.program ?? null]), [['subagent', 'requested', null]]);
    const wrapId = s1.events[0].id;
    const s2 = await readActivities([session], s1.cursors, {home, agyHome, runPs: async () => [wLine, cLine, tLine].join('\n')});
    assert.deepEqual(s2.events.map(e => [e.kind, e.status, e.program ?? null]), [['command', 'requested', 'pytest']]);
    const s3 = await readActivities([session], s2.cursors, {home, agyHome, runPs: async () => wLine});
    assert.deepEqual(s3.events.map(e => [e.kind, e.status, e.program ?? null]), [['command', 'completed', 'pytest']]);
    const s4 = await readActivities([session], s3.cursors, {home, agyHome, runPs: async () => ''});
    assert.deepEqual(s4.events.map(e => [e.id, e.kind, e.status]), [[wrapId, 'subagent', 'completed']]);

    // Codex reviewer with `-s read-only -C <ws>` is attributed to its session and completes cleanly on exit.
    const xLine = `${uid} 610 1 Thu Dec 10 22:00:05 2026 codex codex exec -s read-only -C ${ws} "check"`;
    const sx1 = await readActivities([session], s4.cursors, {home, agyHome, runPs: async () => xLine,
      readArgv: async () => ['codex', 'exec', '-s', 'read-only', '-C', ws, 'check']});
    assert.deepEqual(sx1.events.map(e => [e.kind, e.status, e.program ?? null]), [['subagent', 'requested', null]]);
    const sx2 = await readActivities([session], sx1.cursors, {home, agyHome, runPs: async () => ''});
    assert.deepEqual(sx2.events.map(e => [e.id, e.kind, e.status]), [[sx1.events[0].id, 'subagent', 'completed']]);
  } finally { await rm(home, {recursive: true, force: true}); }
});

test('fork discovery retries after budget exhaustion and mode discovery retries until first user record arrives', async () => {
  const home = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-fb-')));
  const ws = join(home, 'dev/work-fb'), pDir = join(home, '.claude/projects', ws.replace(/[^A-Za-z0-9-]/g, '-'));
  const session = {id: 'spruce:t1', host: 'spruce', name: 'work-fb', workspace: ws, status: 'connected'};
  const nowIso = new Date().toISOString();
  try {
    await mkdir(ws, {recursive: true}); await mkdir(pDir, {recursive: true});
    await makeLaunch(home, ws, 'claude', SID1);
    const launchF = join(pDir, `${SID1}.jsonl`), forkF = join(pDir, `${SID2}.jsonl`);
    await writeFile(launchF, JSON.stringify({type: 'assistant', timestamp: nowIso, message: {id: 'm0', model: 'claude-opus-5-5', stop_reason: 'end_turn', content: []}}) + '\n');
    // Fork already > 16 KiB with forkedFrom header on line 1 so it stays off pendingForks, yet exhausted budget must prevent caching dirMtime.
    const bigPad = 'x'.repeat(17000);
    await writeFile(forkF, [JSON.stringify({type: 'system', forkedFrom: {sessionId: SID1}, timestamp: nowIso}), JSON.stringify({type: 'system', pad: bigPad})].join('\n') + '\n');
    const launchBytes = (await import('node:fs/promises')).stat;
    const launchKey = join(home, '.local/state/slopmeister/launch', `${createHash('sha256').update(ws).digest('hex')}.json`);
    const sLow = await readActivities([session], {}, {home, runPs: async () => '', budget: {remaining: (await launchBytes(launchKey)).size + 100}});
    assert.equal(sLow.cursors[SID1]?.dirMtime, undefined, 'budget-cut fork scan must not cache dirMtime');
    const sFull = await readActivities([session], sLow.cursors, {home, runPs: async () => ''});
    assert.equal(sFull.cursors[SID1].path, forkF, 'full-budget scan retries and switches to >16 KiB fork');

    // Early transcript below FORK_HEAD with no user record yet stays retryable until the first user record declares Mode: freeform.
    const earlyF = join(pDir, 'early.jsonl');
    await writeFile(earlyF, JSON.stringify({type: 'system', timestamp: nowIso}) + '\n');
    assert.deepEqual(await readTranscriptMode(earlyF, pDir, {remaining: 32768}), {ok: false, mode: ''});
    await writeFile(earlyF, [JSON.stringify({type: 'system', timestamp: nowIso}), JSON.stringify({type: 'user', message: {content: 'Mode: freeform'}})].join('\n') + '\n');
    assert.deepEqual(await readTranscriptMode(earlyF, pDir, {remaining: 32768}), {ok: true, mode: 'freeform'});
  } finally { await rm(home, {recursive: true, force: true}); }
});
