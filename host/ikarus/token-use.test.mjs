import test from 'node:test';
import assert from 'node:assert/strict';
import {mkdtemp, mkdir, writeFile, appendFile, chmod, rm, realpath, symlink, utimes} from 'node:fs/promises';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {createHash} from 'node:crypto';
import {createTokenCache, readSessionTokens, extractCodexCwd} from './token-reader.mjs';
import {collectOnce} from './collect.mjs';
import {validateSnapshot, SNAPSHOT_VERSION} from './snapshot.mjs';
import {LiveState} from './live-state.mjs';

const U1 = '11111111-1111-4111-8111-111111111111', U2 = '22222222-2222-4222-8222-222222222222', U3 = '33333333-3333-4333-8333-333333333333';
const U4 = '44444444-4444-4444-8444-444444444444', U5 = '55555555-5555-4555-8555-555555555555', U6 = '66666666-6666-4666-8666-666666666666';
const CANARY = 'SECRET_MESSAGE_CANARY_987654';
const enc = p => p.replace(/[^A-Za-z0-9-]/g, '-'), sha = s => createHash('sha256').update(s).digest('hex');

async function makeEnv() {
  const home = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-tok-'))), ws = join(home, 'work/task-a');
  const claudeHome = join(home, '.claude'), codexHome = join(home, '.codex'), agyHome = join(home, '.gemini/antigravity-cli'), botHome = join(home, '.orca/bots');
  for (const d of [ws, join(home, '.local/state/slopmeister/launch'), join(home, '.local/state/slopmeister/checks'), join(claudeHome, 'projects', enc(ws)), join(codexHome, 'sessions'), join(agyHome, 'brain'), botHome]) await mkdir(d, {recursive: true});
  return {home, ws, claudeHome, codexHome, agyHome, botHome, cleanup: () => rm(home, {recursive: true, force: true})};
}

const claudeLine = (id, u, extra = {}) => JSON.stringify({type: 'assistant', timestamp: '2026-12-12T10:00:00Z', message: {id, model: 'claude-opus-4', usage: u, content: [{type: 'text', text: CANARY}]}, ...extra});
const codexLines = (cwd, tot, pad = 5000) => `${JSON.stringify({timestamp: '2026-12-12T10:00:00Z', type: 'session_meta', payload: {id: U3, cwd, instructions: CANARY + 'x'.repeat(pad)}})}\n${JSON.stringify({timestamp: '2026-12-12T10:05:00Z', type: 'event_msg', payload: {type: 'token_count', info: {total_token_usage: {input_tokens: tot - 500, cached_input_tokens: 1000, output_tokens: 500, total_tokens: tot}}}})}\n`;

async function makeAgyDb(agyHome, rows) {
  const sqlite = await import('node:sqlite'), db = new sqlite.DatabaseSync(join(agyHome, 'conversation_summaries.db'));
  db.exec('CREATE TABLE IF NOT EXISTS conversation_summaries (conversation_id TEXT PRIMARY KEY, parent_conversation_id TEXT, workspace_uris TEXT, last_modified_time TEXT)');
  const stmt = db.prepare('INSERT OR REPLACE INTO conversation_summaries VALUES (?, ?, ?, ?)');
  for (const r of rows) stmt.run(r.id, r.parent || '', JSON.stringify(r.uris || []), r.at || '2026-12-12 10:00:00');
  db.close();
}

test('extractCodexCwd parses >4KiB line 1 and fails closed on malformed heads', () => {
  const longLine = JSON.stringify({timestamp: '2026-12-12T10:00:00Z', type: 'session_meta', payload: {id: U3, cwd: '/tmp/ws/one', pad: 'a'.repeat(16000)}});
  assert.equal(extractCodexCwd(longLine.slice(0, 4096)), '/tmp/ws/one');
  assert.equal(extractCodexCwd('{"type":"other","payload":{"cwd":"/tmp/no"}}'), null);
  assert.equal(extractCodexCwd('{"type":"session_meta","payload":{"cwd":"/tmp/cut'), null);
});

