import test from 'node:test';
import assert from 'node:assert/strict';
import {chmod, mkdtemp, writeFile, appendFile, rm, symlink, link, mkdir, realpath} from 'node:fs/promises';
import {createHash} from 'node:crypto';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {readNativeFile, readActivities, RECORD_LIMIT, CURSOR_AGE, TAIL, RECENT, EVENT_LIMIT} from './native-reader.mjs';
import {projectActivity} from './activity.mjs';
import {BACKGROUND} from './facts.mjs';
import {collectOnce, writeCursor} from './collect.mjs';
import {SNAPSHOT_LIMIT, publishSnapshot} from './snapshot.mjs';
process.env.IKARUS_HOST = 'spruce';

test('incremental reader reads a recent file from its start, retains partial lines and skips oversized records', async () => {
  const root = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-native-')));
  const path = join(root, 'native.jsonl'), project = record => [record];
  try {
    await writeFile(path, '{"recent":true}\n');
    let result = await readNativeFile(path, root, null, project, {now: 1000});
    assert.equal(result.gap, false); assert.deepEqual(result.events, [{recent: true}]);
    await appendFile(path, '{"fresh":true}');
    result = await readNativeFile(path, root, result.cursor, project, {now: 2000});
    assert.deepEqual(result.events, []);
    await appendFile(path, '\n');
    result = await readNativeFile(path, root, result.cursor, project, {now: 3000});
    assert.deepEqual(result.events, [{fresh: true}]);
    await appendFile(path, JSON.stringify({oversize:'x'.repeat(RECORD_LIMIT+5)}) + '\n{"after":true}\n');
    result = await readNativeFile(path, root, result.cursor, project, {now: 4000});
    assert.equal(result.dropped, 1); assert.deepEqual(result.events, [{after: true}]);
    const offset = result.cursor.offset;
    result = await readNativeFile(path, root, result.cursor, project, {now: 5000});
    assert.equal(result.cursor.offset, offset); assert.equal(result.dropped, 0);
    await appendFile(path,JSON.stringify({type:'event_msg',timestamp:'unknown',payload:{type:'item_completed',item:{type:'CommandExecution',id:'bad-time',status:'completed'}}})+'\n');
    result=await readNativeFile(path,root,result.cursor,record=>projectActivity(record,{id:'spruce:term-fixture',host:'spruce',workspace:'/fixture/work'},'/fixture/vault'),{now:6000});
    assert.equal(result.dropped,1);assert.equal(result.gap,true);assert.deepEqual(result.events,[]);
  } finally { await rm(root, {recursive: true}); }
});

test('a pause loses nothing: a stale cursor yields the backlog, and only a backlog above the tail limit or a rotation is a gap', async () => {
  const root = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-native-'))), path = join(root, 'native.jsonl'), project = record => [record];
  try {
    await writeFile(path, '');
    let result = await readNativeFile(path, root, null, project, {now: 1000});
    await appendFile(path, '{"backlog":true}\n');
    result = await readNativeFile(path, root, result.cursor, project, {now: 1001 + CURSOR_AGE});
    assert.deepEqual(result.events, [{backlog: true}]); assert.equal(result.gap, false);
    const line = JSON.stringify({pad: 'x'.repeat(1000)}) + '\n', count = Math.ceil(TAIL / line.length) + 50;
    await appendFile(path, '{"first":true}\n' + line.repeat(count) + '{"last":true}\n');
    result = await readNativeFile(path, root, result.cursor, project, {now: 2 * (1001 + CURSOR_AGE), budget: {remaining: 2 * TAIL, events: 1e6, eventBytes: 1e9}});
    assert.equal(result.gap, true); assert.deepEqual(result.events.at(-1), {last: true});
    assert.ok(!result.events.some(event => event.first)); assert.ok(result.events.length > 400 && result.events.length < count);
    await writeFile(path, '');
    result = await readNativeFile(path, root, result.cursor, project, {now: 3 * (1001 + CURSOR_AGE)});
    assert.deepEqual(result.events, []); assert.equal(result.gap, true);
    await writeFile(path, '{"quiet":true}\n');
    result = await readNativeFile(path, root, null, project, {now: Date.now() + RECENT + 5000});
    assert.deepEqual(result.events, []); assert.equal(result.gap, false); assert.equal(result.cursor.offset, 15);
    await symlink(path, join(root, 'linked.jsonl'));
    await assert.rejects(readNativeFile(join(root, 'linked.jsonl'), root, null, project), /outside native store/);
  } finally { await rm(root, {recursive: true}); }
});

