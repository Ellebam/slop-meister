import test from 'node:test';
import assert from 'node:assert/strict';
import {standInBoard, startIkarus, question, installReleases} from './decisions-board.fixture.mjs';

const QUESTIONS = [question(7, {title: 'Which day for the release?', options: ['Tuesday', 'Thursday']}), question(9, {title: 'Keep the old route?', options: ['Keep', 'Drop']})];

// The page reads the release of the server on each new connection. `mode` decides one reply: 'abort' fails it, 'broken' sends each of the WRONG replies in turn,
// 'once' lets one reply through and fails the next ones, 'gate' holds it until `release` is called, 'late' lets one reply come while the page is busy for 7 s, and '' lets it through.
const NEW = 'a'.repeat(40), NEXT = 'b'.repeat(40);
// files that do not match the release, a release that is no text, and an error with a good body
const WRONG = [{json: {revision: NEXT, integrity: false}}, {json: {revision: [NEXT], integrity: true}}, {status: 503, json: {revision: NEXT, integrity: true}}];
async function releasePage(ikarus, page) {
  const V = {mode: '', failed: 0, read: 0, gated: 0, loads: 0, busy: null, release: () => {}};
  page.on('load', () => { V.loads += 1; });
  await page.route('**/api/version', async route => {
    if (V.mode === 'abort') { V.failed += 1; return route.abort(); }
    if (V.mode === 'broken') return route.fulfill(WRONG[V.failed++ % WRONG.length]);
    if (V.mode === 'once') V.mode = 'abort';
    if (V.mode === 'late') { V.mode = ''; V.busy = page.evaluate(() => { for (const end = performance.now() + 7000; performance.now() < end;); }); await page.waitForTimeout(1000); }
    if (V.mode === 'gate') { V.gated += 1; await new Promise(resolve => { V.release = resolve; }); }
    await route.continue(); V.read += 1;
  });
  // the server cycle of a busy fleet: each message of the feed lets the page read again
  const beat = setInterval(() => ikarus.server.broadcast(), 300);
  V.until = async (check, label) => { for (const end = Date.now() + 40000; !check();) { assert.ok(Date.now() < end, label); await page.waitForTimeout(100); } };
  V.settled = () => page.waitForTimeout(3500); // longer than the wait for a pause in typing and one more look
  V.stop = () => clearInterval(beat);
  return V;
}

