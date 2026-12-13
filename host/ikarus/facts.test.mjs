import test from 'node:test';
import assert from 'node:assert/strict';
import {noteRecord, turnWord, joinProgress, compareInventory, QUIET, CHANGE_LIMIT, BACKGROUND} from './facts.mjs';
import {validateSnapshot} from './snapshot.mjs';

const NOW = Date.parse('2026-11-11T10:00:00Z'), at = ms => new Date(NOW + ms).toISOString();
const read = (records, facts = {}, main = true) => { for (const record of records) noteRecord(record, facts, main, NOW); return facts; };
const answer = (ms, stop, model = 'claude-fixture-1') => ({type: 'assistant', timestamp: at(ms), message: {model, stop_reason: stop, content: [{type: 'text', text: 'PRIVATE_CANARY'}]}});
const prompt = (ms, extra = {}) => ({type: 'user', timestamp: at(ms), permissionMode: 'default', message: {content: 'PRIVATE_CANARY'}, ...extra});
const codex = (ms, type) => ({type: 'event_msg', timestamp: at(ms), payload: {type, last_agent_message: 'PRIVATE_CANARY'}});

test('a session file gives the model and whether the turn is open, and nothing of its text', () => {
  const facts = read([answer(-9000, 'tool_use')]);
  assert.deepEqual(facts, {at: NOW - 9000, main: NOW - 9000, model: 'claude-fixture-1', turn: 'open'});
  assert.equal(read([answer(-8000, 'end_turn')], facts).turn, 'ended');
  assert.equal(read([prompt(-7000)], facts).turn, 'open');
  assert.equal(read([{type: 'system', subtype: 'turn_duration', timestamp: at(-6000)}], facts).turn, 'ended');
  assert.equal(read([{type: 'user', timestamp: at(-5000), message: {content: [{type: 'tool_result', content: 'PRIVATE_CANARY'}]}}], facts).turn, 'open');
  read([{type: 'system', subtype: 'turn_duration', timestamp: at(-4000)}], facts);
  // a summary after a compaction, a note of the program and plain text are no prompt
  read([prompt(-3000, {isCompactSummary: true}), prompt(-2900, {isMeta: true}), {type: 'user', timestamp: at(-2800), message: {content: 'PRIVATE_CANARY'}}], facts);
  assert.equal(facts.turn, 'ended');
  // a model name outside the strict pattern keeps the name before
  assert.equal(read([answer(-2000, 'tool_use', 'PRIVATE_CANARY <img>')], facts).model, 'claude-fixture-1');
  const other = read([{type: 'turn_context', timestamp: at(-900), payload: {model: 'gpt-fixture-2', cwd: 'PRIVATE_CANARY'}}, codex(-800, 'task_started')]);
  assert.deepEqual([other.model, other.turn], ['gpt-fixture-2', 'open']);
  assert.equal(read([codex(-700, 'task_complete')], other).turn, 'ended');
  assert.equal(read([codex(-600, 'task_started'), codex(-500, 'turn_aborted')], other).turn, 'ended');
  assert.deepEqual(Object.keys(facts).sort(), ['at', 'main', 'model', 'turn']);
  assert.ok(!JSON.stringify([facts, other]).includes('PRIVATE_CANARY'));
});

