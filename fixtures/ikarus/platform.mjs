// The real collector and the real viewer with an invented metrics gateway and an invented GitHub. Every name and secret here is made up.
import assert from 'node:assert/strict';
import {execFileSync, spawn} from 'node:child_process';
import {mkdirSync, readFileSync, readdirSync, writeFileSync, renameSync} from 'node:fs';
import {createServer} from 'node:http';
import {dirname, join} from 'node:path';
import {setTimeout as delay} from 'node:timers/promises';

const [binary, directory] = process.argv.slice(2);
const home = process.env.HOME, bin = join(home, 'tools'), credentials = join(home, 'credentials');
const password = 'invented+reader/7Qx', token = 'gho_inventedLoginOfNobody42', user = 'reader';
for (const path of [bin, credentials, directory]) mkdirSync(path, {recursive: true, mode: 0o750});
writeFileSync(join(credentials, 'ikarus-metrics'), password + '\n', {mode: 0o400});
writeFileSync(join(home, 'login'), token, {mode: 0o600});

const ago = seconds => new Date(Date.now() - seconds * 1000).toISOString();
const vector = result => JSON.stringify({status: 'success', data: {resultType: 'vector', result}});
const row = (host, signal, value) => ({metric: {host, signal, note: password}, value: [Date.now() / 1000, String(value)]});
const computer = (host, age, cpu, memory) => [row(host, 'age', age), row(host, 'cpu', cpu), row(host, 'memory', memory)];
const fresh = () => [...computer('pine', 3, 41.54, 16), ...computer('oak', 3, 0, 21.3)];
let metrics = 'hang', open = false, left = {actions: 5000, rest: 5000}, asked = [], calls = [], held = [];
const lists = {runs: [], pulls: [], activity: [], jobs: {}};

const server = createServer((req, res) => {
  const url = new URL(req.url, 'http://localhost');
  if (url.pathname === '/api/v1/query') {
    asked.push(url.searchParams.get('query'));
    if (metrics === 'hang') { held.push(res); return; }
    const login = 'Basic ' + Buffer.from(`${user}:${password}`).toString('base64');
    // A refusal that repeats the login must not get any further either.
    if (metrics === 'refuse' || req.headers.authorization !== login) return res.writeHead(401).end(req.headers.authorization);
    return res.writeHead(200).end(typeof metrics === 'string' ? metrics : vector(metrics));
  }
  const path = req.headers['x-path'], group = path.includes('/actions/') ? 'actions' : 'rest';
  calls.push({path, group});
  assert.equal(req.headers.authorization, token);
  if (!open) return res.writeHead(502).end('{}');
  const run = /runs\/(\d+)\/jobs/.exec(path)?.[1];
  const value = !path.startsWith('repos/garden/shed/') ? null : run ? {jobs: lists.jobs[run] ?? []}
    : path.includes('/actions/runs?') ? {workflow_runs: lists.runs} : path.includes('/pulls?') ? lists.pulls : lists.activity;
  const body = JSON.stringify(value), etag = `"${Buffer.from(body).toString('base64url').slice(-40)}${body.length}"`;
  res.setHeader('x-ratelimit-remaining', left[group]); res.setHeader('x-ratelimit-reset', Math.floor(Date.now() / 1000) + 3000); res.setHeader('etag', etag);
  if (value === null) return res.writeHead(404).end('{}');
  if (req.headers['x-etag'] === etag) return res.writeHead(304).end();
  res.writeHead(200).end(body);
});
await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
const address = `http://127.0.0.1:${server.address().port}`;

