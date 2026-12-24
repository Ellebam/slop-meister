import test from 'node:test';
import assert from 'node:assert/strict';
import {standInBoard, startIkarus, question} from './decisions-board.fixture.mjs';
import {createServer} from './server.mjs';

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
    ikarus.config.board = ''; await ikarus.restart(); ikarus.errors.length = 0;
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

test('Decisions header shows round bot avatars with clean spacing and never shows "no planet" next to a known bot', {timeout: 120000}, async () => {
  const png = Buffer.concat([Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13]), Buffer.from('IHDR'), Buffer.from([0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0])]).toString('base64');
  const ikarus = await startIkarus({
    sessions: [
      {id: 'mac:bot:OAK', host: 'mac', name: 'OAK', tool: 'Claude Code', role: 'bot', status: 'connected', plot: 'bots', icon: png, activeAt: Math.floor(Date.now() / 1000) - 5},
      {id: 'mac:term-oak1', host: 'mac', name: 'oak-worker', tool: 'Claude Code', role: 'worker', status: 'connected', plot: 'oak', turn: 'open', manager: 'OAK', managerHost: 'mac'},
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
      assert.ok(!q21.text.includes('no planet'), `OAK header must not show "no planet": ${q21.text}`);
      assert.ok(q21.text.includes('oak'), `OAK header must show OAK's plot: ${q21.text}`);
      assert.equal(q21.radius, '50%');
      assert.equal(q21.objectFit, 'cover');
      assert.equal(q21.marginRight, '0px');
      assert.ok(parseFloat(q21.gap) >= 6, `bot header gap must be >= 6px, got ${q21.gap}`);
      // Question 22 from Bobbin (known dispatcher bot with no single non-bots plot) hides "no planet" completely.
      await page.locator('#dz [data-nav="1"]').click();
      const q22Text = await page.locator('#dq-scroll .from').innerText();
      assert.ok(!q22Text.includes('no planet'), `Bobbin header must hide "no planet": ${q22Text}`);
      assert.ok(q22Text.includes('Bobbin'));
      await page.locator('#dz-queue').click();
      assert.match(await page.locator('.qrow[data-q="21"]').getAttribute('title'), /OAK asks · planet oak ·/);
      assert.equal(await page.locator('.qrow[data-q="22"]').getAttribute('title'), 'Bobbin asks · one choice');
      await page.close();
    }
    assert.deepEqual(ikarus.errors, []);
  } finally { await ikarus.stop(); await board.stop(); }
});

// iOS lays the keyboard and its input bar over the page and shrinks only the visual viewport. A browser test cannot open that keyboard, so a stand-in visual viewport plays it,
// with the window resize that some iOS versions send before the visual viewport's.
test('on a phone the written answer stays whole above the keyboard and its input bar, in the half sheet and in Full mode, in a panned view and while the text grows', {timeout: 240000}, async () => {
  const ikarus = await startIkarus(), context = Array.from({length: 14}, (_, i) => `Paragraph ${i + 1} of the context, long enough to fill the sheet on a phone.`).join('\n\n');
  const board = await standInBoard([question(7, {title: 'A long written question that takes two lines on a phone?', context})], [ikarus.origin]);
  ikarus.config.board = board.origin;
  try {
    const page = await ikarus.open({width: 393, height: 852});
    await page.addInitScript(() => {
      const vv = Object.assign(new EventTarget(), {offsetLeft: 0, offsetTop: 0, pageLeft: 0, pageTop: 0, scale: 1, width: innerWidth, height: innerHeight});
      Object.defineProperty(window, 'visualViewport', {value: vv, configurable: true});
      window.__kb = (h, top = 0) => { Object.assign(vv, {height: innerHeight - h, offsetTop: top}); dispatchEvent(new Event('resize')); vv.dispatchEvent(new Event('resize')); vv.dispatchEvent(new Event('scroll')); };
    });
    await page.reload(); await page.waitForFunction(() => window.__ikarus?.frames > 10);
    await page.evaluate(() => { const s = document.documentElement.style; s.setProperty('--sat', '59px'); s.setProperty('--sab', '34px'); });
    await page.waitForFunction(() => document.querySelector('#g-dz b')?.textContent === '1'); await page.locator('#g-dz').click();
    const field = page.locator('#dq-scroll textarea[data-text]'), KEYBOARD = 380; // an iPhone keyboard with its input bar
    const rects = () => page.evaluate(() => { const r = s => { const b = document.querySelector(s).getBoundingClientRect(); return [b.top, b.bottom]; }, v = visualViewport;
      return {field: r('#dq-scroll textarea[data-text]'), scroll: r('#dq-scroll'), header: r('#dz>header'), dz: r('#dz'), view: [v.offsetTop, v.offsetTop + v.height]}; });
    // the whole field lies in the text area and in the visible part under the status bar, and the sheet ends above the keyboard
    const whole = async at => { const b = await rects(), top = Math.max(b.scroll[0], b.view[0] + 59), bottom = Math.min(b.scroll[1], b.view[1]);
      assert.ok(b.field[0] >= top - 0.5 && b.field[1] <= bottom + 0.5 && b.header[0] >= b.view[0] + 58.5 && b.dz[1] <= b.view[1] + 0.5, `${at}: ${JSON.stringify(b)}`); };
    for (const [full, pan] of [[false, 0], [false, KEYBOARD], [true, 0], [true, 120]]) {
      const at = `${full ? 'Full' : 'half'} sheet, view panned ${pan} px`;
      if (full !== (await page.locator('#dz').getAttribute('data-full') === '1')) await page.locator('#dz-full').click();
      await field.scrollIntoViewIfNeeded(); const closed = await rects();
      await field.focus(); await page.evaluate(([h, top]) => window.__kb(h, top), [KEYBOARD, pan]); await whole(`${at}, on focus`);
      for (let line = 1; line <= 12; line++) { await page.keyboard.insertText(`Line ${line} of the answer`); await page.keyboard.press('Enter'); await whole(`${at}, line ${line}`); }
      // a field that takes focus while the keyboard is already open, as after a tap from another field: iOS does not scroll the text for it
      await page.evaluate(() => { const t = document.activeElement; t.blur(); document.querySelector('#dq-scroll').scrollTop = 0; t.focus({preventScroll: true}); }); await whole(`${at}, focus with the keyboard open`);
      await page.evaluate(() => { document.activeElement.blur(); window.__kb(0); });
      assert.deepEqual((await rects()).dz, closed.dz, `${at}: the sheet returns to its place when the keyboard closes`);
      await field.fill('');
    }
    // in a shorter half sheet the field is higher than the text area: its last line stays in view at each line and each later visual viewport event
    if (await page.locator('#dz').getAttribute('data-full') === '1') await page.locator('#dz-full').click();
    await page.locator('#dz-sheet-grip').focus(); for (let i = 0; i < 4; i++) await page.keyboard.press('ArrowDown');
    await field.focus(); await page.evaluate(h => window.__kb(h), KEYBOARD);
    for (let line = 1; line <= 8; line++) {
      await page.keyboard.insertText(`Line ${line} of the answer`); await page.keyboard.press('Enter'); await page.evaluate(() => visualViewport.dispatchEvent(new Event('scroll')));
      const b = await rects(); assert.ok(b.field[1] <= b.scroll[1] - 47.5 && b.field[1] > b.scroll[0], `shorter half sheet, line ${line}: ${JSON.stringify(b)}`);
    }
    await page.evaluate(() => { document.activeElement.blur(); window.__kb(0); }); await field.fill('');
    // a pinch zoom also shrinks the visual viewport, but it is no keyboard: the sheet stays where it is
    const before = (await rects()).dz;
    await page.evaluate(() => { Object.assign(visualViewport, {height: innerHeight / 2, offsetTop: 200, scale: 2}); visualViewport.dispatchEvent(new Event('resize')); });
    assert.deepEqual((await rects()).dz, before, 'a pinch zoom moves the sheet');
    // on desktop no keyboard covers the field: typing leaves the question where the operator scrolled it
    await page.setViewportSize({width: 1440, height: 900}); await page.evaluate(() => { Object.assign(visualViewport, {offsetTop: 0, scale: 1}); window.__kb(0); });
    const top = await page.evaluate(() => { const s = document.querySelector('#dq-scroll'), t = s.querySelector('textarea[data-text]');
      s.scrollTop += t.getBoundingClientRect().top - (s.getBoundingClientRect().bottom - 40); t.focus({preventScroll: true}); return s.scrollTop; });
    await page.keyboard.insertText('x');
    assert.equal(await page.evaluate(() => document.querySelector('#dq-scroll').scrollTop), top, 'typing on desktop scrolls the question');
  } finally { await ikarus.stop(); await board.stop(); }
});

