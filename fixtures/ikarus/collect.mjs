import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {execFileSync} from 'node:child_process';
import {mkdirSync, writeFileSync, readFileSync, statSync, utimesSync, chmodSync} from 'node:fs';
import {join} from 'node:path';

const [binary, directory] = process.argv.slice(2);
const home = process.env.HOME, workspace = join(home, 'garden');
const launch = join(home, '.local/state/slop/launch'), sessions = join(home, '.codex/sessions');
const config = join(workspace, '.slopmeister-config');
const key = createHash('sha256').update(workspace).digest('hex');
const id = 'a4d184fc-ef88-4ee9-9316-383efbf02a43';
const save = (path, data) => writeFileSync(path, JSON.stringify(data), {mode: 0o600});
for (const path of [launch, sessions, config]) mkdirSync(path, {recursive: true});
save(join(launch, key + '.json'), {workspace, session_id: id, tool: 'codex', state: 'confirmed'});
save(join(config, 'state.json'), {worktree: workspace, directory: true, plot: 'garden', manager_run: 'bot:Fern'});
const timestamp = new Date(Math.floor(Date.now() / 1000) * 1000 - 400).toISOString();
const records = [
  {type: 'response_item', payload: {type: 'message', role: 'user', content: [{type: 'input_text', text: '<environment_context>omit-me'}]}},
  {type: 'event_msg', payload: {type: 'user_message', message: 'Mode: spine\n\nomit-me'}},
  {type: 'turn_context', payload: {model: 'example-1'}},
  {type: 'event_msg', payload: {type: 'plan_update', plan: [{step: 'omit-me', status: 'completed'}, {status: 'pending'}]}},
  {type: 'event_msg', payload: {type: 'item_completed', item: {type: 'CommandExecution', status: 'completed', command: ['git', 'omit-me'], exit_code: 0}}},
  {type: 'event_msg', payload: {type: 'task_complete', last_agent_message: 'omit-me?'}},
];
writeFileSync(join(sessions, id + '.jsonl'), records.map(r => JSON.stringify({...r, timestamp}) + '\n').join(''));
const file = join(home, 'inventory.json');
// Replay remains offline. Read the completion from a real log and the record of the workspace removal.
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
// An older session of the same folder reached a later step. Only the session number joins, so the shown one keeps its own.
const history = [reading, {...reading, name: 'garden', session: id, start: 1700000000, entered: {frame: 1700000000, 'diff-review': 1700000020}},
  {...reading, name: 'garden', session: id.replace(/3$/, '5')}];
// One agent as Orca lists it. Its answer also carries prompts, which must stay on the machine.
const agent = (address, state, agentType = 'codex') => ({address, state, agentType, hasLivePty: true, orcaSessionId: done, prompt: 'omit-me', lastAssistantMessage: 'omit-me'});
const worktrees = [{path: workspace, branch: 'refs/heads/feature/pond', preview: 'omit-me', agents: [agent('term_1', 'done')]},
  {path: workspace, branch: '', agents: [agent('term_2', 'blocked', 'claude'), agent('term_3', 'done', 'claude'), agent('term_2', 'working', 'claude'), agent('', 'working', 'claude'),
    {...agent('term_4', 'working', 'claude'), hasLivePty: false}]},
  {path: join(home, 'bots/fern'), botHome: true, bot: 'Fern', agents: [agent('term_5', 'working')]}];
// Orca lists the bots of a paired machine too and names that machine. A bot folder can carry the number of the bot.
const bots = [{id: 'bot-1', name: 'Fern', agent: 'claude'}, {id: 'bot-2', name: 'Moss', agent: 'claude'},
  {id: 'bot-3', name: 'Heath', agent: 'claude', server: {name: 'oak', on: 'oak'}}];
const moss = join(home, '.orca/bots/moss-bot-2'), avatar = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=';
mkdirSync(moss, {recursive: true});
writeFileSync(join(moss, 'avatar.png'), Buffer.from(avatar, 'base64'));
save(file, {history, worktrees, bots,
  runs: [{id: 'run_1', coordinator_handle: 'term_1'}], messages: [{id: 'msg_1', type: 'question', subject: 'omit-me', from_handle: 'term_1'}]});
function sample() {
  execFileSync(binary, ['collect', '--recording', file], {env: {HOME: home, IKARUS_HOST: 'pine', IKARUS_DISPATCHER: 'Heath', IKARUS_PUBLISH_DIR: directory}});
  const body = readFileSync(join(directory, 'pine.json'), 'utf8');
  assert(!body.includes('omit-me') && !body.includes(home));
  const value = JSON.parse(body);
  return value;
}
const first = sample(), worker = first.sessions[0];
// A done session leaves the scene unless it asks. An agent without an address counts under its session number, and a working one is never dropped.
assert.deepEqual(first.sessions.map(s => [s.id, s.tool, s.state]), [['pine:term_1', 'Codex', 'done'], ['pine:term_2', 'Claude Code', 'waiting'],
  [`pine:orca_session_id:${done}`, 'Claude Code', 'working'], ['pine:bot:Fern', 'Claude Code', 'working'], ['pine:bot:Moss', 'Claude Code', 'done']]);