test('a burst above the event budget arrives complete and in order over two collections', async () => {
  const root = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-native-'))), path = join(root, 'native.jsonl'), project = record => [record];
  try {
    await writeFile(path, Array.from({length: EVENT_LIMIT + 300}, (_, n) => JSON.stringify({n}) + '\n').join(''));
    const first = await readNativeFile(path, root, null, project, {now: 1000});
    assert.equal(first.events.length, EVENT_LIMIT); assert.equal(first.gap, true);
    const second = await readNativeFile(path, root, first.cursor, project, {now: 11000});
    assert.equal(second.gap, false);
    assert.deepEqual([...first.events, ...second.events].map(event => event.n), Array.from({length: EVENT_LIMIT + 300}, (_, n) => n));
    const budget = {remaining: 1e6, eventBytes: 30}, small = await readNativeFile(path, root, null, project, {now: 1000, budget});
    assert.equal(small.events.length, 4); assert.equal(small.gap, true);
    assert.deepEqual((await readNativeFile(path, root, small.cursor, project, {now: 2000, budget: {remaining: 1e6, events: 1}})).events, [{n: 4}]);
  } finally { await rm(root, {recursive: true}); }
});

test('subagent files are read only under a confirmed Claude session, by a fixed name rule', async () => {
  const home = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-native-'))), session = '11111111-2222-3333-4444-555555555555';
  const workspace = join(home, 'work'), launch = join(home, '.local/state/slopmeister/launch'), store = join(home, '.claude/projects/fixture');
  const call = (id, name) => JSON.stringify({type: 'assistant', isSidechain: true, timestamp: '2026-11-11T10:00:00Z', message: {content: [{type: 'tool_use', id, name, input: {command: 'PRIVATE_CANARY'}}]}}) + '\n';
  try {
    await mkdir(workspace); await mkdir(launch, {recursive: true}); await mkdir(join(store, session, 'subagents'), {recursive: true});
    const identity = join(launch, createHash('sha256').update(workspace).digest('hex') + '.json');
    await writeFile(identity, JSON.stringify({state: 'pending', workspace, session_id: session, tool: 'claude'}), {mode: 0o600});
    await writeFile(join(store, session + '.jsonl'), call('main-1', 'Bash'));
    await writeFile(join(store, session, 'subagents/agent-a1.jsonl'), call('sub-1', 'Bash'));
    await writeFile(join(store, session, 'subagents/notes.jsonl'), call('other-1', 'Bash'));
    await symlink(join(store, session + '.jsonl'), join(store, session, 'subagents/agent-link.jsonl'));
    const sessions = [{id: 'spruce:term-fixture', host: 'spruce', workspace}], options = {home, vault: join(home, 'vault')};
    let result = await readActivities(sessions, {}, options);
    assert.deepEqual(result.events, []); assert.equal(result.coverage.unavailable, 1);
    await writeFile(identity, JSON.stringify({state: 'confirmed', workspace, session_id: session, tool: 'claude'}), {mode: 0o600});
    result = await readActivities(sessions, {}, options);
    assert.deepEqual(result.events.map(event => event.sourceId), ['main-1', 'sub-1']);
    assert.ok(result.events.every(event => event.sender === 'spruce:term-fixture' && event.kind === 'command'));
    assert.ok(!JSON.stringify(result).includes('PRIVATE_CANARY'));
    await appendFile(join(store, session, 'subagents/agent-a1.jsonl'), call('sub-2', 'Read'));
    result = await readActivities(sessions, result.cursors, options);
    assert.deepEqual(result.events.map(event => event.sourceId), ['sub-2']);
  } finally { await rm(home, {recursive: true}); }
});

