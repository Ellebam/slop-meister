// The real collector and the real viewer with a CI computer that sends no agents and no metrics, and an invented GitHub. Every name here is made up.
import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {mkdirSync, writeFileSync} from 'node:fs';
import {dirname, join} from 'node:path';
import {setTimeout as delay} from 'node:timers/promises';
import {viewer} from './viewer.mjs';
import {LiveState} from '../../host/ikarus/live-state.mjs';

const [binary, directory] = process.argv.slice(2), home = process.env.HOME, bin = join(home, 'tools'), answers = join(home, 'answers.mjs');
for (const path of [bin, directory]) mkdirSync(path, {recursive: true, mode: 0o750});
const github = value => writeFileSync(answers, 'export default ' + JSON.stringify(value));
writeFileSync(join(bin, 'gh'), `#!${process.execPath}
import(${JSON.stringify(answers)}).then(({default: lists}) => {
  if (!lists) process.exit(1);
  const path = process.argv.at(-1), body = path.includes('/jobs?') ? {jobs: lists.jobs} : path.includes('/actions/runs?') ? {workflow_runs: lists.runs} : [];
  process.stdout.write('HTTP/2.0 200 X\\r\\n\\r\\n' + JSON.stringify(body));
});
`, {mode: 0o755});

const jobs = ['in_progress', 'in_progress', 'queued'].map((status, i) => ({id: 11 + i, status, conclusion: null, labels: ['linux', 'own'], completed_at: null}));
const runs = [{id: 1, run_attempt: 1, status: 'in_progress', conclusion: null, updated_at: new Date().toISOString(), head_branch: 'pond', repository: {id: 1}, head_repository: {id: 1}}];
// The computer that runs the CI, and how it reads among the computers.
for (const [computer, rows] of [['willow', [{id: 'willow', label: 'Old Willow', state: 'unknown', sampledAt: null, cpu: null, memory: null}]], ['pine', []]]) {
  github(null);
  const config = {}, view = await viewer(directory, new LiveState({host: 'pine', senders: [], labels: {willow: 'Old Willow'}}), config);
  const collector = spawn(binary, ['collect', '--continuous'], {stdio: 'inherit', env: {HOME: home, PATH: `${bin}:${dirname(process.execPath)}:/usr/bin:/bin`, IKARUS_HOST: 'pine', IKARUS_PUBLISH_DIR: directory,
    IKARUS_GITHUB_REPOSITORIES: 'garden/shed', IKARUS_RUNNER_LABEL: 'own', IKARUS_RUNNER_COMPUTER: computer, IKARUS_PLATFORM_SECONDS: '1'}});
  const ended = new Promise(resolve => collector.once('exit', resolve));
  const until = async check => { for (const end = Date.now() + 20000; ; await delay(100)) { const block = (await (await fetch(config.origin + '/api/state')).json()).platform; if (block?.ci.computer === computer && check(block)) return block; assert.ok(Date.now() < end, JSON.stringify(block)); } };
  try {
    // GitHub does not answer. The computer is there, and its list is empty and unknown.
    const silent = await until(() => true);
    assert.deepEqual([silent.computers, silent.ci], [rows, {computer, state: 'unknown', sampledAt: null, jobs: []}]);
    github({runs, jobs});
    const block = await until(block => block.ci.state === 'up');
    assert.deepEqual(block.computers, rows);
    assert.deepEqual(block.ci.jobs.map(j => j.state), ['running', 'running', 'queued']);
  } finally { collector.kill(); await ended; await view.stop(); }
}