test('an open page reloads once on a new release after the connection comes back, keeps the typed answer and its question, and waits for a held answer', {timeout: 240000}, async () => {
  const installed = await installReleases(NEW, NEXT), [first, second] = installed.servers;
  const ikarus = await startIkarus({create: first}), board = await standInBoard(QUESTIONS, [ikarus.origin]);
  ikarus.config.board = board.origin; let V;
  try {
    const page = await ikarus.open(), note = page.locator('#dq-scroll [data-note]'), title = () => page.locator('#dq-title').innerText(), stored = name => page.evaluate(key => sessionStorage.getItem(key), name);
    V = await releasePage(ikarus, page);
    // a busy page takes the first reply seconds after it came, also after the connection broke, and still knows its own release. Without that reply, one reload is right (the next test).
    V.mode = 'late'; await page.reload(); await V.until(() => V.read === 1, 'the first read'); await page.waitForTimeout(1000); await ikarus.swap(first); await V.busy; V.loads = 0;
    await page.evaluate(() => fetch('./api/config').then(reply => reply.json())); // a later reply is in, so the page has taken the first one
    await page.waitForFunction(() => document.querySelector('#g-dz b').textContent === '2'); await page.locator('#g-dz').click();
    await page.locator('#dz [data-nav="1"]').click(); assert.equal(await title(), 'Keep the old route?');
    await note.fill('Keep it until <b>May</b>');
    // the same release after a lost connection: no reload
    const known = V.read; await ikarus.swap(first); await V.until(() => V.read > known, 'the page reads the release again'); await V.settled(); assert.equal(V.loads, 0, 'the same release reloads nothing');
    // a new release: a failed and a broken reply reload nothing, the next good one reloads once
    V.mode = 'abort'; await ikarus.swap(second); await V.until(() => V.failed === 1, 'a failed read');
    V.mode = 'broken'; await V.until(() => V.failed === 1 + WRONG.length, 'the page reads again after each failure'); await V.settled(); assert.equal(V.loads, 0);
    // another tab closed Decisions, and both tabs share that setting
    await page.evaluate(() => localStorage.setItem('ikarus-ui-state', JSON.stringify({...JSON.parse(localStorage.getItem('ikarus-ui-state')), panel: null})));
    V.mode = 'once'; const failed = V.failed; await V.until(() => V.loads === 1, 'the page reloads on the new release');
    await page.waitForFunction(() => document.querySelector('#dq-title')?.textContent === 'Keep the old route?');
    assert.equal(await note.inputValue(), 'Keep it until <b>May</b>'); assert.equal(await stored('ikarus-drafts'), null);
    // the question came back by itself, so the first press on a send button sends nothing
    await page.locator('#dq-foot [data-only]').click({force: true}); assert.equal(await page.locator('#dz-bar', {hasText: 'held for 5 s'}).count(), 0);
    // the first read of the new page failed and the connection breaks again: the same release never reloads the page twice
    await V.until(() => V.failed > failed, 'the first read of the new page fails'); assert.equal(await stored('ikarus-release'), NEXT);
    await ikarus.swap(second); const before = V.read; V.mode = ''; await V.until(() => V.read > before, 'a good read'); await V.settled();
    assert.equal(V.loads, 1); assert.equal(await stored('ikarus-release'), null);
    // a release that arrives during the hold of an answer waits, so Undo still works. Then the page reloads with the draft.
    V.mode = 'gate'; await ikarus.swap(first); await V.until(() => V.gated === 1, 'the page reads the release');
    // the hold of 5 s does not end by itself here, so a slow machine cannot send the answer before Undo
    await page.evaluate(() => { const later = window.setTimeout; window.setTimeout = (run, ms, ...rest) => ms === 5000 ? 0 : later(run, ms, ...rest); });
    await page.locator('#dq-scroll .opt', {hasText: 'Drop'}).click(); await page.locator('#dq-foot [data-send]:not([aria-disabled])').click();
    V.mode = ''; V.release(); await V.settled(); assert.equal(V.loads, 1);
    // the server goes back to the release of the page before Undo, so the page must not follow the old target
    V.mode = 'gate'; await ikarus.swap(second); await V.until(() => V.gated === 2, 'the page reads the release again');
    await page.locator('#dz-bar [data-undo]').click(); await V.settled(); assert.equal(V.loads, 1, 'no reload before the new connection is read');
    V.mode = ''; V.release(); await V.settled(); assert.equal(V.loads, 1, 'the own release reloads nothing');
    // the new page comes slowly: the old one keeps the last words and sends nothing
    let leaves = false, arrive; await page.route(ikarus.origin + '/', async route => { leaves = true; await new Promise(resolve => { arrive = resolve; }); await route.continue(); });
    await note.evaluate(field => { field.focus(); field.setSelectionRange(0, 0); }); await ikarus.swap(first); await V.until(() => leaves, 'the page reloads on the next release');
    await page.keyboard.type('Yes. '); await page.waitForTimeout(1000); await page.keyboard.press('Control+Enter');
    arrive(); await V.until(() => V.loads === 2, 'the new page arrives');
    await page.waitForFunction(() => document.querySelector('#dq-title')?.textContent === 'Keep the old route?');
    assert.equal(await note.inputValue(), 'Yes. Keep it until <b>May</b>'); assert.equal(await page.locator('#dq-scroll .opt', {hasText: 'Drop'}).locator('input').isChecked(), true);
    assert.equal(board.answers.size, 0, 'a page that reloads sends nothing');
    assert.deepEqual(ikarus.errors.filter(text => !/Failed to load resource|ERR_/.test(text)), []);
  } finally { V?.stop(); await ikarus.stop(); await board.stop(); await installed.remove(); }
});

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