test('an ended turn asks the operator only when its last line asks or it carries a handoff label, and its text stays out', () => {
  const said = (ms, text) => ({type: 'assistant', timestamp: at(ms), message: {stop_reason: 'end_turn', content: [{type: 'tool_use', id: 'PRIVATE_CANARY'}, {type: 'text', text}]}});
  const ends = text => read([said(-1000, text)]).turn;
  assert.deepEqual(['Which branch should I merge?', 'Merge now?**\n\n', 'Done.\n\n**Your call**\n\nReply go to approve the plan.', 'Halted.\n\n**Your move**\n\nSay go.',
    'Is it safe? Yes. Merged.', 'Your call is noted.', ''].map(ends), ['asks', 'asks', 'asks', 'asks', 'ended', 'ended', 'ended']);
  // the duration record after the answer keeps the question, a new prompt opens the next turn
  const facts = read([said(-9000, 'PRIVATE_CANARY?'), {type: 'system', subtype: 'turn_duration', timestamp: at(-8900)}]);
  assert.deepEqual([facts.turn, turnWord(facts, false, NOW + QUIET * 2)], ['asks', 'asks']);
  assert.equal(read([prompt(-8000)], facts).turn, 'open');
  assert.equal(read([{type: 'system', subtype: 'turn_duration', timestamp: at(-7000)}], facts).turn, 'ended');
  // a turn that ends with thinking only after a tool call shows the text before that call as its answer, and the saved turn keeps it between scans
  const step = (ms, stop, content) => ({type: 'assistant', timestamp: at(ms), message: {stop_reason: stop, content}}), think = [{type: 'thinking', thinking: 'PRIVATE_CANARY'}];
  const result = ms => ({type: 'user', timestamp: at(ms), message: {content: [{type: 'tool_result', content: 'PRIVATE_CANARY'}]}});
  const late = read([prompt(-6000), step(-5900, 'tool_use', [{type: 'text', text: 'PRIVATE_CANARY. Merge now?'}]), result(-5800)]);
  assert.equal(turnWord(late, false, NOW), 'open');
  const done = read([step(-5700, 'end_turn', think)], {...late});
  assert.equal(done.turn, 'asks');
  // a first scan reads the end of the file, then its backlog again, so the last record is noted twice
  assert.equal(read([step(-5700, 'end_turn', think)], done).turn, 'asks');
  // a later turn without a prompt record and without text forgets the question
  assert.equal(read([result(-5600), step(-5500, 'end_turn', think)], {...done}).turn, 'ended');
  assert.equal(read([{type: 'system', subtype: 'turn_duration', timestamp: at(-5700)}], {...late}).turn, 'asks');
  assert.equal(read([step(-5700, 'tool_use', [{type: 'text', text: 'Checking.'}]), result(-5600), step(-5500, 'end_turn', think)], {...late}).turn, 'ended');
  assert.equal(read([prompt(-5000), step(-4900, 'end_turn', think)], {...late}).turn, 'ended');
  const other = read([{type: 'event_msg', timestamp: at(-900), payload: {type: 'task_complete', last_agent_message: 'PRIVATE_CANARY?'}}]);
  assert.equal(other.turn, 'asks');
  assert.equal(read([codex(-800, 'task_started'), {type: 'event_msg', timestamp: at(-700), payload: {type: 'turn_aborted', last_agent_message: 'PRIVATE_CANARY?'}}], other).turn, 'ended');
  assert.equal(read([{type: 'event_msg', timestamp: at(-600), payload: {type: 'task_complete', last_agent_message: null}}], other).turn, 'ended');
  assert.ok(!JSON.stringify([facts, other]).includes('PRIVATE_CANARY'));
});

test('an older record, a record from the future and the file of a subagent do not change the turn', () => {
  const facts = read([answer(-1000, 'end_turn')]);
  // the end of a file is read before its backlog
  read([answer(-5000, 'tool_use', 'claude-older-0'), prompt(-4000)], facts);
  assert.deepEqual(facts, {at: NOW - 1000, main: NOW - 1000, model: 'claude-fixture-1', turn: 'ended'});
  read([prompt(120000), {type: 'user', timestamp: 'PRIVATE_CANARY', permissionMode: 'default'}, {type: 'user', permissionMode: 'default'}, null, 'text'], facts);
  assert.equal(facts.turn, 'ended'); assert.equal(facts.at, NOW - 1000);
  read([answer(-100, 'tool_use', 'claude-subagent-9')], facts, false);
  assert.deepEqual(facts, {at: NOW - 100, main: NOW - 1000, model: 'claude-fixture-1', turn: 'ended'});
});