// The sandbox has links to the tested program in its own `bin`, so this one gets another folder.
// It takes the arguments of the real program, holds the login itself and ends with 1 for an unchanged list, as the real one does.
writeFileSync(join(bin, 'gh'), `#!${process.execPath}
const {readFileSync} = require('node:fs'), args = process.argv.slice(2);
const head = args.indexOf('-H') < 0 ? '' : args[args.indexOf('-H') + 1].replace('If-None-Match: ', '');
if (args[0] !== 'api' || !args.includes('-i') || args[args.indexOf('--method') + 1] !== 'GET') process.exit(2);
// The way to the metrics password is not for this program.
if ('CREDENTIALS_DIRECTORY' in process.env) process.exit(3);
fetch('${address}/github', {headers: {'x-path': args.at(-1), 'x-etag': head, authorization: readFileSync('${home}/login', 'utf8')}}).then(async r => {
  process.stdout.write('HTTP/2.0 ' + r.status + ' X\\r\\n' + [...r.headers].map(([k, v]) => k + ': ' + v + '\\r\\n').join('') + '\\r\\n' + await r.text());
  process.stderr.write('login ' + readFileSync('${home}/login', 'utf8'));
  process.exitCode = r.status === 200 ? 0 : 1;
});
`, {mode: 0o755, flag: 'wx'});

const base = {HOME: home, PATH: `${bin}:${dirname(process.execPath)}:/usr/bin:/bin`, IKARUS_HOST: 'pine', IKARUS_PUBLISH_DIR: directory};
const settings = {IKARUS_METRICS_URL: address, IKARUS_METRICS_USER: user, IKARUS_METRICS_COMPUTERS: 'pine,oak,elm,birch,willow,fern',
  CREDENTIALS_DIRECTORY: credentials, IKARUS_GITHUB_REPOSITORIES: 'garden/shed', IKARUS_RUNNER_LABEL: 'own', IKARUS_RUNNER_COMPUTER: 'oak', IKARUS_PLATFORM_SECONDS: '1'};
const snapshot = () => JSON.parse(readFileSync(join(directory, 'pine.json'), 'utf8'));

// Without the settings there is no block, and nobody is asked.
execFileSync(binary, ['collect'], {env: base});
assert.equal('platform' in snapshot(), false);
// Half a set of settings, or an address that is not on this computer, stops the start.
for (const wrong of [{IKARUS_METRICS_USER: ''}, {IKARUS_METRICS_URL: 'http://192.0.2.1:80'}, {IKARUS_METRICS_COMPUTERS: 'pine,"}'},
  {IKARUS_GITHUB_REPOSITORIES: ''}, {IKARUS_GITHUB_REPOSITORIES: 'garden/../user'}, {IKARUS_RUNNER_LABEL: ''}, {IKARUS_PLATFORM_SECONDS: '0'}]) {
  assert.throws(() => execFileSync(binary, ['collect', '--continuous'], {env: {...base, ...settings, ...wrong}, stdio: 'pipe', timeout: 10000}), {status: 1}, JSON.stringify(wrong));
}
assert.deepEqual([asked, calls], [[], []]);

let output = '';
const start = (args, env) => {
  const child = spawn(binary, args, {env, stdio: ['ignore', 'pipe', 'pipe']});
  for (const stream of [child.stdout, child.stderr]) stream.on('data', data => { output += data; });
  return child;
};
const stop = child => new Promise(resolve => { if (child.exitCode !== null || child.signalCode) return resolve(); child.once('exit', resolve); child.kill(); });
const until = async (what, check, limit = 30000) => {
  for (const end = Date.now() + limit; ; await delay(100)) {
    const value = await check();
    if (value) return value;
    if (Date.now() > end) throw Error(`Not seen: ${what}`);
  }
};
// A second computer with three workers. The first two send their branch. The Mac sends none, so there the folder name counts.
let sequence = 0;
const paired = name => {
  const worker = (id, more) => ({host: name, id: `${name}:${id}`, role: 'worker', status: 'connected', state: 'working', tool: 'Codex', ...more});
  const sessions = name === 'maple' ? [worker('term_1', {name: 'one', branch: 'feature/pond'}), worker('term_2', {name: 'two', branch: 'twin'}),
    worker('term_3', {name: 'three', branch: 'twin'}), worker('term_4', {name: 'bare', branch: ''}), worker('bot:Moss', {role: 'bot', name: 'moss'})] : [worker('term_9', {name: 'hedge'})];
  const now = new Date().toISOString(), sources = {terminals: true, runs: true, inbox: true};
  execFileSync(binary, ['receive', directory, name], {env: {HOME: home, SSH_ORIGINAL_COMMAND: 'snapshot'}, input: JSON.stringify({version: 2, epoch: 'one', sequence: ++sequence,
    sessions, contexts: [], events: [], aliases: {}, host: {id: name, status: 'live', sampledAt: now, inventoryAt: now, sources}})});
};
const refresh = () => { paired('maple'); paired('mac'); };
refresh();
const beat = setInterval(refresh, 5000);

