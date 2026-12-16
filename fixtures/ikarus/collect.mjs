import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {execFileSync} from 'node:child_process';
import {mkdirSync, writeFileSync, readFileSync, statSync} from 'node:fs';
import {join} from 'node:path';
import {validateSnapshot} from '../../host/ikarus/snapshot.mjs';
import {parseProgress, parseFinished, finishedFor} from '../../host/ikarus/progress.mjs';
import {joinProgress} from '../../host/ikarus/facts.mjs';

const [binary, directory] = process.argv.slice(2);
const home = process.env.HOME, workspace = join(home, 'garden');
const launch = join(home, '.local/state/slopmeister/launch'), sessions = join(home, '.codex/sessions');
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
// Use the timing producer itself for a recorded sequence of review and retry events.
const row = JSON.parse(execFileSync('python3', ['-c', `
import json
from slopmeister.threads.timing.events import Session
from slopmeister.threads.timing.progress import timings
session = Session(tool="codex", mode="spine", activity=[1700000000, 1700000040],
                  command_starts=[(1700000010, "review-plan"), (1700000020, "review-diff"), (1700000030, "review-diff")])
print(json.dumps(dict(name="garden", tool=session.tool, **timings(session, 1700000040))))
`]));
const end = Math.floor(Date.now() / 1000);
const history = ['garden', 'orchard'].map((name, i) => ({name, tool: 'codex', session: 'fixture' + i, repo: 'plants',
  start: end - 180, end, entered: {finalize: end - 1}, stages: {implement: {model: 10, tool: 4, wait_operator: 40}}}));
save(file, {history, terminals: [{agentIdentity: 'codex', handle: 'term_1', worktreePath: workspace, connected: true, preview: 'omit-me'}],
  runs: [{id: 'run_1', coordinator_handle: 'term_1'}], messages: [{id: 'msg_1', type: 'question', subject: 'omit-me', from_handle: 'term_1'}], progress: [row]});
function sample() {
  execFileSync(binary, ['collect', '--recording', file], {env: {HOME: home, IKARUS_HOST: 'pine', IKARUS_PUBLISH_DIR: directory}});
  const body = readFileSync(join(directory, 'pine.json'), 'utf8');
  assert(!body.includes('omit-me') && !body.includes(home));
  const value = JSON.parse(body);
  assert.deepEqual(value, validateSnapshot(value, 'pine'));
  return value;
}
const first = sample(), worker = first.sessions[0];
assert.equal(first.host.status, 'live');
const tasks = parseFinished(history.map(r => JSON.stringify(r)).join('\n'), Date.now());
assert.deepEqual(first.host.finished, finishedFor({status: 'read', at: Date.now(), tasks},
  {inventoryComplete: true, sessions: [worker]}, Date.now()));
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
