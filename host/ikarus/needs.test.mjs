// The alarm path end to end: synthetic session files go through the real collector and store into the live world.
import test from 'node:test';
import assert from 'node:assert/strict';
import {liveWorld} from './world.mjs';
import {mkdtemp, mkdir, writeFile, realpath, rm} from 'node:fs/promises';
import {createHash} from 'node:crypto';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {collectOnce} from './collect.mjs';
import {LiveState} from './live-state.mjs';
// Every install names its host. These tests run as the viewer host.
process.env.IKARUS_HOST = 'spruce';

test('the collector reads an alarm only from a question, through the store into the live world', async () => {
  const home = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-needs-'))), now = Date.now(), ago = ms => new Date(now - ms).toISOString();
  const launch = join(home, '.local/state/slopmeister/launch'), terminals = [];
  const claude = {type: 'user', timestamp: ago(900000), permissionMode: 'auto', message: {content: 'PRIVATE_CANARY'}};
  const said = (text, ms) => ({type: 'assistant', timestamp: ago(ms), message: {model: 'claude-opus-5-5', stop_reason: 'end_turn', content: [{type: 'text', text}]}});
  const codex = (text, ms) => [{type: 'event_msg', timestamp: ago(ms + 1000), payload: {type: 'task_started'}}, {type: 'event_msg', timestamp: ago(ms), payload: {type: 'task_complete', last_agent_message: text}}];
  const sessions = {
    'c-question': ['claude', [claude, said('PRIVATE_CANARY. Which branch should I merge?**\n', 60000)]],
    'x-question': ['codex', codex('PRIVATE_CANARY plan.\n\n**Your call**\n\nReply go to approve the plan.', 60000)],
    'c-report': ['claude', [claude, said('PRIVATE_CANARY. All checks pass.', 60000), {type: 'system', subtype: 'turn_duration', timestamp: ago(59000)}]],
    'x-background': ['codex', codex('PRIVATE_CANARY waits for CI in the background.', 60000)],
    'c-silent': ['claude', [claude, {type: 'assistant', timestamp: ago(600000), message: {stop_reason: 'tool_use', content: [{type: 'tool_use', id: 'call-1', name: 'Bash', input: {command: 'PRIVATE_CANARY'}}]}}]],
    // the question comes before a tool call and the turn ends with thinking only, all before the first scan
    'c-late': ['claude', [claude, {type: 'assistant', timestamp: ago(30000), message: {stop_reason: 'tool_use', content: [{type: 'text', text: 'PRIVATE_CANARY. Merge now?'}]}},
      {type: 'user', timestamp: ago(20000), message: {content: [{type: 'tool_result', content: 'PRIVATE_CANARY'}]}},
      {type: 'assistant', timestamp: ago(10000), message: {stop_reason: 'end_turn', content: [{type: 'thinking', thinking: 'PRIVATE_CANARY'}]}}]]};
  try {
    await mkdir(launch, {recursive: true});
    for (const [n, [name, [tool, records]]] of Object.entries(sessions).entries()) {
      const workspace = join(home, name), id = n.toString(16).padStart(8, '0') + '-2222-3333-4444-555555555555';
      const store = tool === 'codex' ? join(home, '.codex/sessions/2026/11/21') : join(home, '.claude/projects/fixture');
      await mkdir(workspace); await mkdir(store, {recursive: true});
      await writeFile(join(store, (tool === 'codex' ? 'rollout-' : '') + id + '.jsonl'), records.map(record => JSON.stringify(record) + '\n').join(''));
      await writeFile(join(launch, createHash('sha256').update(workspace).digest('hex') + '.json'), JSON.stringify({state: 'confirmed', workspace, session_id: id, tool}), {mode: 0o600});
      terminals.push({handle: 'term-' + name, worktreePath: workspace, agentIdentity: tool, connected: true});
    }
    const {snapshot} = await collectOnce('spruce', {}, {home, vault: join(home, 'vault'), progress: {program: ''},
      query: async (_host, source) => source === 'terminals' ? {terminals} : source === 'runs' ? {runs: []} : {messages: []}});
    assert.ok(!JSON.stringify(snapshot).includes('PRIVATE_CANARY'));
    const live = new LiveState({host: 'spruce', senders: ['mac'], labels: {mac: 'Mac'}}); live.apply({...snapshot, receivedAt: now}, now);
    const W = liveWorld({seed: 3}, () => now); W.apply(live.value()); W.step(.05);
    const seen = Object.fromEntries(W.agents.map(a => [a.name, [a.tool, a.turn, W.stateWord(a)]]));
    assert.deepEqual(seen, {'c-question': ['claude', 'asks', 'needs you · question'], 'x-question': ['codex', 'asks', 'needs you · question'],
      // This collector sends no state of Orca, so an open turn alone reads idle on the page.
      'c-report': ['claude', 'ended', 'idle'], 'x-background': ['codex', 'ended', 'idle'], 'c-silent': ['claude', 'open', 'idle'],
      'c-late': ['claude', 'asks', 'needs you · question']});
    assert.deepEqual(W.needs().map(a => a.name).sort(), ['c-late', 'c-question', 'x-question']);
  } finally { await rm(home, {recursive: true}); }
});
