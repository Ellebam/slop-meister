import assert from 'node:assert/strict';
import test from 'node:test';
import {spawn} from 'node:child_process';
import {createInterface} from 'node:readline';
import {once} from 'node:events';
import {readFile, utimes, symlink, rename} from 'node:fs/promises';
import {join} from 'node:path';
import {setTimeout as delay} from 'node:timers/promises';
import {viewer} from './viewer.mjs';
import {LiveState} from '../../host/ikarus/live-state.mjs';

const [binary, directory] = process.argv.slice(2);
test('viewer sends one narrow request through the receiver and checks both boundaries', {timeout: 20000}, async t => {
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
  for (const invalid of ['pine:bot:Oak', 'pine:other', 'pine:remote', 'pine:absent', '../pine:term_1']) assert.equal((await show(invalid)).status, 404);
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
  assert.equal((await show(id)).status, 404);
  await rename(file, file + '.old');
  await utimes(file + '.old', new Date(), new Date());
  await symlink(file + '.old', file);
  assert.equal((await show(id)).status, 404);
  child.stdin.end();
  assert.equal((await exited)[0], 0);
});