assert.deepEqual(first.sessions.slice(3).map(s => [s.role, s.manager, s.managerHost, s.icon ?? '']), [['bot', 'Heath', 'oak', ''], ['bot', 'Heath', 'oak', avatar]]);
// A branch links GitHub events to its worker. No branch and an unknown one are not the same.
assert.deepEqual(first.sessions.map(s => s.branch), ['feature/pond', '', '', undefined, undefined]);
assert.equal('platform' in first, false);
// The launcher recorded the Codex session of this workspace. An agent of another tool there has no step, and that is no failed reading.
assert.equal(first.host.status, 'live');
assert.equal(first.sessions[1].stage, '');
assert.equal(first.host.finished.tasks.length, 1);
assert.deepEqual(first.host.finished.tasks[0], {name: 'orchard', tool: 'Codex', project: 'plants', start: reading.start, end: reading.end, seconds: 40, earlier: false});
assert.deepEqual(first.host.progress, {status: 'read', sessions: 3});
assert.equal(first.aliases['pine:run:run_1'], 'pine:term_1');
assert.deepEqual(first.events.map(e => e.kind), ['request', 'command']);
assert.equal(first.events[1].program, 'git');
assert.deepEqual([worker.mode, worker.stage, worker.stepStartedAt, worker.startedAt], ['spine', 'diff-review', 1700000020, 1700000000]);
assert.deepEqual([worker.manager, worker.managerHost], ['Fern', 'pine']);
assert.deepEqual([worker.turn, worker.todoDone, worker.todoTotal, worker.model], ['asks', 1, 2, 'example-1']);
assert.equal(statSync(join(directory, '.slop-cursor.json')).mode & 0o777, 0o600);
// A repeated proof after the end review does not move the step back, and a failed review is a step too.
const gate = (name, at, round = 1) => ({name, round, last_transition_at: at});
save(join(config, 'stages.json'), [gate('plan_review', 1700000001), gate('deliver', 1700000005), gate('end_review_failed', 1700000030), gate('proof', 1700000040, 2)]);
const second = sample();
assert.equal(second.sequence, first.sequence + 1);
assert.deepEqual(second.events.map(e => e.kind), ['request']);
assert.deepEqual([second.sessions[0].stage, second.sessions[0].stepStartedAt, second.sessions[0].rounds], ['diff-review', 1700000030, 2]);
assert.equal(second.sessions[0].turn, 'asks');
const original = readFileSync(file);
save(file, {});
const partial = sample();
assert.equal(partial.host.status, 'partial');
assert.equal(partial.host.sources.terminals, false);
writeFileSync(file, original);
assert.deepEqual(sample().events.map(e => e.kind), ['request']);
// Without timing the gates alone say the step. A finished plan review means that the worker builds.
save(join(config, 'stages.json'), [gate('plan_review_failed', 1700000001), gate('plan_review', 1700000002)]);
save(file, {worktrees});
const gates = sample();
assert.deepEqual([gates.sessions[0].stage, gates.host.progress.status, gates.host.finished.status], ['implement', 'off', 'off']);
assert.equal(gates.sessions[0].startedAt, Math.round(Date.parse(timestamp) / 1000));
// Claude waits for a permission. Orca calls the session done, and only the private file of the hook says that it needs a person.
const shed = join(home, 'shed'), asking = 'a4d184fc-ef88-4ee9-9316-383efbf02a46', projects = join(home, '.claude/projects/shed');
const signals = join(home, '.local/state/slopmeister/prompt-signals'), signal = join(signals, `claude-${asking}.json`);
for (const path of [shed, projects, signals]) mkdirSync(path, {recursive: true, mode: 0o700});
save(join(launch, createHash('sha256').update(shed).digest('hex') + '.json'), {workspace: shed, session_id: asking, tool: 'claude', state: 'confirmed'});
writeFileSync(join(projects, asking + '.jsonl'), JSON.stringify({type: 'user', timestamp, message: {content: 'Mode: freeform\n\nomit-me'}}) + '\n');
save(file, {worktrees: [{path: shed, agents: [agent('term_6', 'done', 'claude')]}]});
const waiting = {session_id: asking, tool: 'claude', state: 'waiting', since: timestamp};
const turns = () => sample().sessions.map(s => [s.turn, s.mode]);
save(signal, waiting);
assert.deepEqual(turns(), [['approval', 'freeform']]);
save(signal, {...waiting, session_id: id});
assert.deepEqual(turns(), []);
save(signal, waiting);
chmodSync(signal, 0o644);
assert.deepEqual(turns(), []);
// Without a question the done session is gone. An open question for one more review keeps it, because the question stands on its card.
const recorded = JSON.parse(readFileSync(file));
save(file, {...recorded, reviews: ['term_6']});
assert.deepEqual(sample().sessions.map(s => [s.id, s.state]), [['pine:term_6', 'done']]);
save(file, {...recorded, reviews: ['term_7']});
assert.deepEqual(turns(), []);