test('on the Node viewer without /dil/ routes, OpenDIL questions fall back to the escaped plain form on desktop and phone', {timeout: 120000}, async () => {
  for (const viewport of [{width: 1440, height: 900}, {width: 390, height: 844}]) {
    const ikarus = await startIkarus({create: createServer});
    const questions = [
      question(11, {title: 'Which day for the OpenDIL release?', context: '#!opendil/v1\nPick a day\n\n<radio-group name="answer"><radio value="1">Tuesday</radio><radio value="2">Thursday</radio></radio-group>', options: ['Tuesday', 'Thursday']}),
      question(12, {title: 'Second OpenDIL question?', context: '#!opendil/v1\nPick again\n\n<radio-group name="answer"><radio value="1">Alpha</radio><radio value="2">Beta</radio></radio-group>', options: ['Alpha', 'Beta']}),
    ];
    const board = await standInBoard(questions, [ikarus.origin]);
    ikarus.config.board = board.origin;
    try {
      const page = await ikarus.open(viewport);
      await page.waitForFunction(() => document.querySelector('#g-dz b')?.textContent === '2');
      await page.locator('#g-dz').click();
      await page.locator('#dq-scroll .opt', {hasText: 'Thursday'}).waitFor();
      assert.equal(await page.locator('#dq-scroll .opt').count(), 2);
      assert.equal(await page.locator('#dq-scroll [data-dil]').count(), 0);
      assert.equal(await page.locator('#dq-scroll radio-group').count(), 0, 'OpenDIL markup must stay escaped text in plain fallback');
      assert.ok(!(await page.locator('#dq-scroll').innerText()).includes('Question unavailable'));
      assert.equal(await page.evaluate(() => { const s = document.getElementById('dq-scroll'); return s.scrollWidth > s.clientWidth; }), false);
      await page.locator('#dq-scroll .opt', {hasText: 'Thursday'}).click();
      await page.locator('#dq-foot [data-send]:not([aria-disabled])').click();
      await page.locator('#dz-bar', {hasText: 'No. 11 sent'}).waitFor();
      assert.equal(board.answers.get(11), 'token=token-11&choice=2&note=');
      // After the first missing /dil/question.mjs load, later OpenDIL questions render directly without retrying /dil/.
      await page.locator('#dq-scroll .opt', {hasText: 'Beta'}).waitFor();
      assert.equal(ikarus.asked.filter(r => r.url.endsWith('/dil/question.mjs')).length, 1);
      assert.deepEqual(ikarus.errors.filter(text => !/Failed to load resource.*404/.test(text)), []);
      await page.close();
    } finally { await ikarus.stop(); await board.stop(); }
  }
});