const viewer = start(['serve', 'ikarus', '--port', '0'], {HOME: home, IKARUS_HOST: 'pine', IKARUS_SENDERS: 'maple,mac', IKARUS_STATE_DIR: directory, IKARUS_LABELS: '{"oak":"Old Oak"}'});
let collector;
try {
  const origin = await until('viewer', () => /http:\/\/127\.0\.0\.1:\d+/.exec(output)?.[0]);
  const state = async () => (await fetch(origin + '/api/state')).json();
  assert.equal('platform' in await state(), false, 'a state without the settings has no block');
  const seen = (block, id) => block.computers.find(c => c.id === id);
  // All that the web part sends in this test, with the headers.
  let sent = '';
  const stream = new AbortController();
  const frames = fetch(origin + '/api/events', {signal: stream.signal}).then(async res => {
    for await (const chunk of res.body) sent += Buffer.from(chunk).toString('latin1');
  }).catch(error => { if (error.name !== 'AbortError') throw error; });

  // The gateway does not answer and GitHub is out of order. Every computer is there and unknown, and the collector goes on.
  collector = start(['collect', '--continuous'], {...base, ...settings});
  const silent = await until('first block', async () => (await state()).platform);
  assert.deepEqual(silent.computers.map(c => [c.id, c.label, c.state, c.sampledAt, c.cpu, c.memory]),
    ['pine', 'oak', 'elm', 'birch', 'willow', 'fern'].map(id => [id, id === 'oak' ? 'Old Oak' : id, 'unknown', null, null, null]));
  assert.deepEqual(silent.services, [{id: 'github', state: 'unknown', sampledAt: null}]);
  assert.deepEqual(silent.ci, {computer: 'oak', state: 'unknown', sampledAt: null, jobs: []});
  const before = snapshot().sequence;
  await until('the pass goes on beside a hanging gateway', () => snapshot().sequence > before + 1);
  await until('a second round after a refusal', () => calls.length > 3);
  assert.equal((await state()).platform.services[0].state, 'unknown');
  open = true;

  // It asks for all three numbers of these computers and of no other.
  const about = '{host=~"pine|oak|elm|birch|willow|fern"';
  for (const metric of ['system_uptime', 'cpu_usage_idle', 'mem_used_percent']) assert(asked[0].includes(metric + about), asked[0]);

  // A wrong password, broken text and an answer without data leave everything unknown.
  for (const answer of ['refuse', '{"status":"success"', '{"status":"success","data":{}}', '{"status":"error","data":{"result":[]}}']) {
    metrics = answer; for (const res of held.splice(0)) res.destroy();
    const count = asked.length;
    await until('two more questions', () => asked.length > count + 1);
    const block = (await state()).platform;
    assert(block.computers.every(c => c.state === 'unknown' && c.cpu === null && c.memory === null), answer);
  }
  // Only a young, whole and single sample is up. A load of zero is a real number.
  metrics = [...fresh(), ...computer('elm', 61, 10, 10), ...computer('birch', 3, 'NaN', 10), ...computer('fern', 3, 10, 10), ...computer('fern', 4, 11, 10)];
  const good = await until('a computer that is up', async () => { const p = (await state()).platform; return seen(p, 'pine').state === 'up' && p; });
  assert.deepEqual([seen(good, 'pine').cpu, seen(good, 'pine').memory, seen(good, 'oak').cpu], [41.5, 16, 0]);
  assert.deepEqual(good.computers.map(c => c.state), ['up', 'up', 'unknown', 'unknown', 'unknown', 'unknown']);
  assert(good.computers.slice(2).every(c => c.cpu === null && c.memory === null));
  assert(seen(good, 'elm').sampledAt && !seen(good, 'willow').sampledAt);
  // The samples of one computer stop.
  metrics = [...computer('pine', 61, 41.54, 16), ...computer('oak', 3, 0, 21.3)];
  await until('unknown after its samples stopped', async () => seen((await state()).platform, 'pine').state === 'unknown');
  assert.equal(seen((await state()).platform, 'oak').state, 'up');
  metrics = fresh();

  // GitHub. The first reading shows no event.
  await until('GitHub is read', async () => (await state()).platform.services[0].state === 'up');
  assert.deepEqual((await state()).platform.events, []);
  const own = {repository: {id: 1}, head_repository: {id: 1}};
  const run = (id, status, conclusion, more) => ({id, run_attempt: 1, status, conclusion, updated_at: ago(0), head_branch: 'feature/pond', name: token, ...own, ...more});
  const job = (id, status, conclusion, labels = ['linux', 'own']) => ({id, status, conclusion, labels, name: 'secret-job-name', completed_at: status === 'completed' ? ago(0) : null});
  const pull = (id, ref, merged_at, repo = 1) => ({id, title: token, created_at: ago(0), merged_at, head: {ref, repo: {id: repo}}, base: {repo: {id: 1}}});
  lists.runs = [run(1, 'in_progress', null), run(2, 'in_progress', null, {head_branch: 'main'})];
  lists.jobs[1] = [job(11, 'in_progress', null), job(12, 'queued', null), job(13, 'in_progress', null, ['ubuntu-latest']), job(14, 'completed', 'skipped')];
  lists.pulls = [pull(5, 'hedge', null), pull(6, 'hedge', null, 2), pull(7, 'twin', ago(0)), pull(8, 'moss', null)];
  lists.activity = [{id: 9, activity_type: 'branch_creation', ref: 'refs/heads/bare', timestamp: ago(0)}, {id: 10, activity_type: 'pr_merge', ref: 'refs/heads/main', timestamp: ago(0)}];
  await until('running jobs', async () => (await state()).platform.ci.jobs.length === 2);
  assert.deepEqual((await state()).platform.ci.jobs, [{id: '11', state: 'running'}, {id: '12', state: 'queued'}]);
  lists.runs = [run(1, 'completed', 'failure'), run(2, 'completed', 'success', {head_branch: 'main'})];
  lists.jobs[1] = [job(11, 'completed', 'success'), job(12, 'completed', 'failure')];
  const done = await until('finished jobs', async () => { const p = (await state()).platform; return p.ci.jobs.length === 2 && p.ci.jobs.every(j => j.state !== 'running' && j.state !== 'queued') && p; });
  assert.deepEqual(done.ci.jobs, [{id: '12', state: 'failed'}, {id: '11', state: 'passed'}]);
  assert.equal(done.ci.state, 'up');
  // One worker has the branch, or the folder name on the Mac. Two workers, a fork, main, a bot and a folder without a branch get no event.
  const events = await until('all events', async () => { const p = (await state()).platform; return p.events.length >= 10 && p.events; });
  assert.deepEqual(events.map(e => [e.id, e.kind, e.session]).sort(), [
    ['pull:5:opened', 'pull request', 'mac:term_9'], ['pull:6:opened', 'pull request', null], ['pull:7:merged', 'merge', null], ['pull:7:opened', 'pull request', null],
    ['pull:8:opened', 'pull request', null], ['push:9', 'push', null], ['run:1:1:ended', 'run failed', 'maple:term_1'], ['run:1:1:started', 'run started', 'maple:term_1'],
    ['run:2:1:ended', 'run passed', null], ['run:2:1:started', 'run started', null]]);
  assert(events.every(e => Object.keys(e).sort().join() === 'at,id,kind,session'));

  // The counter of the runs is low. Its calls stop after the answer that says so, and the others go on.
  const from = calls.length; left.actions = 249;
  const later = group => calls.slice(from).filter(c => c.group === group).length;
  await until('the answer with the low counter', () => later('actions'));
  const others = later('rest');
  await until('ten more calls of the other counter', () => later('rest') >= others + 10);
  assert.equal(later('actions'), 1, 'no call below 250 left');

  // Search in everything that the web part sends, and in all that the collector wrote.
  for (const path of ['/', '/api/state', '/api/config', '/api/version', '/api/icon?id=pine:bot:Fern', '/api/nothing', '/app.mjs', '/style.css',
    ...[...(await (await fetch(origin + '/')).text()).matchAll(/(?:src|href)="\.?(\/[^"]+)"/g)].map(m => m[1])]) {
    const res = await fetch(origin + path);
    sent += [...res.headers].flat().join('\n') + Buffer.from(await res.arrayBuffer()).toString('latin1');
  }
  stream.abort(); await frames;
  // The page takes a time after that of its state for broken and never draws such an event. It places the computers in the order of the list.
  const states = [...sent.matchAll(/^event: state\ndata: (.*)$/gm)].map(m => JSON.parse(m[1])).filter(s => s.platform);
  for (const {sampledAt, platform: p} of states) {
    const times = [...p.computers, ...p.services, p.ci].map(v => v.sampledAt).concat(p.events.map(e => e.at)).filter(Boolean);
    assert(times.every(t => t <= sampledAt), JSON.stringify([sampledAt, times]));
    assert.deepEqual(p.computers.map(c => c.id), ['pine', 'oak', 'elm', 'birch', 'willow', 'fern']);
  }
  // An open page gets every change by itself.
  const pine = states.map(s => seen(s.platform, 'pine').state).filter((s, i, all) => s !== all[i - 1]);
  assert.deepEqual(pine.slice(0, 4), ['unknown', 'up', 'unknown', 'up']);
  assert(states.some(s => s.platform.ci.jobs.some(j => j.state === 'running')) && states.some(s => s.platform.ci.jobs.some(j => j.state === 'failed')));
  const forms = [password, token].flatMap(s => [s, encodeURIComponent(s), Buffer.from(s).toString('base64').replace(/=+$/, ''), Buffer.from(s).toString('hex')])
    .concat(Buffer.from(`${user}:${password}`).toString('base64'));
  const leaks = body => forms.filter(form => body.includes(form));
  assert(sent.includes('run:1:1:ended') && sent.includes('event: state'), 'the search sees what was sent');
  assert.equal(leaks(sent + Buffer.from(`${user}:${password}`).toString('base64')).length, 1, 'the search finds a secret');
  assert.deepEqual(leaks(sent), []);
  for (const word of ['secret-job-name', 'garden/shed', 'feature/pond', address]) assert(!sent.includes(word), word);
  const files = readdirSync(directory, {recursive: true, withFileTypes: true}).filter(f => f.isFile()).map(f => readFileSync(join(f.parentPath, f.name), 'latin1')).join('\n');
  assert.deepEqual(leaks(files + output), []);

  // The collector stops. The test moves its last file into the past, as if the time had gone by.
  await stop(collector);
  const last = snapshot(), shift = v => typeof v === 'string' && /^\d{4}-.*Z$/.test(v) ? new Date(Date.parse(v) - 130000).toISOString()
    : Array.isArray(v) ? v.map(shift) : v && typeof v === 'object' ? Object.fromEntries(Object.entries(v).map(([k, w]) => [k, shift(w)])) : v;
  assert(last.platform.computers.some(c => c.state === 'up'));
  writeFileSync(join(directory, 'moved'), JSON.stringify(shift(last)), {mode: 0o640}); renameSync(join(directory, 'moved'), join(directory, 'pine.json'));
  const old = await until('unknown after the collector stopped', async () => { const s = await state(); return s.hosts.at(-1).status === 'unavailable' && s.platform; });
  assert.equal(old.computers.length, 6, 'no computer vanishes');
  assert(old.computers.every(c => c.state === 'unknown' && c.cpu === null && c.memory === null));
  assert.deepEqual([old.services[0].state, old.ci.state, old.ci.jobs], ['unknown', 'unknown', []]);
} finally {
  clearInterval(beat);
  if (collector) await stop(collector);
  await stop(viewer);
  server.closeAllConnections(); server.close();
}
