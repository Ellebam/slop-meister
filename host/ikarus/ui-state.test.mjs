import test from 'node:test';
import assert from 'node:assert/strict';
import {UI_STATE_KEY, LEGACY_DZ_WIDTH_KEY} from './ui-state.mjs';
import {standInBoard, startIkarus, launchBrowser, question} from './decisions-board.fixture.mjs';

let browser;
test.before(async () => { browser = await launchBrowser(); });
test.after(async () => { await browser?.close(); });

async function bootPage(page, origin, count = '1') {
  await page.goto(origin);
  await page.waitForFunction(n => window.__ikarus?.frames > 10 && window.__ikarus?.W?.agents?.some(a => a.name === 'fixture') && document.querySelector('#g-dz b')?.textContent === n, count);
  await page.evaluate(() => { const {R} = window.__ikarus, {gl} = R; R.end = () => { gl.bindFramebuffer(gl.FRAMEBUFFER, null); gl.clear(gl.COLOR_BUFFER_BIT); }; });
}

test('desktop (1440x900) persists Decisions fullscreen/width/sort, Agents sort/open, Card open, and controls across close/reopen and reload', {timeout: 180000}, async () => {
  let ikarus, board, context;
  try {
    const q1 = question(1, {title: 'Keep panel state', run: 'run_000001', environment: 'spruce', options: ['Yes', 'No']});
    const q2 = question(2, {title: 'Next panel state', run: 'run_000001', environment: 'spruce', options: ['Yes', 'No']});
    ikarus = await startIkarus({host: 'spruce', aliases: {'spruce:run:run_000001': 'spruce:term-fixture'}, browser});
    board = await standInBoard([q1, q2], [ikarus.origin]);
    ikarus.config.board = board.origin; await ikarus.restart();
    context = await browser.newContext({viewport: {width: 1440, height: 900}, reducedMotion: 'reduce'});
    const page = await context.newPage();
    page.setDefaultTimeout(60000);

    // Seed legacy width key before first load and verify one-way migration.
    await page.goto(ikarus.origin);
    await page.evaluate(k => { localStorage.setItem(k, '0.62'); }, LEGACY_DZ_WIDTH_KEY);
    await bootPage(page, ikarus.origin, '2');

    await page.locator('#g-dz').click();
    await page.locator('#dz').waitFor();
    const dzWidth = () => page.evaluate(() => parseInt(getComputedStyle(document.getElementById('dz')).getPropertyValue('--w'), 10));
    const migratedW = await dzWidth();
    assert.ok(migratedW > 840 && migratedW < 900, `legacy width 0.62 did not apply: ${migratedW}`);

    // Resizing via #dz-grip persists new width in ikarus-ui-state across close/reopen and reload.
    await page.locator('#dz-grip').focus();
    await page.keyboard.press('Shift+ArrowRight');
    const resizedW = await dzWidth();
    assert.ok(resizedW > migratedW + 50, `grip resize did not widen #dz: ${migratedW} -> ${resizedW}`);
    await page.locator('#dz-close').click();
    await page.locator('#g-dz').click();
    assert.equal(await dzWidth(), resizedW);
    await bootPage(page, ikarus.origin, '2');
    await page.locator('#dz').waitFor();
    assert.equal(await dzWidth(), resizedW);
    assert.ok(await page.evaluate(k => JSON.parse(localStorage.getItem(k)).dz.width > 0.65, UI_STATE_KEY));

    // Fullscreen + sort survive close/reopen and reload alongside controls.
    await page.locator('#dz-full').click();
    await page.locator('#dz-tools [data-sort="agent"]').click();
    await page.locator('#dz-close').click();
    assert.equal(await page.locator('#dz').isHidden(), true);
    await page.locator('#controls button[data-mode="machine"]').click();
    await page.locator('#b-auto').click();
    await page.locator('#b-labels').click();
    await page.locator('#g-dz').click();
    assert.equal(await page.locator('#dz').getAttribute('data-full'), '1');
    assert.equal(await page.locator('#dz-tools [data-sort="agent"]').getAttribute('aria-pressed'), 'true');

    await bootPage(page, ikarus.origin, '2');
    await page.locator('#dz').waitFor();
    assert.equal(await page.locator('#dz').getAttribute('data-full'), '1');
    assert.equal(await page.locator('#dz-tools [data-sort="agent"]').getAttribute('aria-pressed'), 'true');
    assert.equal(await page.locator('#controls button[data-mode="machine"]').getAttribute('aria-pressed'), 'true');
    assert.equal(await page.locator('#b-auto').getAttribute('aria-pressed'), 'false');
    assert.equal(await page.locator('#b-labels').getAttribute('aria-pressed'), 'false');

    // Agents sort/open + Card open survive close/reopen and reload on desktop.
    await page.locator('#dz-close').click();
    await page.locator('#b-board').click();
    await page.locator('#board-tools [data-sort="name"]').click();
    await page.locator('#board-close').click();
    await page.locator('#b-board').click();
    assert.equal(await page.locator('#board-tools [data-sort="name"]').getAttribute('aria-pressed'), 'true');
    await page.locator('#board-body button.row', {hasText: 'fixture'}).click();
    await page.locator('#card').waitFor();

    await bootPage(page, ikarus.origin, '2');
    await page.locator('#board').waitFor();
    await page.locator('#card').waitFor();
    assert.equal(await page.locator('#board-tools [data-sort="name"]').getAttribute('aria-pressed'), 'true');
    assert.equal(await page.locator('#card-title').innerText(), 'fixture');

    // Visiting Demo must not clear the persisted Live card.id, so returning to Live reopens the card.
    await Promise.all([page.waitForURL(ikarus.origin + '/?demo'), page.locator('#b-demo').click()]);
    await page.waitForFunction(() => window.__ikarus?.frames > 5 && document.body.classList.contains('demo'));
    assert.equal(await page.evaluate(k => JSON.parse(localStorage.getItem(k)).card.id, UI_STATE_KEY), 'spruce:term-fixture');
    await Promise.all([page.waitForURL(ikarus.origin + '/'), page.locator('#b-demo').click()]);
    await page.waitForFunction(() => window.__ikarus?.frames > 5 && window.__ikarus?.W?.hasState === true);
    await page.locator('#card').waitFor();
    assert.equal(await page.locator('#card-title').innerText(), 'fixture');

    // Card -> Answer handoff clears persisted card.id so reload reopens Decisions without reopening #card.
    await page.locator('#cq [data-q="1"]').click();
    await page.locator('#dz').waitFor();
    await bootPage(page, ikarus.origin, '2');
    await page.locator('#dz').waitFor();
    assert.equal(await page.locator('#card').isHidden(), true);

    // Sending an answer while a card is open alongside Decisions clears persisted card.id so reload keeps #card closed.
    await page.evaluate(() => { const {W, select} = window.__ikarus; select(W.agents.find(a => a.name === 'fixture')); });
    await page.locator('#card').waitFor();
    await page.locator('#dq-scroll .opt').first().click();
    await page.locator('#dq-foot [data-send]:not([aria-disabled]):not([disabled])').click();
    assert.equal(await page.locator('#card').isHidden(), true);
    await bootPage(page, ikarus.origin, '1');
    await page.locator('#dz').waitFor();
    assert.equal(await page.locator('#card').isHidden(), true);

    // Closing Decisions persists closed state across reload.
    await page.locator('#dz-close').click();
    await bootPage(page, ikarus.origin, '1');
    assert.equal(await page.locator('#board').isHidden(), true);
    assert.equal(await page.locator('#card').isHidden(), true);
    assert.equal(await page.locator('#dz').isHidden(), true);
    assert.deepEqual(ikarus.errors, []);
  } finally {
    await context?.close();
    await ikarus?.stop();
    await board?.stop();
  }
});