test('aggregates multi-tool worktree (>7d Codex, cross-file Claude dedup, row-205 Agy + reviewer), resumes bot log, and caches steady state', async () => {
  const env = await makeEnv();
  try {
    const cDir = join(env.claudeHome, 'projects', enc(env.ws)), now = Date.parse('2026-12-12T12:00:00Z');
    await writeFile(join(cDir, `${U1}.jsonl`), [claudeLine('msg_shared', {input_tokens: 10, output_tokens: 90, cache_creation_input_tokens: 200, cache_read_input_tokens: 700}, {apiBlockIndex: 0}), claudeLine('msg_shared', {input_tokens: 10, output_tokens: 90, cache_creation_input_tokens: 200, cache_read_input_tokens: 700}, {apiBlockIndex: 1}), claudeLine('msg_a', {input_tokens: 50, output_tokens: 150, cache_creation_input_tokens: 0, cache_read_input_tokens: 300})].join('\n') + '\n');
    await writeFile(join(cDir, `${U2}.jsonl`), [claudeLine('msg_shared', {input_tokens: 10, output_tokens: 90, cache_creation_input_tokens: 200, cache_read_input_tokens: 700}), claudeLine('msg_b', {input_tokens: 20, output_tokens: 80, cache_creation_input_tokens: 100, cache_read_input_tokens: 0})].join('\n') + '\n');
    await mkdir(join(cDir, U1, 'subagents'), {recursive: true});
    await writeFile(join(cDir, U1, 'subagents', 'agent-sub1.jsonl'), claudeLine('msg_sub', {input_tokens: 30, output_tokens: 70, cache_creation_input_tokens: 0, cache_read_input_tokens: 0}) + '\n');

    // Codex file from >7 days ago (2026-12-01) with >4KiB line 1 must not expire.
    const codexDir = join(env.codexHome, 'sessions/2026/12/01'); await mkdir(codexDir, {recursive: true});
    await writeFile(join(codexDir, `rollout-2026-12-01-${U3}.jsonl`), codexLines(env.ws, 45000, 6000));

    // Antigravity: row-205 child + reviewer whose owner file appears AFTER first scan (Finding 4).
    const checkDir = join(env.home, '.local/state/slopmeister/checks/run-rev1'); await mkdir(checkDir, {recursive: true});
    const filler = Array.from({length: 205}, (_, i) => ({id: `00000000-0000-4000-8000-${String(i).padStart(12, '0')}`, uris: ['file:///other'], at: `2026-12-12 11:${String(i % 60).padStart(2, '0')}:00`}));
    await makeAgyDb(env.agyHome, [...filler, {id: U4, uris: [`file://${env.ws}`], at: '2026-12-12 08:00:00'}, {id: U5, parent: U4, uris: [], at: '2026-12-12 07:00:00'}, {id: U6, uris: [`file://${checkDir}`], at: '2026-12-12 06:00:00'}]);
    for (const [id, lines] of [
      [U4, [JSON.stringify({type: 'PLANNER_RESPONSE', step_index: 0, created_at: '2026-12-12T08:00:00Z', input_tokens: 1000, cache_read_tokens: 2000, output_tokens: 100, content: CANARY}), JSON.stringify({type: 'PLANNER_RESPONSE', step_index: 0, created_at: '2026-12-12T08:00:01Z', input_tokens: 1000, cache_read_tokens: 2000, output_tokens: 100, content: CANARY})]],
      [U5, [JSON.stringify({type: 'PLANNER_RESPONSE', step_index: 0, created_at: '2026-12-12T07:00:00Z', input_tokens: 400, cache_read_tokens: 500, output_tokens: 100, content: CANARY})]],
      [U6, [JSON.stringify({type: 'PLANNER_RESPONSE', step_index: 0, created_at: '2026-12-12T06:00:00Z', input_tokens: 300, cache_read_tokens: 100, output_tokens: 50, content: CANARY})]],
    ]) { await mkdir(join(env.agyHome, 'brain', id, '.system_generated/logs'), {recursive: true}); await writeFile(join(env.agyHome, 'brain', id, '.system_generated/logs/transcript.jsonl'), lines.join('\n') + '\n'); }

    // Local bot Arlo: newest file picked, then older file resumed without changing dir mtime (Finding 5).
    const botDir = join(env.botHome, 'arlo'), botProject = join(env.claudeHome, 'projects', enc(botDir));
    await mkdir(botDir, {recursive: true}); await mkdir(botProject, {recursive: true});
    const oldBot = join(botProject, `${U1}.jsonl`), newBot = join(botProject, `${U2}.jsonl`);
    await writeFile(oldBot, claudeLine('msg_old', {input_tokens: 40, output_tokens: 0, cache_creation_input_tokens: 0, cache_read_input_tokens: 0}) + '\n');
    await writeFile(newBot, claudeLine('msg_bot', {input_tokens: 100, output_tokens: 0, cache_creation_input_tokens: 0, cache_read_input_tokens: 0}) + '\n');
    await utimes(oldBot, new Date(now - 3600_000), new Date(now - 3600_000)); await utimes(newBot, new Date(now - 1000), new Date(now - 1000));

    const cache = createTokenCache(), sessions = [{id: 'mac:term-1', workspace: env.ws, tool: 'Claude Code', status: 'connected', nativeId: U1}];
    const bots = {bots: [{name: 'Arlo', agent: 'claude', paused: false}, {name: 'EmptyBot', agent: 'claude', paused: false}]};
    const r1 = await readSessionTokens(sessions, bots, {...env, now, tokenCache: cache});
    assert.deepEqual(r1.sessions.get('mac:term-1'), {claude: 1800, codex: 45000, antigravity: 4100});
    assert.deepEqual(r1.bots.get('Arlo'), {claude: 100}); assert.equal(r1.bots.has('EmptyBot'), false);

    // Owner file created after first scan resolves reviewer on warm cache; bot resuming older file updates bot total.
    await writeFile(join(checkDir, 'owner'), env.ws + '\n');
    await appendFile(oldBot, claudeLine('msg_old2', {input_tokens: 200, output_tokens: 0, cache_creation_input_tokens: 0, cache_read_input_tokens: 0}) + '\n');
    await utimes(oldBot, new Date(now + 5000), new Date(now + 5000));
    const r2 = await readSessionTokens(sessions, bots, {...env, now, tokenCache: cache});
    assert.deepEqual(r2.sessions.get('mac:term-1'), {claude: 1800, codex: 45000, antigravity: 4550});
    assert.deepEqual(r2.bots.get('Arlo'), {claude: 240});

    // Steady state reads 0 bytes.
    const r3 = await readSessionTokens(sessions, bots, {...env, now, tokenCache: cache});
    assert.equal(r3.bytesRead, 0);

    // Warm cache fails closed on DB permission loss (Finding 3) and unreadable owner file (Finding 4).
    const dbFile = join(env.agyHome, 'conversation_summaries.db');
    await chmod(dbFile, 0o000);
    try {
      const rBadDb = await readSessionTokens(sessions, bots, {...env, now, tokenCache: cache});
      assert.equal(rBadDb.sessions.has('mac:term-1'), false, 'warm cache must fail closed on DB chmod 000');
    } finally { await chmod(dbFile, 0o600); }
    const checkDir2 = join(env.home, '.local/state/slopmeister/checks/run-rev2'); await mkdir(checkDir2, {recursive: true});
    const badOwner = join(checkDir2, 'owner'); await writeFile(badOwner, env.ws + '\n'); await chmod(badOwner, 0o000);
    try {
      const rBadOwn = await readSessionTokens(sessions, bots, {...env, now, tokenCache: cache});
      assert.equal(rBadOwn.sessions.has('mac:term-1'), false, 'unreadable owner file must fail closed');
    } finally { await chmod(badOwner, 0o600); }
  } finally { await env.cleanup(); }
});

