import test from 'node:test';
import assert from 'node:assert/strict';
import {standInBoard, startIkarus, installReleases, releasePage, QUESTIONS, NEW, NEXT, WRONG} from './decisions-board.fixture.mjs';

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