test('saved facts of an older collector are read again for a running background command, and expired commands leave the cursor', async () => {
  const home = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-native-'))), session = '11111111-2222-3333-4444-555555555556';
  const workspace = join(home, 'work'), launch = join(home, '.local/state/slopmeister/launch'), store = join(home, '.claude/projects/fixture');
  try {
    await mkdir(workspace); await mkdir(launch, {recursive: true}); await mkdir(store, {recursive: true});
    const identity = JSON.stringify({state: 'confirmed', workspace, session_id: session, tool: 'claude'}), when = ms => new Date(Date.now() - ms).toISOString();
    await writeFile(join(launch, createHash('sha256').update(workspace).digest('hex') + '.json'), identity, {mode: 0o600});
    await writeFile(join(store, session + '.jsonl'), [{type: 'user', timestamp: when(95000), permissionMode: 'auto', message: {content: 'PRIVATE_CANARY'}}, {type: 'user', timestamp: when(90000), toolUseResult: {backgroundTaskId: 'bg1'}, message: {content: [{type: 'tool_result', content: 'PRIVATE_CANARY'}]}},
      {type: 'assistant', timestamp: when(60000), message: {model: 'claude-opus-5-5', stop_reason: 'end_turn', content: [{type: 'text', text: 'PRIVATE_CANARY'}]}}].map(r => JSON.stringify(r) + '\n').join(''));
    const sessions = [{id: 'spruce:term-fixture', host: 'spruce', workspace}], options = {home, vault: join(home, 'vault')};
    const saved = (await readActivities(sessions, {}, options)).cursors[session];
    const {bg: _, ...older} = saved.facts;
    const upgraded = await readActivities(sessions, {[session]: {...saved, facts: {...older, version: 2}}}, options);
    assert.equal(upgraded.facts['spruce:term-fixture'].turn, 'open');
    const expired = await readActivities(sessions, {[session]: {...saved, facts: {...saved.facts, bg: {old: Date.now() - BACKGROUND - 1, bg1: Date.now() - 90000}}}}, options);
    assert.deepEqual(Object.keys(expired.cursors[session].facts.bg), ['bg1']);
  } finally { await rm(home, {recursive: true}); }
});

test('saved facts of an older collector are read again once, so a question that waits at the upgrade alarms', async () => {
  const home = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-native-'))), session = '11111111-2222-3333-4444-555555555555';
  const workspace = join(home, 'work'), launch = join(home, '.local/state/slopmeister/launch'), store = join(home, '.claude/projects/fixture');
  try {
    await mkdir(workspace); await mkdir(launch, {recursive: true}); await mkdir(store, {recursive: true});
    const identity = JSON.stringify({state: 'confirmed', workspace, session_id: session, tool: 'claude'});
    await writeFile(join(launch, createHash('sha256').update(workspace).digest('hex') + '.json'), identity, {mode: 0o600});
    await writeFile(join(store, session + '.jsonl'), JSON.stringify({type: 'user', timestamp: new Date(Date.now() - 90000).toISOString(), permissionMode: 'auto',
      message: {content: 'PRIVATE_CANARY'}}) + '\n' + JSON.stringify({type: 'assistant', timestamp: new Date(Date.now() - 60000).toISOString(),
      message: {model: 'claude-opus-5-5', stop_reason: 'end_turn', content: [{type: 'text', text: 'PRIVATE_CANARY. Merge now?'}]}}) + '\n');
    const sessions = [{id: 'spruce:term-fixture', host: 'spruce', workspace}], options = {home, vault: join(home, 'vault')};
    const first = await readActivities(sessions, {}, options), saved = first.cursors[session];
    assert.equal(first.facts['spruce:term-fixture'].turn, 'asks');
    assert.ok(!JSON.stringify(first).includes('PRIVATE_CANARY'));
    // the older collector saved the same cursor with the turn ended and no mark
    const {version, ...older} = saved.facts;
    const upgraded = await readActivities(sessions, {[session]: {...saved, facts: {...older, turn: 'ended'}}}, options);
    assert.equal(upgraded.facts['spruce:term-fixture'].turn, 'asks');
    assert.equal(upgraded.cursors[session].facts.version, version);
    // a scan budget that cuts the end of the file leaves the facts unmarked, so the next scan reads them again
    const unmarked = {[session]: {...saved, facts: {...older, turn: 'ended'}}};
    const cut = await readActivities(sessions, unmarked, {...options, budget: {remaining: Buffer.byteLength(identity) + 20}});
    assert.equal(cut.cursors[session].facts.version, undefined);
    const retried = await readActivities(sessions, cut.cursors, options);
    assert.equal(retried.facts['spruce:term-fixture'].turn, 'asks'); assert.equal(retried.cursors[session].facts.version, version);
    // marked facts are kept as saved, so the read happens only once
    const kept = await readActivities(sessions, {[session]: {...saved, facts: {...saved.facts, turn: 'ended'}}}, options);
    assert.equal(kept.facts['spruce:term-fixture'].turn, 'ended'); assert.equal(kept.cursors[session].facts.version, version);
  } finally { await rm(home, {recursive: true}); }
});