test('a turn that ended while its own background command runs reads open until the command ends', () => {
  const started = {type: 'user', timestamp: at(-QUIET * 2), toolUseResult: {backgroundTaskId: 'bg1', stdout: 'PRIVATE_CANARY'}, message: {content: [{type: 'tool_result', content: 'PRIVATE_CANARY'}]}};
  const notice = (ms, id, type = 'queue-operation') => type === 'user' ? {type, timestamp: at(ms), message: {content: `<task-notification>\n<task-id>${id}</task-id>\n<status>completed</status>`}}
    : {type, operation: 'enqueue', timestamp: at(ms), content: `<task-notification>\n<task-id>${id}</task-id>\n<status>completed</status>\n<summary>PRIVATE_CANARY</summary>`};
  const facts = read([started, answer(-QUIET * 2 + 1000, 'end_turn')]);
  read([{type: 'queue-operation', operation: 'enqueue', timestamp: at(-2000), content: '<task-notification>\n<task-id>bg1</task-id>\n<summary>waits for input</summary>'}], facts);
  assert.equal(turnWord(facts, false, NOW), 'open', 'a notice without a final status keeps the command running');
  const flood = {type: 'queue-operation', operation: 'enqueue', timestamp: at(-1500), content: '<task-notification>'.repeat(50000)}, began = performance.now();
  read([flood], facts); assert.ok(performance.now() - began < 200, 'a long record does not block the scan');
  assert.equal(facts.turn, 'ended'); assert.equal(turnWord(facts, false, NOW), 'open', 'a running background command keeps the session working, also past the quiet time');
  assert.ok(!JSON.stringify(facts).includes('PRIVATE_CANARY'));
  read([notice(-1000, 'other')], facts); assert.equal(turnWord(facts, false, NOW), 'open', 'another command ending changes nothing');
  read([notice(-500, 'bg1')], facts); assert.equal(turnWord(facts, false, NOW), 'ended', 'its end notice ends the work');
  const user = read([started, answer(-QUIET * 2 + 1000, 'end_turn'), notice(-500, 'bg1', 'user')]); assert.equal(turnWord(user, false, NOW), 'ended', 'a notice that starts a turn also ends it');
  assert.equal(turnWord(read([started, answer(-QUIET * 2 + 1000, 'end_turn')]), false, NOW - QUIET * 2 + BACKGROUND), 'ended', 'a lost notice counts for an hour only');
  assert.equal(turnWord(read([{...started, toolUseResult: {backgroundTaskId: '../PRIVATE'}}, answer(-1000, 'end_turn')]), false, NOW), 'ended', 'an invalid id is ignored');
});

test('an open turn reads quiet after five minutes without a record, unless a tool call still runs', () => {
  const open = ms => read([answer(ms, 'tool_use')]);
  assert.equal(turnWord(open(-QUIET + 1000), false, NOW), 'open');
  assert.equal(turnWord(open(-QUIET - 1000), false, NOW), 'quiet');
  assert.equal(turnWord(open(-QUIET - 1000), true, NOW), 'open');
  // a subagent that still writes keeps its session from reading quiet
  assert.equal(turnWord(read([answer(-1000, 'tool_use')], open(-QUIET - 1000), false), false, NOW), 'open');
  assert.equal(turnWord(read([answer(-QUIET - 1000, 'end_turn')]), false, NOW), 'ended');
  assert.equal(turnWord({}, false, NOW), ''); assert.equal(turnWord({turn: 'PRIVATE_CANARY', at: 0}, false, NOW), '');
});

test('a timing row belongs to the one session with its folder name and tool, and every other case reads unknown', () => {
  const session = (name, tool = 'Claude Code') => ({id: 'spruce:' + name + tool.length, name, tool, mode: 'unknown'});
  const sessions = [session('work'), session('work', 'Codex'), session('twin'), session('twin'), session('alone'), session('free')];
  const row = (name, tool, extra = {}) => ({name, tool, state: 'known', stage: 'proof', stepStartedAt: 100, expectedFinishAt: 900, extraRounds: 2, startedAt: 50, estimateSessions: 6, stepUsualSeconds: 240, stepUsualSessions: 5, manager: 'lead', managerHost: 'mac', ...extra});
  joinProgress(sessions, [row('work', 'claude'), row('work', 'codex', {state: 'unknown', stage: null}), row('twin', 'claude'), row('ghost', 'claude')]);
  assert.deepEqual(sessions[0], {id: 'spruce:work11', name: 'work', tool: 'Claude Code', mode: 'spine', manager: 'lead', managerHost: 'mac', stage: 'proof', stepStartedAt: 100, expectedFinishAt: 900, rounds: 2, startedAt: 50, estimateSessions: 6, stepUsualSeconds: 240, stepUsualSessions: 5});
  // a row without a known state names the manager only
  assert.deepEqual(sessions[1], {id: 'spruce:work5', name: 'work', tool: 'Codex', mode: 'unknown', manager: 'lead', managerHost: 'mac'});
  for (const untouched of sessions.slice(2)) assert.deepEqual(Object.keys(untouched), ['id', 'name', 'tool', 'mode']);
});