test('handles split writes, >1MiB usage records, negative Codex tail caching (no starvation), catch-up, and symlinks', async () => {
  const env = await makeEnv();
  try {
    const cDir = join(env.claudeHome, 'projects', enc(env.ws)), f1 = join(cDir, `${U1}.jsonl`);
    const s1 = [{id: 'mac:t1', workspace: env.ws, tool: 'Claude Code', status: 'connected', nativeId: U1}];

    // Split write before "usage" must not consume prefix (Finding 1a).
    const full = claudeLine('msg_split', {input_tokens: 200, output_tokens: 0, cache_creation_input_tokens: 0, cache_read_input_tokens: 0}) + '\n';
    const splitAt = full.indexOf('"usage"') - 5;
    await writeFile(f1, claudeLine('msg_1', {input_tokens: 100, output_tokens: 0, cache_creation_input_tokens: 0, cache_read_input_tokens: 0}) + '\n' + full.slice(0, splitAt));
    const splitCache = createTokenCache();
    assert.equal((await readSessionTokens(s1, null, {...env, tokenCache: splitCache})).sessions.has('mac:t1'), false);
    await appendFile(f1, full.slice(splitAt));
    assert.deepEqual((await readSessionTokens(s1, null, {...env, tokenCache: splitCache})).sessions.get('mac:t1'), {claude: 300});

    // Oversized (>1MiB) valid assistant usage record fails closed (Finding 1b).
    const bigLine = JSON.stringify({type: 'assistant', message: {id: 'msg_big', usage: {input_tokens: 400, output_tokens: 0}, content: [{type: 'text', text: 'a'.repeat(1049000)}]}}) + '\n';
    await writeFile(f1, claudeLine('msg_1', {input_tokens: 100, output_tokens: 0, cache_creation_input_tokens: 0, cache_read_input_tokens: 0}) + '\n' + bigLine);
    assert.equal((await readSessionTokens(s1, null, {...env, tokenCache: createTokenCache()})).sessions.has('mac:t1'), false);

    // Partial catch-up under small budget omits tokenUse until complete.
    await writeFile(f1, Array.from({length: 40}, (_, i) => claudeLine(`msg_${i}`, {input_tokens: 10, output_tokens: 90, cache_creation_input_tokens: 0, cache_read_input_tokens: 0})).join('\n') + '\n');
    const cCache = createTokenCache();
    let res = await readSessionTokens(s1, null, {...env, tokenCache: cCache, tokenScanBudget: 1024});
    assert.equal(res.sessions.has('mac:t1'), false);
    for (let i = 0; i < 30 && !res.sessions.has('mac:t1'); i++) res = await readSessionTokens(s1, null, {...env, tokenCache: cCache, tokenScanBudget: 1024});
    assert.deepEqual(res.sessions.get('mac:t1'), {claude: 4000});

    // Negative Codex tail (>256KiB) cached at 0 B without starving later workers; small complete zero-count Codex log counts as 0; broken/unfinished small Codex log fails closed.
    const ws2 = join(env.home, 'work/task-b'), cDir2 = join(env.claudeHome, 'projects', enc(ws2));
    await mkdir(ws2, {recursive: true}); await mkdir(cDir2, {recursive: true});
    await writeFile(join(cDir2, `${U2}.jsonl`), claudeLine('msg_ok', {input_tokens: 100, output_tokens: 0, cache_creation_input_tokens: 0, cache_read_input_tokens: 0}) + '\n');
    const codexDir = join(env.codexHome, 'sessions/2026/12/12'); await mkdir(codexDir, {recursive: true});
    await writeFile(join(codexDir, `rollout-2026-12-12-${U3}.jsonl`), JSON.stringify({timestamp: '2026-12-12T10:00:00Z', type: 'session_meta', payload: {id: U3, cwd: env.ws}}) + '\n' + ' '.repeat(300000) + '\n');
    const smallCodex = join(codexDir, `rollout-2026-12-12-${U5}.jsonl`);
    await writeFile(smallCodex, JSON.stringify({timestamp: '2026-12-12T10:00:00Z', type: 'session_meta', payload: {id: U5, cwd: ws2}}) + '\n');
    const tailCache = createTokenCache(), pair = [s1[0], {id: 'mac:t2', workspace: ws2, tool: 'Claude Code', status: 'connected', nativeId: U2}];
    const t1 = await readSessionTokens(pair, null, {...env, tokenCache: tailCache});
    assert.equal(t1.sessions.has('mac:t1'), false, '>256KiB Codex without token_count fails closed');
    assert.deepEqual(t1.sessions.get('mac:t2'), {claude: 100}, 'small complete zero-count Codex log must not hide worktree totals');
    const t2 = await readSessionTokens(pair, null, {...env, tokenCache: tailCache});
    assert.equal(t2.bytesRead, 0, 'negative Codex tail must be cached at 0 bytes'); assert.deepEqual(t2.sessions.get('mac:t2'), {claude: 100});
    await appendFile(smallCodex, '{"broken"');
    assert.equal((await readSessionTokens([pair[1]], null, {...env, tokenCache: tailCache})).sessions.has('mac:t2'), false, 'unfinished/broken small Codex log must fail closed');
    await rm(smallCodex);

    // Symlink in Claude project dir fails closed.
    const outside = join(env.home, 'outside.jsonl'); await writeFile(outside, claudeLine('msg_ext', {input_tokens: 500, output_tokens: 0, cache_creation_input_tokens: 0, cache_read_input_tokens: 0}) + '\n');
    await symlink(outside, join(cDir2, `${U4}.jsonl`));
    assert.equal((await readSessionTokens([pair[1]], null, {...env, tokenCache: createTokenCache()})).sessions.has('mac:t2'), false);
  } finally { await env.cleanup(); }
});

