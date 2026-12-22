import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {execFileSync} from 'node:child_process';
import {mkdirSync, writeFileSync, readFileSync, statSync, utimesSync} from 'node:fs';
import {join} from 'node:path';
import {parseProgress, parseFinished, finishedFor} from '../../host/ikarus/progress.mjs';
import {joinProgress} from '../../host/ikarus/facts.mjs';

const [binary, directory] = process.argv.slice(2);
const home = process.env.HOME, workspace = join(home, 'garden');
const launch = join(home, '.local/state/slop/launch'), sessions = join(home, '.codex/sessions');
const config = join(workspace, '.slopmeister-config');
const key = createHash('sha256').update(workspace).digest('hex');
const id = 'a4d184fc-ef88-4ee9-9316-383efbf02a43';
const save = (path, data) => writeFileSync(path, JSON.stringify(data), {mode: 0o600});
for (const path of [launch, sessions, config]) mkdirSync(path, {recursive: true});
save(join(launch, key + '.json'), {workspace, session_id: id, tool: 'codex', state: 'confirmed'});
save(join(config, 'state.json'), {worktree: workspace, directory: true, plot: 'garden', mode: 'spine'});
const timestamp = new Date().toISOString();
const records = [
  {type: 'turn_context', payload: {model: 'example-1'}},
  {type: 'event_msg', payload: {type: 'plan_update', plan: [{step: 'omit-me', status: 'completed'}, {status: 'pending'}]}},
  {type: 'event_msg', payload: {type: 'item_completed', item: {type: 'CommandExecution', status: 'completed', command: ['git', 'omit-me'], exit_code: 0}}},
  {type: 'event_msg', payload: {type: 'task_complete', last_agent_message: 'omit-me?'}},
];
writeFileSync(join(sessions, id + '.jsonl'), records.map(r => JSON.stringify({...r, timestamp}) + '\n').join(''));
const file = join(home, 'inventory.json');
// Replay remains offline. Read the completion from a real log and the record of the workspace removal.
const row = {name: 'garden', tool: 'codex', state: 'known', stage: 'diff-review',
  step_started_at: 1700000020, started_at: 1700000000, extra_rounds: 1};
const end = Math.floor(Date.now() / 1000);
const done = 'a4d184fc-ef88-4ee9-9316-383efbf02a44';
const log = [
  {type: 'session_meta', payload: {cwd: join(home, 'plants/.worktrees/orchard'), id: done}},
  {type: 'event_msg', payload: {type: 'user_message', message: 'Mode: spine\n\nomit-me'}},
  {type: 'response_item', payload: {type: 'function_call', name: 'exec_command', arguments: JSON.stringify({cmd: 'slop review run --mode diff'})}},
  {type: 'event_msg', payload: {type: 'agent_message', message: '**Result** ready **Your move**'}},
  {type: 'event_msg', payload: {type: 'task_complete'}},
  {type: 'event_msg', payload: {type: 'user_message', message: '/harvest'}},
  {type: 'event_msg', payload: {type: 'task_complete'}},
];
writeFileSync(join(sessions, done + '.jsonl'), log.map((r, i) =>
  JSON.stringify({...r, timestamp: new Date((end - 60 + i * 10) * 1000).toISOString()}) + '\n').join(''));
const removals = join(home, '.local/state/slop/retirement'), removal = join(removals, 'orchard.log');
mkdirSync(removals);
writeFileSync(removal, `omit-me\nworkspace removed, branches kept: ${log[0].payload.cwd}\n`);
utimesSync(removal, end - 5, end - 5);
const patterns = join(home, 'private-patterns');
function timing() {
  const output = execFileSync(binary, ['spine-timing', '--since', new Date((end - 3600) * 1000).toISOString()],
    {encoding: 'utf8', env: {HOME: home, SLOPMEISTER_PRIVATE_PATTERNS: patterns}});
  assert(!output.includes('omit-me') && !output.includes(home));
  return JSON.parse(output);
}
assert.equal(timing().name, null);
writeFileSync(patterns, 'orchard|plants', {mode: 0o600});
assert(!JSON.stringify(timing()).match(/orchard|plants/));
writeFileSync(patterns, 'omit-me');
const reading = timing();
assert.equal(reading.entered.finalize, end - 5);
assert.equal(reading.stages['diff-review'].model, 20);
assert.equal(reading.repo, 'plants');
assert.equal(reading.name, 'orchard');
const history = [reading, {...reading, name: 'garden', session: id}];
// One agent as Orca lists it. Its answer also carries prompts, which must stay on the machine.
const agent = (address, state, agentType = 'codex') => ({address, state, agentType, hasLivePty: true, orcaSessionId: done, prompt: 'omit-me', lastAssistantMessage: 'omit-me'});
const worktrees = [{path: workspace, preview: 'omit-me', agents: [agent('term_1', 'done')]},
  {path: workspace, agents: [agent('term_2', 'blocked', 'claude'), agent('term_3', 'done', 'claude'), agent('term_2', 'working', 'claude'), agent('', 'working', 'claude'),
    {...agent('term_4', 'working', 'claude'), hasLivePty: false}]},
  {path: join(home, 'bots/fern'), botHome: true, bot: 'Fern', agents: [agent('term_5', 'working')]}];
