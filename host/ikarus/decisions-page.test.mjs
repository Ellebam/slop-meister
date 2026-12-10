import test from 'node:test';
import assert from 'node:assert/strict';
import {standInBoard, startIkarus, question} from './decisions-board.fixture.mjs';

const QUESTIONS = [question(7, {title: 'Which day for the release?', options: ['Tuesday', 'Thursday']}), question(9, {title: 'Keep the old route?', options: ['Keep', 'Drop']})];

test('the Decisions chip counts the open questions of the board, the panel lists them, and one choice goes straight to the board after its hold', {timeout: 240000}, async () => {
  const ikarus = await startIkarus(), board = await standInBoard(QUESTIONS, [ikarus.origin]);
  ikarus.config.board = board.origin;
  try {
    const page = await ikarus.open(), chip = page.locator('#g-dz'), count = () => chip.locator('b').innerText();
    await chip.waitFor(); await page.waitForFunction(() => document.querySelector('#g-dz b').textContent === '2');
    assert.equal(await page.locator('#dz').isHidden(), true, 'Decisions opens only on a press');
    await chip.click();
    const open = () => page.locator('#dz-body .qrow[data-state="need"] .n').allTextContents();
    assert.deepEqual((await open()).sort(), ['Keep the old route?', 'Which day for the release?']);
    // The question that waits longest is in the pane. A choice and Send answer it, and it leaves the open questions at once.
    assert.equal(await page.locator('#dq-title').innerText(), 'Which day for the release?');
    await page.locator('#dq-scroll .opt', {hasText: 'Thursday'}).click(); await page.locator('#dq-foot [data-send]:not([aria-disabled])').click();
    await page.waitForFunction(() => document.querySelector('#g-dz b').textContent === '1');
    assert.deepEqual(await open(), ['Keep the old route?']);
    // The answer stays in the page for its hold, and the page says "sent" only when the board has it.
    assert.equal(board.answers.size, 0); assert.match(await page.locator('#dz-bar').innerText(), /No\. 7 held for 5 s/);
    await page.locator('#dz-bar', {hasText: 'No. 7 sent'}).waitFor();
    assert.equal(board.answers.get(7), 'token=token-7&choice=2&note=');
    // The page sends simple requests only, so the browser asks the board for no preflight.
    assert.deepEqual([...new Set(board.requests.map(r => r.method))].sort(), ['GET', 'POST']);
    assert.deepEqual(board.requests.filter(r => r.method === 'POST').map(r => [r.path, r.type.split(';')[0]]), [['/api/answer/7', 'application/x-www-form-urlencoded']]);
    // The Ikarus server stays read-only: it gets no question token and nothing but reads.
    assert.deepEqual(ikarus.asked.filter(r => r.method !== 'GET' || /token-/.test(r.url + r.body)), []);
    // A board that refuses this address reads as a lost connection. The page says so and names chat as the other route.
    board.origins.length = 0;
    await page.locator('#dz-close').click(); await chip.click();
    await page.locator('#dz-bar', {hasText: 'Decisions cannot reach the board'}).waitFor();
    assert.match(await page.locator('#dz-bar').innerText(), /Answer in the chat of the agent/);
    assert.equal(await count(), '–');
    assert.deepEqual(ikarus.errors.filter(text => !/Access-Control-Allow-Origin|Failed to load resource/.test(text)), []);
    // Without the board setting the page has no Decisions and is the page of today.
    ikarus.config.board = ''; ikarus.errors.length = 0;
    await page.reload(); await page.waitForFunction(() => window.__ikarus?.frames > 10);
    assert.equal(await chip.isHidden(), true); assert.deepEqual(ikarus.errors, []);
  } finally { await ikarus.stop(); await board.stop(); }
});

