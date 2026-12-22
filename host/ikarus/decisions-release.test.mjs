import test from 'node:test';
import assert from 'node:assert/strict';
import {standInBoard, startIkarus, question, installReleases, releasePage, QUESTIONS, NEW, NEXT} from './decisions-board.fixture.mjs';

test('a page that never read its own release reloads once after a lost connection, and stored drafts of a wrong shape reach no field', {timeout: 240000}, async () => {
  const installed = await installReleases(NEW, NEXT), [first, second] = installed.servers;
  const ikarus = await startIkarus({create: first}), board = await standInBoard([...QUESTIONS, question(11, {title: 'How many?', input: {type: 'number', min: 1, max: 9}}), question(12, {title: 'Tell the reason'})], [ikarus.origin]);
  ikarus.config.board = board.origin; let V;
  try {
    const page = await ikarus.open(); V = await releasePage(ikarus, page);
    V.mode = 'abort'; await page.reload(); await V.until(() => V.failed >= 1, 'the first read fails'); V.loads = 0;
    await ikarus.swap(second); V.mode = ''; await V.until(() => V.loads === 1, 'the page reloads for the release of the server');
    await V.settled(); assert.equal(V.loads, 1);
    // each draft comes back field by field, so a wrong value is empty and a good one beside it stays
    await page.evaluate(() => { sessionStorage.setItem('ikarus-drafts', JSON.stringify({sel: 'x', draft: {7: {note: null, one: 5}, 9: 'text', 11: {num: '"><img src=x>', note: 'kept'}, 12: {text: 'y'.repeat(5000)}, 99: {note: 'gone'}}})); });
    await page.reload(); await page.waitForFunction(() => document.querySelector('#g-dz b').textContent === '4'); await page.locator('#g-dz').click();
    assert.equal(await page.locator('#dq-title').innerText(), 'Which day for the release?'); assert.equal(await page.locator('#dq-scroll input:checked').count(), 0); assert.equal(await page.locator('#dq-scroll [data-note]').inputValue(), '');
    for (let i = 0; i < 2; i++) await page.locator('#dz [data-nav="1"]').click();
    assert.equal(await page.locator('#dq-title').innerText(), 'How many?'); assert.equal(await page.locator('#dq-scroll .read b').innerText(), 'not set'); assert.equal(await page.locator('#dq-scroll [data-note]').inputValue(), 'kept');
    await page.locator('#dz [data-nav="1"]').click(); assert.equal((await page.locator('#dq-scroll [data-text]').inputValue()).length, 4000);
    for (const text of ['no JSON', 'null', '7', '{"draft":null}']) { await page.evaluate(value => sessionStorage.setItem('ikarus-drafts', value), text); await page.reload(); await page.waitForFunction(() => document.querySelector('#g-dz b').textContent === '4'); }
    assert.deepEqual(ikarus.errors.filter(text => !/Failed to load resource|ERR_/.test(text)), []);
  } finally { V?.stop(); await ikarus.stop(); await board.stop(); await installed.remove(); }
});

test('embedded page retries an unreleased reply and checks its own URL before accepting the first release', {timeout: 90000}, async t => {
  const viewer = await startIkarus();
  t.after(() => viewer.stop());
  const page = await viewer.open();
  const next = {revision: NEXT, content: 'b'.repeat(64), integrity: true};
  const replies = [{revision: 'unreleased', integrity: false}, {...next, content: 'a'.repeat(64)}, next];
  let reads = 0, loads = 0;
  await page.route('**/api/version', route => route.fulfill({json: replies[reads++] ?? next}));
  await page.reload();
  let beforeReload;
  page.on('request', request => { if (request.isNavigationRequest()) beforeReload = reads; });
  page.on('load', () => loads++);
  await page.waitForEvent('load', {timeout: 55000});
  assert.equal(beforeReload, 3, 'invalid replies must not trigger a reload');
  await page.waitForFunction(() => window.__ikarus?.frames > 10);
  assert.equal(loads, 1, 'a stale page must not keep reloading for the same release');
});

test('an embedded tab follows a rollback to a verified Node release', {timeout: 90000}, async t => {
  const installed = await installReleases(NEW);
  const node = await startIkarus({create: installed.servers[0]}), viewer = await startIkarus();
  t.after(async () => { await viewer.stop(); await node.stop(); await installed.remove(); });
  const page = await viewer.open();
  const version = await page.request.get(node.origin + '/api/version'), index = await page.request.get(node.origin + '/');
  assert.equal((await version.json()).integrity, true);
  // Switch the release and page together just after loading the versioned entry point.
  let switched = false;
  await page.route(viewer.origin + '/', route => switched ? route.fulfill({response: index}) : route.continue());
  await page.route('**/api/version', route => { switched = true; return route.fulfill({response: version}); });
  await page.reload();
  await page.waitForFunction(() => document.querySelector('script[type=module]')?.getAttribute('src') === './app.mjs', null, {timeout: 20000});
  await page.waitForFunction(() => window.__ikarus?.frames > 10);
  assert.equal(await page.evaluate(() => sessionStorage.getItem('ikarus-release')), null);
});