test('phone (390x844) persists Agents/Card heights, Decisions fullscreen/open across close/reopen and reload, and ignores corrupt stored state', {timeout: 180000}, async () => {
  let ikarus, board, context;
  try {
    const q1 = question(1, {title: 'Phone panel state', run: 'run_000001', environment: 'spruce'});
    ikarus = await startIkarus({host: 'spruce', aliases: {'spruce:run:run_000001': 'spruce:term-fixture'}, browser});
    board = await standInBoard([q1], [ikarus.origin]);
    ikarus.config.board = board.origin; await ikarus.restart();
    context = await browser.newContext({viewport: {width: 390, height: 844}, hasTouch: true, isMobile: true, reducedMotion: 'reduce'});
    const page = await context.newPage();
    page.setDefaultTimeout(60000);
    await bootPage(page, ikarus.origin);

    // Agents resizable height, Full toggle, and sort survive close/reopen and reload.
    await page.locator('#b-board').click();
    await page.locator('#board').waitFor();
    const h0 = await page.locator('#board').evaluate(el => Math.round(el.getBoundingClientRect().height));
    await page.locator('#board-grip').focus();
    await page.keyboard.press('Shift+ArrowUp');
    const h1 = await page.locator('#board').evaluate(el => Math.round(el.getBoundingClientRect().height));
    assert.ok(h1 > h0 + 40, `Agents sheet must grow on grip resize: ${h0} -> ${h1}`);
    await page.locator('#board-full').click();
    const h2 = await page.locator('#board').evaluate(el => Math.round(el.getBoundingClientRect().height));
    assert.ok(h2 > h1, `Agents Full toggle must expand sheet: ${h1} -> ${h2}`);
    await page.locator('#board-tools [data-sort="state"]').click();
    await page.locator('#board-close').click();
    await page.locator('#b-board').click();
    assert.equal(await page.locator('#board').getAttribute('data-full'), '1');
    assert.equal(await page.locator('#board-tools [data-sort="state"]').getAttribute('aria-pressed'), 'true');

    await bootPage(page, ikarus.origin);
    await page.locator('#board').waitFor();
    assert.equal(await page.locator('#board').getAttribute('data-full'), '1');
    assert.equal(await page.locator('#board-tools [data-sort="state"]').getAttribute('aria-pressed'), 'true');

    // Card resizable height, Full toggle, and open state survive close/reopen and reload on phone while hiding #bottom.
    await page.locator('#board-body button.row', {hasText: 'fixture'}).click();
    await page.locator('#card').waitFor();
    assert.equal(await page.locator('#bottom').isHidden(), true, 'bottom bar hides while Card sheet is open on phone');
    const ch0 = await page.locator('#card').evaluate(el => Math.round(el.getBoundingClientRect().height));
    await page.locator('#card-grip').focus();
    await page.keyboard.press('Shift+ArrowUp');
    const ch1 = await page.locator('#card').evaluate(el => Math.round(el.getBoundingClientRect().height));
    assert.ok(ch1 > ch0 + 40, `Card sheet must grow on grip resize: ${ch0} -> ${ch1}`);
    await page.locator('#card-full').click();
    const ch2 = await page.locator('#card').evaluate(el => Math.round(el.getBoundingClientRect().height));
    assert.ok(ch2 > ch1, `Card Full toggle must expand sheet: ${ch1} -> ${ch2}`);
    await page.locator('#card-close').click();
    await page.locator('#board-body button.row', {hasText: 'fixture'}).click();
    assert.equal(await page.locator('#card').getAttribute('data-full'), '1');

    await bootPage(page, ikarus.origin);
    await page.locator('#card').waitFor();
    assert.equal(await page.locator('#card-title').innerText(), 'fixture');
    assert.equal(await page.locator('#card').getAttribute('data-full'), '1');
    assert.equal(await page.locator('#board').isHidden(), true);

    // Card -> Answer handoff on phone clears card.id so reload restores Decisions (fullscreen) instead of #card.
    await page.locator('#cq [data-q="1"]').click();
    await page.locator('#dz').waitFor();
    await page.locator('#dz-full').click();
    await page.locator('#dz-close').click();
    await page.locator('#g-dz').click();
    assert.equal(await page.locator('#dz').getAttribute('data-full'), '1');

    await bootPage(page, ikarus.origin);
    await page.locator('#dz').waitFor();
    assert.equal(await page.locator('#dz').getAttribute('data-full'), '1');
    assert.equal(await page.locator('#card').isHidden(), true);

    // Stale card.id whose agent vanished is cleared after the first live snapshot so it never reopens unexpectedly.
    await page.evaluate(k => { localStorage.setItem(k, JSON.stringify({card: {id: 'spruce:term-missing'}})); }, UI_STATE_KEY);
    await bootPage(page, ikarus.origin);
    assert.equal(await page.locator('#card').isHidden(), true);
    assert.equal(await page.evaluate(k => JSON.parse(localStorage.getItem(k)).card.id, UI_STATE_KEY), null);

    // Wrong input: corrupt JSON and out-of-range stored values fall back cleanly with zero errors.
    for (const payload of [
      '{corrupt-json',
      JSON.stringify({panel: 'bad', board: {height: 9, full: 'yes', sort: 'nope'}, dz: {full: 'yes', width: -5, sort: 'x'}, card: {height: 0, id: 'spruce:term-missing'}, view: {mode: 'bad', auto: 'no', labels: 0}}),
    ]) {
      await page.evaluate(([k, v]) => { localStorage.setItem(k, v); }, [UI_STATE_KEY, payload]);
      await bootPage(page, ikarus.origin);
      assert.equal(await page.locator('#board').isHidden(), true);
      assert.equal(await page.locator('#dz').isHidden(), true);
      assert.equal(await page.locator('#card').isHidden(), true);
      assert.equal(await page.locator('#board').getAttribute('data-full'), '0');
      assert.equal(await page.locator('#card').getAttribute('data-full'), '0');
      assert.equal(await page.locator('#controls button[data-mode="project"]').getAttribute('aria-pressed'), 'true');
      assert.equal(await page.locator('#b-auto').getAttribute('aria-pressed'), 'true');
      assert.equal(await page.locator('#b-labels').getAttribute('aria-pressed'), 'true');
    }
    assert.deepEqual(ikarus.errors, []);
  } finally {
    await context?.close();
    await ikarus?.stop();
    await board?.stop();
  }
});