test('Claude typed call/result correlation reports intent, running, success and failure without payloads', () => {
  const pending = new Map(), actor = {id: 'mac:term-fixture', host: 'mac', workspace: '/fixture/work'};
  const call = {type: 'assistant', timestamp: '2026-11-06T11:00:00Z', message: {content: [
    {type: 'tool_use', id: 'call-1', name: 'Read', input: {file_path: '/fixture/vault/PRIVATE_CANARY.md'}}]}};
  const intent = projectActivity(call, actor, '/fixture/vault', pending);
  assert.equal(intent[0].kind, 'vault read'); assert.equal(intent[0].status, 'requested');
  const response = {type: 'user', timestamp: '2026-11-06T11:00:01Z', message: {content: [
    {type: 'tool_result', tool_use_id: 'call-1', content: 'PRIVATE_CANARY', is_error: false}]}};
  const finished = projectActivity(response, actor, '/fixture/vault', pending);
  assert.equal(finished[0].status, 'completed'); assert.equal(finished[0].id, intent[0].id);
  assert.ok(!JSON.stringify([...intent, ...finished]).includes('PRIVATE_CANARY'));
  assert.deepEqual(projectActivity(response, actor, '/fixture/vault', pending), []);
  projectActivity(call, actor, '/fixture/vault', pending);
  assert.equal(projectActivity({...response, toolUseResult: {backgroundTaskId: 'background'}}, actor, '/fixture/vault', pending)[0].status, 'running');
});

test('a large native backlog fits validated snapshots and drains without advancing past undelivered events', {timeout: 30000}, async () => {
  const home = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-batch-')));
  const launch = join(home, '.local/state/slopmeister/launch'), store = join(home, '.claude/projects/test'), terminals = [], ids = [];
  try {
    await mkdir(launch, {recursive: true}); await mkdir(store, {recursive: true});
    for (let n = 0; n < 200; n++) {
      const workspace = join(home, 'work-' + n + '-' + 'x'.repeat(180)), id = n.toString(16).padStart(8, '0') + '-2222-3333-4444-555555555555';
      ids.push(id); await mkdir(workspace); await writeFile(join(store, id + '.jsonl'), '');
      await writeFile(join(launch, createHash('sha256').update(workspace).digest('hex') + '.json'),
        JSON.stringify({state: 'confirmed', workspace, session_id: id, tool: 'claude'}), {mode: 0o600});
      terminals.push({handle: 'term-' + n + '-' + 't'.repeat(110), worktreePath: workspace, agentIdentity: 'claude', connected: true});
    }
    const options = {home, vault: join(home, 'vault'), progress: {program: ''}, query: async (_host, source) =>
      source === 'terminals' ? {terminals} : source === 'runs' ? {runs: []} : {messages: []}};
    let previous = (await collectOnce('spruce', {}, options)).cursor;
    const records = Array.from({length: 600}, (_, n) => JSON.stringify({type: 'assistant', timestamp: new Date().toISOString(),
      message: {content: [{type: 'tool_use', id: 'call-' + n + '-' + 'c'.repeat(60), name: 'Bash', input: {command: 'PRIVATE_CANARY'}}]}}) + '\n');
    const path = join(store, ids[0] + '.jsonl'); await appendFile(path, records.join(''));
    const seen = [], sizes = [];
    for (let n = 0; n < 10 && seen.length < records.length; n++) {
      const result = await collectOnce('spruce', previous, options), bytes = Buffer.byteLength(JSON.stringify(result.snapshot));
      sizes.push(bytes); assert.ok(bytes <= SNAPSHOT_LIMIT, JSON.stringify({bytes, limit: SNAPSHOT_LIMIT}));
      assert.ok(!JSON.stringify(result.snapshot).includes('PRIVATE_CANARY'));
      assert.ok(!JSON.stringify(result.snapshot).includes(ids[0]));
      await publishSnapshot(home, result.snapshot); await writeCursor(home, result.cursor);
      seen.push(...result.snapshot.events.filter(e => e.kind === 'command').map(e => e.sourceId)); previous = result.cursor;
    }
    assert.equal(new Set(seen).size, 600); assert.equal(seen.length, 600); assert.ok(sizes.length > 1);
    assert.equal(previous.cursors[ids[0]].offset, Buffer.byteLength(records.join('')));
  } finally { await rm(home, {recursive: true}); }
});