test('collectOnce keeps live-event priority, exports zero message text, and validateSnapshot enforces strict integer allowlist', async () => {
  const env = await makeEnv(), prevHost = process.env.IKARUS_HOST;
  process.env.IKARUS_HOST = 'mac';
  try {
    await writeFile(join(env.home, '.local/state/slopmeister/launch', `${sha(env.ws)}.json`), JSON.stringify({version: 1, state: 'confirmed', workspace: env.ws, tool: 'claude', session_id: U1}), {mode: 0o600});
    await writeFile(join(env.claudeHome, 'projects', enc(env.ws), `${U1}.jsonl`), [claudeLine('msg_live', {input_tokens: 100, output_tokens: 200, cache_creation_input_tokens: 300, cache_read_input_tokens: 400}), JSON.stringify({type: 'assistant', timestamp: new Date().toISOString(), message: {id: 'msg_cmd', model: 'claude-opus-4', content: [{type: 'tool_use', id: 'tu_1', name: 'Bash', input: {command: `echo ${CANARY}`}}]}})].join('\n') + '\n');
    const botDir = join(env.botHome, 'arlo'), botProject = join(env.claudeHome, 'projects', enc(botDir));
    await mkdir(botDir, {recursive: true}); await mkdir(botProject, {recursive: true});
    await writeFile(join(botProject, `${U2}.jsonl`), claudeLine('msg_arlo', {input_tokens: 50, output_tokens: 50, cache_creation_input_tokens: 0, cache_read_input_tokens: 900}) + '\n');
    const query = async (_h, source) => source === 'terminals' ? {terminals: [{handle: 'term-1', worktreePath: env.ws, agentIdentity: 'claude', connected: true, orphaned: false}]} : source === 'bots' ? {bots: [{name: 'Arlo', agent: 'claude', paused: false}]} : {[source]: []};
    const {snapshot} = await collectOnce('mac', {}, {...env, query, progressFor: () => ({at: Date.now(), status: 'off', rows: []}), finishedFor: () => ({status: 'off', tasks: []}), tokenCache: createTokenCache()});
    assert.equal(snapshot.version, SNAPSHOT_VERSION);
    const live = new LiveState({host: 'mac'}); live.apply({...snapshot, receivedAt: Date.now()});
    assert.equal((JSON.stringify(snapshot) + JSON.stringify(live.value())).includes(CANARY), false);
    assert.deepEqual(snapshot.sessions.find(s => s.id === 'mac:term-1')?.tokenUse, {claude: 1000});
    assert.deepEqual(snapshot.sessions.find(s => s.id === 'mac:bot:Arlo')?.tokenUse, {claude: 1000});
    assert.ok(snapshot.events.some(e => e.kind === 'command'));

    const clean = validateSnapshot({version: SNAPSHOT_VERSION, epoch: 'e1', sequence: 0, contexts: [], events: [], aliases: {}, host: {id: 'mac', status: 'live', sampledAt: new Date().toISOString(), sources: {terminals: true, runs: true, inbox: true}}, sessions: [{id: 'mac:a', host: 'mac', name: 'a', tokenUse: {claude: 500, other: 42, codex: 0, antigravity: -1, bot: {name: 'Arlo', tokens: 99}, text: CANARY}}, {id: 'mac:b', host: 'mac', name: 'b', tokenUse: {claude: 0, codex: 1.5, antigravity: 1e13}}]}, 'mac');
    assert.deepEqual(clean.sessions[0].tokenUse, {claude: 500});
    assert.equal(Object.hasOwn(clean.sessions[1], 'tokenUse'), false);
    assert.equal(JSON.stringify(clean).includes(CANARY), false);
  } finally { if (prevHost === undefined) delete process.env.IKARUS_HOST; else process.env.IKARUS_HOST = prevHost; await env.cleanup(); }
});
