import assert from 'node:assert/strict';
import test from 'node:test';
import {spawn} from 'node:child_process';
import {createInterface} from 'node:readline';
import {once} from 'node:events';
import {readFile, utimes, symlink, rename, unlink} from 'node:fs/promises';
import {join} from 'node:path';
import {setTimeout as delay} from 'node:timers/promises';
import {viewer} from './viewer.mjs';
import {LiveState} from '../../host/ikarus/live-state.mjs';

const [binary, directory] = process.argv.slice(2);
test('viewer sends one narrow request through the receiver and checks both boundaries', {timeout: 60000}, async t => {
  const config = {};
  const view = await viewer(directory, new LiveState({host: 'spruce', senders: ['pine']}), config);
  t.after(view.stop);
  const {origin} = config;
  const control = origin + '/api/sender-commands?sender=';
  for (const headers of [{origin}, {'x-forwarded-for': '127.0.0.1'}, {'tailscale-user-login': 'local'}, {'sec-fetch-site': 'same-origin'}]) {
    assert.equal((await fetch(control + 'pine', {headers})).status, 403);
  }
  assert.equal((await fetch(control + 'removed')).status, 403);
  assert.equal((await fetch(origin + '/', {headers: {'tailscale-funnel-request': '1'}})).status, 403);
  const child = spawn(binary, ['receive', directory, 'pine'], {
    env: {SSH_ORIGINAL_COMMAND: 'snapshot-stream', IKARUS_SENDERS: 'pine', IKARUS_VIEWER_URL: origin},
  });
  const exited = once(child, 'exit');
  t.after(() => { if (child.exitCode === null) child.kill(); });
  const lines = createInterface({input: child.stdout})[Symbol.asyncIterator]();
  const input = JSON.parse(await readFile(new URL('pine.json', import.meta.url), 'utf8'));
  input.host.sampledAt = new Date().toISOString();
  input.sessions.push({host: 'pine', id: 'pine:bot:Oak', status: 'connected'});
  input.sessions.push({host: 'pine', id: 'pine:other', role: 'bot', status: 'connected'});
  child.stdin.write(JSON.stringify({...input, showReady: true}) + '\n');
  assert.match((await lines.next()).value, /^Snapshot accepted unreleased 1$/);
  for (let i = 0; i < 50; i++) {
    if ((await (await fetch(origin + '/api/state')).json()).canShow) break;
    await delay(50);
  }
  const id = 'pine:term_1';
  const show = (target, headers) => fetch(origin + '/api/show', {method: 'POST',
    headers: {origin, 'content-type': 'application/json', ...headers}, body: JSON.stringify({id: target})});
  for (const headers of [{origin: 'http://example.invalid'}, {'sec-fetch-site': 'cross-site'}, {'content-type': 'text/plain'}]) {
    assert.equal((await show(id, headers)).status, 403);
  }
  for (const invalid of ['pine:bot:Oak', 'pine:other', 'pine:remote', 'pine:absent', '../pine:term_1']) {
    const refused = await show(invalid);
    assert.deepEqual([refused.status, await refused.json()], [404, {ok: false, reason: invalid.startsWith('..') ? 'offline' : 'gone'}]);
  }
  const press = async () => {
    const answer = show(id), line = /^Show ([a-f0-9]{32}) pine term_1$/.exec((await lines.next()).value);
    assert(line);
    return {answer: answer.then(reply => reply.json()), request: line[1]};
  };
  let pending;
  if (process.argv.includes('--browser')) {
    const {chromium} = await import('../../host/node_modules/@playwright/test/index.mjs');
    const browser = await chromium.launch();
    t.after(() => browser.close());
    const page = await browser.newPage({viewport: {width: 1440, height: 900}});
    page.setDefaultTimeout(6000);
    await page.goto(origin);
    await page.waitForFunction(() => window.__ikarus?.W.canShow);
    await page.evaluate(() => { window.__ikarus.R.end = () => {}; });
    await page.locator('#b-board').click();
    await page.locator('#board-body button.row').filter({hasText: 'garden'}).click();
    const button = page.locator('#card-orca-session');
    await button.waitFor();
    pending = page.waitForResponse(origin + '/api/show');
    await button.click();
  } else pending = show(id);
  const match = /^Show ([a-f0-9]{32}) pine term_1$/.exec((await lines.next()).value);
  assert(match);
  child.stdin.write('ShowResult ' + match[1] + ' ok\n');
  assert.deepEqual(await (await pending).json(), {ok: true});
  const file = join(directory, 'pine.json');
  const old = new Date(Date.now() - 60000);
  await utimes(file, old, old);
  // A late host still names its sessions. Orca itself knows whether they are there, and its reason reaches the page.
  const late = await press();
  child.stdin.write('ShowResult ' + late.request + ' fail gone\n');
  assert.deepEqual(await late.answer, {ok: false, reason: 'gone'});
  // Eight presses get no answer. The next one is refused, and presses work again after the wait without a new connection of the sender.
  const silent = [];
  for (let n = 0; n < 8; n++) silent.push(await press());
  assert.deepEqual(await (await show(id)).json(), {ok: false, reason: 'busy'});
  for (const {answer} of silent) assert.deepEqual(await answer, {ok: false, reason: 'timeout'});
  await delay(2500);
  const again = show(id).then(reply => reply.json());
  const line = await Promise.race([lines.next().then(next => next.value), again]);
  assert.match(String(line.reason ?? line), /^Show [a-f0-9]{32} pine term_1$/);
  child.stdin.write('ShowResult ' + line.split(' ')[1] + ' ok\n');
  assert.deepEqual(await again, {ok: true});
  // Ten pages hold a stream. The next page gets one too, and the oldest page hears why its stream closes.
  const pages = [];
  for (let n = 0; n < 11; n++) pages.push(await fetch(origin + '/api/events'));
  assert(pages.every(page => page.status === 200));
  assert.match(await pages[0].text(), /^event: state\n[^]*event: full\ndata: \{\}\n\n$/);
  for (const page of pages.slice(1)) {
    const first = await page.body.getReader().read();
    assert.match(Buffer.from(first.value).toString(), /^event: state\n/);
  }
  await rename(file, file + '.old');
  await utimes(file + '.old', new Date(), new Date());
  await symlink(file + '.old', file);
  assert.deepEqual(await (await show(id)).json(), {ok: false, reason: 'offline'});
  await unlink(file);
  await rename(file + '.old', file);
  // The sender leaves before it answers.
  const lost = await press();
  child.stdin.end();
  assert.deepEqual(await lost.answer, {ok: false, reason: 'offline'});
  assert.equal((await exited)[0], 0);
});
