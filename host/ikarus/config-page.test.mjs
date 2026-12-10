import test from 'node:test';
import assert from 'node:assert/strict';
import {chromium} from '../node_modules/@playwright/test/index.mjs';
import {createServer} from './server.mjs';
import {LiveState} from './live-state.mjs';

test('the page starts without the bot tables when /api/config never answers', {timeout: 60000}, async () => {
  const live = new LiveState({host: 'viewer', senders: []}), config = {host: '', origin: ''};
  const server = createServer(() => live.value(), config, id => live.icon(id));
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  config.host = `127.0.0.1:${server.address().port}`; config.origin = `http://${config.host}`;
  let browser, stalled = 0;
  try {
    browser = await chromium.launch({headless: true});
    const page = await browser.newPage();
    await page.route('**/api/config', () => { stalled++; });
    await page.goto(config.origin + '/');
    await page.waitForFunction(() => window.__ikarus?.frames > 5, null, {timeout: 20000});
    assert.equal(stalled, 1, 'the page asked for /api/config once and got no answer');
  } finally {
    await browser?.close();
    await new Promise(resolve => server.close(resolve));
  }
});
