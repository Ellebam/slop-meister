import test from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import {projectActivity, commandWords, fileClass} from './activity.mjs';
import {validateSnapshot} from './snapshot.mjs';
import {createServer, PORT} from './server.mjs';

export const actor = {id: 'spruce:term-fixture', host: 'spruce', name: 'Synthetic agent', workspace: '/fixture/work'};
export const completed = {type: 'event_msg', timestamp: '2026-11-06T10:00:00Z', payload: {
  type: 'item_completed', item: {type: 'CommandExecution', id: 'native-command', status: 'completed', exit_code: 0,
    command: ['bash', '-lc', 'PRIVATE_CANARY'], aggregated_output: 'PRIVATE_CANARY', parsed_cmd: []}}};

test('completed native command reaches the HTTP state projection without its private payload', async () => {
  const events = projectActivity(completed, actor, '/fixture/vault');
  const server = createServer(() => ({sessions: [actor], events, hosts: [{id: 'spruce', status: 'live'}]}));
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  try {
    const body = await new Promise((resolve, reject) => {
      http.get(`http://127.0.0.1:${server.address().port}/api/state`, {headers: {Host: `127.0.0.1:${PORT}`}}, response => {
        assert.equal(response.statusCode, 200); let text = '';
        response.on('data', data => text += data); response.on('end', () => resolve(text));
      }).on('error', reject);
    });
    assert.ok(!body.includes('PRIVATE_CANARY'));
    assert.deepEqual(JSON.parse(body).events.map(e => [e.kind, e.sender, e.receiver, e.status, e.sourceId]),
      [['command', actor.id, 'spruce', 'completed', 'native-command']]);
  } finally { server.closeAllConnections(); await new Promise(resolve => server.close(resolve)); }
});

test('typed vault and web events omit paths, note names, changes and search queries', () => {
  const command = structuredClone(completed);
  command.payload.item.parsed_cmd = [{type: 'read', path: '/fixture/vault/PRIVATE_CANARY.md'}];
  const edit = structuredClone(completed);
  edit.payload.item = {type: 'FileChange', id: 'native-edit', status: 'completed', changes: {
    '/fixture/vault/PRIVATE_CANARY.md': {unified_diff: 'PRIVATE_CANARY'}}};
  const web = structuredClone(completed);
  web.payload.item = {type: 'Extension', id: 'native-web', kind: 'web.search', query: 'PRIVATE_CANARY', results: ['PRIVATE_CANARY']};
  const events = [command, edit, web].flatMap(r => projectActivity(r, actor, '/fixture/vault'));
  assert.deepEqual(events.map(e => e.kind), ['command', 'vault read', 'vault edit', 'external tool']);
  assert.ok(!JSON.stringify(events).includes('PRIVATE_CANARY'));
  assert.throws(()=>projectActivity({...completed, timestamp: 'unknown'}, actor, '/fixture/vault'),/Unusable activity metadata/);
  assert.equal(projectActivity(completed, {...actor, host: '../attacker'}, '/fixture/vault').length, 0);
});

test('every Claude Code tool call, subagent record and model answer gets a fixed kind without its payload', () => {
  const pending = new Map(), use = (id, name, input = {}) => ({type: 'tool_use', id, name, input: {...input, prompt: 'PRIVATE_CANARY', command: 'PRIVATE_CANARY'}});
  const record = {type: 'assistant', timestamp: '2026-11-06T11:00:00Z', isSidechain: true, apiBlockIndex: 0,
    message: {id: 'msg_fixture', model: 'PRIVATE_CANARY', usage: {output_tokens: 1234, input_tokens: 9}, content: [
      use('c1', 'Bash'), use('c2', 'Grep', {path: '/fixture/vault/PRIVATE_CANARY'}), use('c3', 'Glob'), use('c4', 'Agent'), use('c5', 'Skill'),
      use('c6', 'PRIVATE_CANARY'), use('c7', 'mcp__PRIVATE_CANARY__read'), use('c8', 'WebSearch'), {type: 'text', text: 'PRIVATE_CANARY'}]}};
  const events = projectActivity(record, actor, '/fixture/vault', pending);
  assert.deepEqual(events.map(e => [e.kind, e.receiver]), [['model call', 'spruce:model'], ['command', 'spruce'], ['vault read', 'spruce:vault'],
    ['file read', 'spruce:term-fixture:workspace'], ['subagent', 'spruce'], ['tool', 'spruce'], ['tool', 'spruce'],
    ['external tool', 'spruce:tool:mcp'], ['external tool', 'spruce:tool:web']]);
  assert.equal(events[0].tokens, 1234); assert.equal(events[0].id, 'spruce:term-fixture:msg_fixture');
  assert.ok(!JSON.stringify(events).includes('PRIVATE_CANARY'));
  // the later records of the same answer add no second model call
  assert.deepEqual(projectActivity({...record, apiBlockIndex: 1, message: {...record.message, content: []}}, actor, '/fixture/vault', pending), []);
  const codex = {type: 'event_msg', timestamp: '2026-11-06T11:00:02Z', payload: {type: 'token_count', rate_limits: {plan_type: 'PRIVATE_CANARY'},
    info: {last_token_usage: {output_tokens: 77, input_tokens: 5}}}};
  const [call] = projectActivity(codex, actor, '/fixture/vault');
  assert.deepEqual([call.kind, call.tokens, call.status, call.receiver], ['model call', 77, 'completed', 'spruce:model']);
  assert.ok(!JSON.stringify(call).includes('PRIVATE_CANARY'));
  assert.deepEqual(projectActivity({...codex, payload: {type: 'token_count', info: null}}, actor, '/fixture/vault'), []);
  assert.equal(projectActivity({...codex, payload: {...codex.payload, info: {last_token_usage: {output_tokens: 'PRIVATE_CANARY'}}}}, actor, '/fixture/vault')[0].tokens, null);
});