test('opening and closing Decisions on desktop releases the camera cleanly, keeps zoom working, and preserves manual pan on an empty click', {timeout: 120000}, async () => {
  const ikarus = await startIkarus({
    aliases: {'mac:run:run_000007': 'mac:term-w1'},
    sessions: [
      {id: 'mac:bot:Arlo', host: 'mac', name: 'Arlo', tool: 'Claude Code', role: 'bot', status: 'connected', plot: 'bots', activeAt: Math.floor(Date.now() / 1000) - 5},
      {id: 'mac:term-w1', host: 'mac', name: 'w1', tool: 'Claude Code', role: 'worker', status: 'connected', plot: 'hollow', turn: 'asks', manager: 'Arlo', managerHost: 'mac'},
      {id: 'mac:term-w2', host: 'mac', name: 'w2', tool: 'Claude Code', role: 'worker', status: 'connected', plot: 'slopmeister', turn: 'open', manager: 'Arlo', managerHost: 'mac'},
    ],
  });
  const board = await standInBoard([question(7, {title: 'Approve plan?', run: 'run_000007', environment: 'mac', plot: 'hollow', options: ['Yes', 'No']})], [ikarus.origin]);
  ikarus.config.board = board.origin;
  try {
    const page = await ikarus.open({width: 1280, height: 800});
    await page.locator('#g-dz').waitFor();
    await page.waitForFunction(() => document.querySelector('#g-dz b').textContent === '1');
    // Open Decisions half screen: focuses w1 without opening #card.
    await page.locator('#g-dz').click();
    await page.waitForFunction(() => window.__ikarus.W.sel?.name === 'w1');
    assert.equal(await page.locator('#card').isHidden(), true);
    // Opening and closing another agent card while Decisions is open does not hijack W.sel back to w1.
    await page.evaluate(() => window.__ikarus.select(window.__ikarus.W.agents.find(a => a.name === 'w2')));
    await page.locator('#card-close').click();
    await page.waitForTimeout(200);
    assert.equal(await page.evaluate(() => window.__ikarus.W.sel), null);
    // Re-open focus by switching/re-toggling, turn Auto off, then close Decisions: must fly home instead of staying stuck zoomed in.
    await page.locator('#dz-close').click();
    await page.locator('#g-dz').click();
    await page.waitForFunction(() => window.__ikarus.W.sel?.name === 'w1');
    await page.locator('#b-auto').click();
    await page.locator('#dz-close').click();
    await page.waitForFunction(() => !window.__ikarus.W.sel && !window.__ikarus.cs.home && window.__ikarus.cam.dist > 55, {timeout: 15000});
    // Wheel zoom out and trackpad pinch zoom out both work cleanly afterwards.
    const distHome = await page.evaluate(() => window.__ikarus.cam.dist);
    await page.mouse.move(640, 400);
    for (let i = 0; i < 6; i++) await page.mouse.wheel(0, 200);
    const distAfterWheel = await page.evaluate(() => window.__ikarus.cam.dist);
    assert.ok(distAfterWheel > distHome + 5, `wheel zoom out must increase distance: ${distHome} -> ${distAfterWheel}`);
    // Trackpad pinch (ctrlKey + small deltaY) zooms cleanly.
    await page.evaluate(() => { window.__ikarus.cam.dist = 60; });
    for (let i = 0; i < 6; i++) await page.evaluate(() => document.getElementById('ov').dispatchEvent(new WheelEvent('wheel', {deltaY: 4, ctrlKey: true, cancelable: true})));
    const distAfterPinch = await page.evaluate(() => window.__ikarus.cam.dist);
    assert.ok(distAfterPinch > 70, `trackpad pinch zoom out must move camera meaningfully: 60 -> ${distAfterPinch}`);
    // Single click on empty space after manual pan (with Decisions and card closed) preserves manual position.
    const emptyAt = await page.evaluate(() => {
      const E = window.__ikarus; E.cam.tx = 25; E.cam.ty = 5; E.cs.home = false; E.cam.update(E.cam.w, E.cam.h);
      for (let y = 120; y < 700; y += 40) for (let x = 1180; x > 100; x -= 40) if (!E.pick(x, y)) return [x, y];
      return [1200, 140];
    });
    await page.mouse.click(emptyAt[0], emptyAt[1]);
    await page.waitForTimeout(300);
    const afterEmptyClick = await page.evaluate(() => ({sel: window.__ikarus.W.sel, tx: window.__ikarus.cam.tx, home: window.__ikarus.cs.home}));
    assert.equal(afterEmptyClick.sel, null, 'clicked coordinate must be empty space');
    assert.equal(afterEmptyClick.home, false, 'single empty click must not trigger goHome when nothing is selected');
    assert.ok(Math.abs(afterEmptyClick.tx - 25) < 1, `single empty click must keep manual pan: ${afterEmptyClick.tx}`);
    assert.deepEqual(ikarus.errors, []);
  } finally { await ikarus.stop(); await board.stop(); }
});