test('a Claude permission wait reads approval from its private signal file, and a cleared, missing or unsafe file changes nothing', async () => {
  const home = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-native-'))), session = '11111111-2222-3333-4444-555555555555';
  const workspace = join(home, 'work'), launch = join(home, '.local/state/slopmeister/launch'), store = join(home, '.claude/projects/fixture');
  const signals = join(home, '.local/state/slopmeister/prompt-signals'), signal = join(signals, `claude-${session}.json`);
  try {
    await mkdir(workspace); await mkdir(launch, {recursive: true}); await mkdir(store, {recursive: true}); await mkdir(signals, {recursive: true});
    await writeFile(join(launch, createHash('sha256').update(workspace).digest('hex') + '.json'),
      JSON.stringify({state: 'confirmed', workspace, session_id: session, tool: 'claude'}), {mode: 0o600});
    await writeFile(join(store, session + '.jsonl'), JSON.stringify({type: 'assistant', timestamp: new Date(Date.now() - 60000).toISOString(),
      message: {model: 'claude-opus-5-5', stop_reason: 'end_turn', content: [{type: 'text', text: 'Done.'}]}}) + '\n');
    const sessions = [{id: 'spruce:term-fixture', host: 'spruce', workspace}], options = {home, vault: join(home, 'vault')};
    const turn = async () => { const value = await readActivities(sessions, {}, options); assert.ok(!JSON.stringify(value).includes('PRIVATE_CANARY')); return value.facts['spruce:term-fixture'].turn; };
    const write = async (value, mode = 0o600) => {
      await rm(signal, {force: true});
      await writeFile(signal, typeof value === 'string' ? value : JSON.stringify(value), {mode: 0o600});
      // A private umask would otherwise turn the group-readable fixture into a valid signal.
      await chmod(signal, mode);
    };
    const waiting = {session_id: session, tool: 'claude', state: 'waiting', since: '2026-11-28T10:00:00.000000Z'};
    assert.equal(await turn(), 'ended', 'no signal file');
    await write(waiting); assert.equal(await turn(), 'approval');
    await write({...waiting, state: 'clear'}); assert.equal(await turn(), 'ended', 'cleared');
    // only the exact private record of this session counts, and none of its text leaves
    for (const [label, value, mode] of [['group readable', waiting, 0o640], ['extra key', {...waiting, note: 'PRIVATE_CANARY'}, 0o600],
      ['other session', {...waiting, session_id: '99999999-2222-3333-4444-555555555555'}, 0o600], ['other tool', {...waiting, tool: 'codex'}, 0o600],
      ['since not text', {...waiting, since: 1}, 0o600], ['oversized', JSON.stringify({...waiting, since: 'x'.repeat(2048)}), 0o600], ['not JSON', 'PRIVATE_CANARY', 0o600]]) {
      await write(value, mode); assert.equal(await turn(), 'ended', label);
    }
    await rm(signal); await writeFile(join(home, 'elsewhere.json'), JSON.stringify(waiting), {mode: 0o600}); await symlink(join(home, 'elsewhere.json'), signal);
    assert.equal(await turn(), 'ended', 'linked file');
    await rm(signal); await link(join(home, 'elsewhere.json'), signal); assert.equal(await turn(), 'ended', 'hard-linked file');
  } finally { await rm(home, {recursive: true}); }
});

test('concurrent native workers strictly honor the shared read byte budget', async () => {
  const home = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-budget-')));
  const launch = join(home, '.local/state/slopmeister/launch'), store = join(home, '.claude/projects/fixture');
  try {
    await mkdir(launch, {recursive: true}); await mkdir(store, {recursive: true});
    const sessions = [], padding = ' '.repeat(12000), chunk = JSON.stringify({type: 'assistant', timestamp: new Date().toISOString(), message: {content: [{type: 'tool_use', id: 'tu', name: 'Bash', input: {command: 'x'.repeat(2000)}}]}}) + '\n';
    for (let i = 0; i < 8; i++) {
      const ws = join(home, `ws-${i}`), sid = `11111111-2222-3333-4444-55555555550${i}`; await mkdir(ws);
      await writeFile(join(launch, createHash('sha256').update(ws).digest('hex') + '.json'),
        JSON.stringify({state: 'confirmed', workspace: ws, session_id: sid, tool: 'claude'}) + padding, {mode: 0o600});
      await writeFile(join(store, `${sid}.jsonl`), chunk.repeat(40));
      sessions.push({id: `spruce:term-${i}`, host: 'spruce', workspace: ws});
    }
    const limited = await readActivities(sessions, {}, {home, vault: join(home, 'vault'), budget: {remaining: 15000}});
    assert.equal(Object.keys(limited.facts).length, 1, 'only one launch identity fits into the shared budget');
    const cap = 65536, result = await readActivities(sessions, {}, {home, vault: join(home, 'vault'), budget: {remaining: cap}});
    assert.ok(result.coverage.bytesRead <= cap, `bytesRead ${result.coverage.bytesRead} exceeded cap ${cap}`);
    assert.ok(result.coverage.bytesRead > 0);
  } finally { await rm(home, {recursive: true}); }
});