test('a command and a file give fixed flavour words, and nothing of their text leaves', () => {
  const words = script => { const found = commandWords(script); return [found.program, found.step, found.github]; };
  assert.deepEqual(words('git push origin PRIVATE_CANARY'), ['git', 'push', true]);
  assert.deepEqual(words('  gh pr merge 12 --squash'), ['gh', 'merge', true]);
  assert.deepEqual(words('gh pr create --title PRIVATE_CANARY'), ['gh', 'pull request', true]);
  assert.deepEqual(words('git worktree remove /fixture/PRIVATE_CANARY'), ['git', 'remove worktree', false]);
  assert.deepEqual(words('git branch -D PRIVATE_CANARY'), ['git', 'delete branch', false]);
  assert.deepEqual(words('/fixture/bin/slopmeister-vault commit "PRIVATE_CANARY" -- note.md'), [null, 'vault commit', false]);
  assert.deepEqual(words('git fetch'), ['git', null, true]); assert.deepEqual(words('git status'), ['git', null, false]);
  // only the first words of a plain command are read: a wrapped or longer word stays generic
  assert.deepEqual(words('cd /fixture && git push'), [null, null, false]); assert.deepEqual(words('git pushall'), ['git', null, false]);
  assert.deepEqual(words('git branch -delete'), ['git', null, false]); assert.deepEqual(words('PRIVATE_CANARY gh pr merge'), [null, null, false]);
  for (const hostile of [undefined, null, 7, ['git', 'push'], {}]) assert.deepEqual(words(hostile), [null, null, false]);
  assert.deepEqual(['/fixture/PRIVATE_CANARY.mjs', 'PRIVATE_CANARY.test.mjs', 'test_PRIVATE_CANARY.py', 'README.md', 'a.YAML', 'rows.csv', 'p.PNG', 'Makefile', 'x.PRIVATE_CANARY', '', 5].map(fileClass),
    ['code', 'test', 'test', 'document', 'config', 'data', 'image', null, null, null, null]);
  const use = (id, name, input) => ({type: 'tool_use', id, name, input});
  const claude = projectActivity({type: 'assistant', timestamp: '2026-11-06T12:00:00Z', message: {content: [use('f1', 'Bash', {command: 'gh pr merge PRIVATE_CANARY'}),
    use('f2', 'Edit', {file_path: '/fixture/work/PRIVATE_CANARY.test.mjs'}), use('f3', 'Read', {file_path: '/fixture/work/PRIVATE_CANARY'}), use('f4', 'Bash', {command: 'PRIVATE_CANARY'})]}}, actor, '/fixture/vault');
  const command = structuredClone(completed); command.payload.item.command = ['bash', '-lc', 'git push origin PRIVATE_CANARY'];
  const change = structuredClone(completed); change.payload.item = {type: 'FileChange', id: 'native-change', status: 'completed', changes: {'/fixture/work/PRIVATE_CANARY.md': {unified_diff: 'PRIVATE_CANARY'}}};
  const events = [...claude, ...projectActivity(command, actor, '/fixture/vault'), ...projectActivity(change, actor, '/fixture/vault')];
  const checked = validateSnapshot({version: 2, epoch: 'fixture', sequence: 0, sessions: [], contexts: [], aliases: {}, events, host: {id: 'spruce', status: 'live'}}, 'spruce');
  for (const list of [events, checked.events]) assert.deepEqual(list.map(e => [e.kind, e.program ?? null, e.step ?? null, e.github ?? false, e.fileClass ?? null]),
    [['command', 'gh', 'merge', true, null], ['file edit', null, null, false, 'test'], ['file read', null, null, false, null], ['command', null, null, false, null],
      ['command', 'git', 'push', true, null], ['file edit', null, null, false, 'document']]);
  assert.ok(!JSON.stringify([events, checked]).includes('PRIVATE_CANARY'));
});