test('a manager saved at launch stays over the manager of the timing row', () => {
  const sessions = [{id: 'spruce:w', name: 'w', tool: 'Claude Code', mode: 'unknown', manager: 'Arlo', managerHost: 'mac'}];
  joinProgress(sessions, [{name: 'w', tool: 'claude', state: 'known', stage: 'proof', manager: 'run_x', managerHost: 'spruce'}]);
  assert.deepEqual([sessions[0].manager, sessions[0].managerHost, sessions[0].stage], ['Arlo', 'mac', 'proof']);
});

test('an orphaned terminal takes no timing row and leaves its live copy the one match', () => {
  const sessions = [{id: 'spruce:old', name: 'work', tool: 'Claude Code', status: 'orphaned'}, {id: 'spruce:new', name: 'work', tool: 'Claude Code', status: 'connected'}];
  joinProgress(sessions, [{name: 'work', tool: 'claude', state: 'known', stage: 'proof', manager: null}]);
  assert.deepEqual(sessions.map(s => s.stage), [undefined, 'proof']);
});

test('a session starts or ends only between two complete inventories, and an end after harvest steps reads as a harvest', () => {
  const session = (name, stage = '') => ({id: 'spruce:' + name, stage}), step = (name, word) => ({sender: 'spruce:' + name, kind: 'command', step: word});
  const first = compareInventory(undefined, [session('one'), session('two')], [], true, 'spruce', NOW);
  assert.deepEqual(first, {inventory: {'spruce:one': 'open', 'spruce:two': 'open'}, events: []});
  // a failed or cut inventory compares nothing and keeps the one before
  assert.deepEqual(compareInventory(first.inventory, [], [], false, 'spruce', NOW), first);
  const second = compareInventory(first.inventory, [session('two'), session('new')], [step('two', 'merge'), step('new', 'push')], true, 'spruce', NOW + 10000);
  assert.deepEqual(second.inventory, {'spruce:two': 'steps', 'spruce:new': 'open'});
  assert.deepEqual(second.events.map(event => [event.id, event.kind, event.sender, event.receiver, event.reason, event.time]),
    [[`spruce:new:start:${NOW + 10000}`, 'session start', 'spruce:new', 'spruce', undefined, at(10000)], [`spruce:one:end:${NOW + 10000}`, 'session end', 'spruce:one', 'spruce', undefined, at(10000)]]);
  // the harvest steps count in a later collection too, and so does the last stage
  const third = compareInventory(second.inventory, [session('two'), session('new', 'finalize')], [], true, 'spruce', NOW + 20000);
  assert.deepEqual([third.inventory, third.events], [{'spruce:two': 'steps', 'spruce:new': 'finalize'}, []]);
  const last = compareInventory(third.inventory, [], [], true, 'spruce', NOW + 30000);
  assert.deepEqual(last.events.map(event => [event.sender, event.kind, event.reason]), [['spruce:two', 'session end', 'harvest'], ['spruce:new', 'session end', 'harvest']]);
  const checked = validateSnapshot({version: 2, epoch: 'fixture', sequence: 0, sessions: [], contexts: [], aliases: {}, events: [...second.events, ...last.events], host: {id: 'spruce', status: 'live'}}, 'spruce');
  assert.deepEqual(checked.events.map(event => [event.kind, event.reason]), [['session start', null], ['session end', null], ['session end', 'harvest'], ['session end', 'harvest']]);
  // a broken cursor reads as a first collection, and one collection reports a bounded number of changes
  for (const broken of [null, 'PRIVATE_CANARY', ['spruce:one'], 7]) assert.deepEqual(compareInventory(broken, [session('one')], [], true, 'spruce', NOW).events, []);
  const many = Array.from({length: CHANGE_LIMIT + 10}, (_, index) => session('s' + index));
  assert.equal(compareInventory({}, many, [], true, 'spruce', NOW).events.length, CHANGE_LIMIT);
  assert.equal(compareInventory(Object.fromEntries(many.map(item => [item.id, 'open'])), [], [], true, 'spruce', NOW).events.length, CHANGE_LIMIT);
});

