import test from 'node:test';
import assert from 'node:assert/strict';
import {chromium} from '../node_modules/@playwright/test/index.mjs';
import {viewer} from '../../fixtures/ikarus/viewer.mjs';
import {LiveState} from './live-state.mjs';

test('the page starts without the bot tables when /api/config never answers', {timeout: 60000}, async () => {
  const live = new LiveState({host: 'viewer', senders: []}), config = {host: '', origin: ''};
  const server = await viewer('/nonexistent/ikarus-fixture', live, config);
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
    await server.stop();
  }
});