test('Decisions header shows round bot avatars with clean spacing and never shows "no plot" next to a known bot', {timeout: 120000}, async () => {
  const png = Buffer.concat([Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13]), Buffer.from('IHDR'), Buffer.from([0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0])]).toString('base64');
  const ikarus = await startIkarus({
    sessions: [
      {id: 'mac:bot:OAK', host: 'mac', name: 'OAK', tool: 'Claude Code', role: 'bot', status: 'connected', plot: 'bots', icon: png, activeAt: Math.floor(Date.now() / 1000) - 5},
      {id: 'mac:term-odc1', host: 'mac', name: 'oak-worker', tool: 'Claude Code', role: 'worker', status: 'connected', plot: 'oak', turn: 'open', manager: 'OAK', managerHost: 'mac'},
      {id: 'mac:bot:Bobbin', host: 'mac', name: 'Bobbin', tool: 'Claude Code', role: 'dispatcher', status: 'connected', plot: 'bots', icon: png, activeAt: Math.floor(Date.now() / 1000) - 5},
    ],
  });
  const board = await standInBoard([
    question(21, {title: 'OAK deploy check?', run: 'bot:OAK', environment: 'mac', plot: '', options: ['Go', 'Wait']}),
    question(22, {title: 'Bobbin fleet check?', run: 'bot:Bobbin', environment: 'mac', plot: '', options: ['Yes', 'No']}),
  ], [ikarus.origin]);
  ikarus.config.board = board.origin;
  try {
    for (const viewport of [{width: 1280, height: 800}, {width: 390, height: 844}]) {
      const page = await ikarus.open(viewport);
      await page.locator('#g-dz').waitFor();
      await page.waitForFunction(() => document.querySelector('#g-dz b').textContent === '2');
      await page.locator('#g-dz').click();
      // Question 21 from OAK (empty q.plot) resolves to OAK's plot 'oak' and renders a round 24px bot avatar with positive gap.
      const q21 = await page.evaluate(() => {
        const from = document.querySelector('#dq-scroll .from'), img = from?.querySelector('.bot img'), bot = from?.querySelector('.bot');
        const imgStyle = img ? getComputedStyle(img) : null, botStyle = bot ? getComputedStyle(bot) : null;
        return {text: from?.textContent ?? '', radius: imgStyle?.borderRadius, width: imgStyle?.width, height: imgStyle?.height,
          marginLeft: imgStyle?.marginLeft, marginRight: imgStyle?.marginRight, gap: botStyle?.columnGap || botStyle?.gap, objectFit: imgStyle?.objectFit};
      });
      assert.ok(!q21.text.includes('no plot'), `OAK header must not show "no plot": ${q21.text}`);
      assert.ok(q21.text.includes('oak'), `OAK header must show OAK's plot: ${q21.text}`);
      assert.equal(q21.radius, '50%');
      assert.equal(q21.objectFit, 'cover');
      assert.equal(q21.marginRight, '0px');
      assert.ok(parseFloat(q21.gap) >= 6, `bot header gap must be >= 6px, got ${q21.gap}`);
      // Question 22 from Bobbin (known dispatcher bot with no single non-bots plot) hides "no plot" completely.
      await page.locator('#dz [data-nav="1"]').click();
      const q22Text = await page.locator('#dq-scroll .from').innerText();
      assert.ok(!q22Text.includes('no plot'), `Bobbin header must hide "no plot": ${q22Text}`);
      assert.ok(q22Text.includes('Bobbin'));
      await page.locator('#dz-queue').click();
      assert.match(await page.locator('.qrow[data-q="21"]').getAttribute('title'), /OAK asks · plot oak ·/);
      assert.equal(await page.locator('.qrow[data-q="22"]').getAttribute('title'), 'Bobbin asks · one choice');
      await page.close();
    }
    assert.deepEqual(ikarus.errors, []);
  } finally { await ikarus.stop(); await board.stop(); }
});