test('TodoWrite and Codex update_plan record only bounded integer counts and keep step text out', () => {
  const todo = (ms, todos) => ({type: 'assistant', timestamp: at(ms), message: {stop_reason: 'tool_use', content: [
    {type: 'tool_use', id: 'tu1', name: 'TodoWrite', input: {todos}}]}});
  const facts = read([todo(-5000, [
    {content: 'PRIVATE_CANARY step 1', status: 'completed', activeForm: 'PRIVATE_CANARY'},
    {content: 'PRIVATE_CANARY step 2', status: 'in_progress'},
    {content: 'PRIVATE_CANARY step 3', status: 'pending'}])]);
  assert.deepEqual([facts.todoDone, facts.todoTotal], [1, 3]);
  // Subagent TodoWrite and empty/oversized lists must not overwrite the main session checklist.
  read([todo(-4000, [{content: 'PRIVATE_CANARY', status: 'completed'}])], facts, false);
  read([todo(-3000, []), todo(-2900, Array.from({length: 201}, () => ({content: 'x', status: 'pending'})))], facts);
  assert.deepEqual([facts.todoDone, facts.todoTotal], [1, 3]);
  assert.ok(!JSON.stringify(facts).includes('PRIVATE_CANARY'));
  // Codex response_item function_call update_plan and event_msg plan_update.
  const codexCall = read([{type: 'response_item', timestamp: at(-2000), payload: {type: 'function_call', name: 'update_plan',
    arguments: JSON.stringify({explanation: 'PRIVATE_CANARY', plan: [{step: 'PRIVATE_CANARY a', status: 'completed'}, {step: 'PRIVATE_CANARY b', status: 'completed'}, {step: 'PRIVATE_CANARY c', status: 'pending'}]})}}]);
  assert.deepEqual([codexCall.todoDone, codexCall.todoTotal], [2, 3]);
  read([{type: 'event_msg', timestamp: at(-1000), payload: {type: 'plan_update', explanation: 'PRIVATE_CANARY',
    plan: [{step: 'PRIVATE_CANARY', status: 'completed'}, {step: 'PRIVATE_CANARY', status: 'completed'}]}}], codexCall);
  assert.deepEqual([codexCall.todoDone, codexCall.todoTotal], [2, 2]);
  assert.ok(!JSON.stringify(codexCall).includes('PRIVATE_CANARY'));
});

test('Antigravity records set model, turn and string-encoded update_steps counts from created_at without private text', () => {
  const agyPlan = (ms, content, toolCalls = [], model = 'gemini-4-neon-high') => ({
    type: 'PLANNER_RESPONSE', step_index: 1, status: 'DONE', created_at: at(ms), model, content, tool_calls: toolCalls});
  const steps = JSON.stringify([
    {title: 'PRIVATE_CANARY one', status: 'done'},
    {title: 'PRIVATE_CANARY two', status: 'in_progress'},
    {title: 'PRIVATE_CANARY three', status: 'pending'}]);
  const facts = read([
    {type: 'USER_INPUT', created_at: at(-5000), status: 'DONE', content: 'PRIVATE_CANARY'},
    agyPlan(-4000, 'PRIVATE_CANARY working', [{name: 'update_steps', args: {steps}}]),
    {type: 'GENERIC', created_at: at(-3000), status: 'DONE', content: 'PRIVATE_CANARY'}]);
  assert.deepEqual([facts.model, facts.turn, facts.todoDone, facts.todoTotal], ['gemini-4-neon-high', 'open', 1, 3]);
  assert.equal(read([agyPlan(-2000, 'PRIVATE_CANARY done.')], facts).turn, 'ended');
  assert.equal(read([agyPlan(-1000, 'PRIVATE_CANARY\n\n**Your call**\n\nReply go.')], facts).turn, 'asks');
  assert.equal(read([{type: 'SYSTEM_MESSAGE', created_at: at(-500), status: 'DONE', content: 'PRIVATE_CANARY'}], facts).turn, 'open');
  // Subagent agy record updates at only, never main turn or checklist.
  read([agyPlan(-100, 'PRIVATE_CANARY?', [{name: 'update_steps', args: {steps: '[{"title":"x","status":"done"}]'}}], 'gemini-sub-1')], facts, false);
  assert.deepEqual([facts.model, facts.turn, facts.todoDone, facts.todoTotal, facts.at], ['gemini-4-neon-high', 'open', 1, 3, NOW - 100]);
  assert.ok(!JSON.stringify(facts).includes('PRIVATE_CANARY'));
});