const bots = [{id: 'bot-1', name: 'Fern', agent: 'claude'}, {id: 'bot-2', name: 'Moss', agent: 'claude'}];
save(file, {history, worktrees, bots,
  runs: [{id: 'run_1', coordinator_handle: 'term_1'}], messages: [{id: 'msg_1', type: 'question', subject: 'omit-me', from_handle: 'term_1'}], progress: [row]});
function sample() {
  execFileSync(binary, ['collect', '--recording', file], {env: {HOME: home, IKARUS_HOST: 'pine', IKARUS_PUBLISH_DIR: directory}});
  const body = readFileSync(join(directory, 'pine.json'), 'utf8');
  assert(!body.includes('omit-me') && !body.includes(home));
  const value = JSON.parse(body);
  return value;
}
const first = sample(), worker = first.sessions[0];
// A done session leaves the scene unless it asks. An agent without an address counts under its session number, and a working one is never dropped.
assert.deepEqual(first.sessions.map(s => [s.id, s.tool, s.state]), [['pine:term_1', 'Codex', 'done'], ['pine:term_2', 'Claude Code', 'waiting'],
  [`pine:orca_session_id:${done}`, 'Claude Code', 'working'], ['pine:bot:Fern', 'Claude Code', 'working'], ['pine:bot:Moss', 'Claude Code', 'done']]);
// The launcher recorded the Codex session of this workspace. An agent of another tool there has no step, and that is no failed reading.
assert.equal(first.host.status, 'live');
assert.equal(first.sessions[1].stage, '');
const tasks = parseFinished(history.map(r => JSON.stringify(r)).join('\n'), Date.now());
assert.deepEqual(first.host.finished, finishedFor({status: 'read', at: Date.now(), tasks},
  {inventoryComplete: true, sessions: [worker]}, Date.now()));
assert.equal(first.host.finished.tasks.length, 1);
assert.equal(first.host.finished.tasks[0].seconds, 40);
assert.equal(first.aliases['pine:run:run_1'], 'pine:term_1');
assert.deepEqual(first.events.map(e => e.kind), ['request', 'command']);
assert.equal(first.events[1].program, 'git');
const reference = {name: 'garden', tool: 'Codex'};
joinProgress([reference], parseProgress(JSON.stringify(row)));
for (const key of ['stage', 'stepStartedAt', 'rounds', 'startedAt']) assert.equal(worker[key], reference[key]);
assert.deepEqual([worker.turn, worker.todoDone, worker.todoTotal, worker.model], ['asks', 1, 2, 'example-1']);
assert.equal(statSync(join(directory, '.slop-cursor.json')).mode & 0o777, 0o600);
save(join(config, 'stages.json'), [{name: 'accept', round: 2, last_transition_at: 1700000001}]);
const second = sample();
assert.equal(second.sequence, first.sequence + 1);
assert.deepEqual(second.events.map(e => e.kind), ['request']);
assert.equal(second.sessions[0].stage, 'accept');
assert.equal(second.sessions[0].turn, 'asks');
const original = readFileSync(file);
save(file, {});
const partial = sample();
assert.equal(partial.host.status, 'partial');
assert.equal(partial.host.sources.terminals, false);
writeFileSync(file, original);
assert.deepEqual(sample().events.map(e => e.kind), ['request']);
