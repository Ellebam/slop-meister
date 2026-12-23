import test from 'node:test';
import assert from 'node:assert/strict';
import {standInBoard, startIkarus, launchBrowser, question, FLEET, CONTEXTS, clearSoftware3d, waitSettled} from './decisions-board.fixture.mjs';

let browser;
test.before(async () => { browser = await launchBrowser(); });
test.after(async () => { await browser?.close(); });

// The share of the scene that is brighter than its dark ground, read right after a frame is drawn.
const litShare = page => page.evaluate(() => new Promise(resolve => {
  const E = window.__ikarus, {R} = E, {gl} = R, end = R.end;
  R.end = (...args) => { end(...args); R.end = end; const w = gl.drawingBufferWidth, h = gl.drawingBufferHeight, px = new Uint8Array(w * h * 4); gl.readPixels(0, 0, w, h, gl.RGBA, gl.UNSIGNED_BYTE, px);
    let lit = 0; for (let i = 0; i < px.length; i += 4) if (px[i] + px[i + 1] + px[i + 2] > 150) lit++; resolve(lit / (w * h)); };
  E.markDirty();
}));

// A timer of the page itself: a timer that the page set earlier for a shorter time has run by then, however busy the computer is.
const pageTime = (page, ms) => page.evaluate(wait => new Promise(resolve => setTimeout(resolve, wait)), ms);

test('the scene draws again after the browser took its graphics context, given back or not', {timeout: 120000}, async () => {
  const ikarus = await startIkarus({host: 'mac', sessions: FLEET, contexts: CONTEXTS, browser});
  const ctx = await browser.newContext({viewport: {width: 390, height: 500}});
  try {
    const page = await ctx.newPage(), errors = []; page.setDefaultTimeout(30000); page.on('pageerror', error => errors.push(error.message));
    await page.goto(ikarus.origin); await waitSettled(page);
    const before = await litShare(page); assert.ok(before > .005, String(before));
    for (const back of [true, false]) {
      const canvas = await page.evaluateHandle(() => document.getElementById('gl'));
      await page.evaluate(giveBack => { const ext = window.__ikarus.R.gl.getExtension('WEBGL_lose_context'); ext.loseContext(); if (giveBack) setTimeout(() => ext.restoreContext(), 200); }, back);
      await page.waitForFunction(() => window.__ikarus.R.gl.isContextLost());
      await page.waitForFunction(() => !window.__ikarus.R.gl.isContextLost());
      const drawn = await page.evaluate(() => window.__ikarus.drawnFrames);
      await page.waitForFunction(n => window.__ikarus.drawnFrames > n + 5, drawn);
      const after = await litShare(page); assert.ok(after > before / 2, `${back}: ${after} of ${before}`);
      assert.equal(await page.evaluate(old => old === document.getElementById('gl'), canvas), back, 'a context that does not come back needs a new canvas');
      assert.equal(await page.locator('#nogl').isHidden(), true);
    }
    // The browser refuses four new contexts, as it does after repeated losses. The page says so and goes on trying.
    await page.evaluate(() => { let refuse = 4; const get = HTMLCanvasElement.prototype.getContext;
      HTMLCanvasElement.prototype.getContext = function (kind, ...rest) { return kind === 'webgl2' && refuse-- > 0 ? null : get.call(this, kind, ...rest); };
      window.__ikarus.R.gl.getExtension('WEBGL_lose_context').loseContext(); });
    await page.locator('#nogl').waitFor({state: 'visible'});
    await page.locator('#nogl').waitFor({state: 'hidden'});
    const drawn = await page.evaluate(() => window.__ikarus.drawnFrames);
    await page.waitForFunction(n => window.__ikarus.drawnFrames > n + 5, drawn);
    assert.deepEqual(errors, []);
  } finally { await ctx.close(); await ikarus.stop(); }
});

test('a page whose first graphics context is refused draws by itself, and says so until then', {timeout: 60000}, async () => {
  const ikarus = await startIkarus({host: 'mac', sessions: FLEET, contexts: CONTEXTS, browser});
  const ctx = await browser.newContext({viewport: {width: 390, height: 500}});
  try {
    const page = await ctx.newPage(); page.setDefaultTimeout(30000);
    await page.addInitScript(() => { let refuse = 2; const get = HTMLCanvasElement.prototype.getContext;
      HTMLCanvasElement.prototype.getContext = function (kind, ...rest) { return kind === 'webgl2' && refuse-- > 0 ? null : get.call(this, kind, ...rest); }; });
    await page.goto(ikarus.origin); await page.locator('#nogl').waitFor({state: 'visible'});
    await page.waitForFunction(() => window.__ikarus?.drawnFrames > 5 && document.getElementById('world').textContent === 'Live');
    assert.equal(await page.locator('#nogl').isHidden(), true); assert.ok(await page.evaluate(() => window.__ikarus.W.agents.length) > 0);
  } finally { await ctx.close(); await ikarus.stop(); }
});

test('the scene draws on the canvas of the page after a loss during the start, and after the old context came back to a hidden page', {timeout: 90000}, async () => {
  const ikarus = await startIkarus({host: 'mac', sessions: FLEET, contexts: CONTEXTS, browser});
  const ctx = await browser.newContext({viewport: {width: 390, height: 500}});
  try {
    const page = await ctx.newPage(); page.setDefaultTimeout(20000);
    await page.addInitScript(() => { let first = true; const get = HTMLCanvasElement.prototype.getContext;
      HTMLCanvasElement.prototype.getContext = function (kind, ...rest) { if (kind === 'webgl2' && window.refuse) return null; const gl = get.call(this, kind, ...rest);
        if (kind === 'webgl2' && first) { first = false; gl.getExtension('WEBGL_lose_context').loseContext(); } return gl; }; });
    const drawsOn = async from => { await page.waitForFunction(n => window.__ikarus?.drawnFrames > n + 5 && window.__ikarus.R.gl.canvas === document.getElementById('gl') && !window.__ikarus.R.gl.isContextLost(), from); assert.ok(await litShare(page) > .005); };
    await page.goto(ikarus.origin); await drawsOn(0);
    const show = hidden => page.evaluate(value => { Object.defineProperty(document, 'hidden', {configurable: true, get: () => value}); document.dispatchEvent(new Event('visibilitychange')); }, hidden);
    await page.evaluate(() => { window.refuse = true; window.old = window.__ikarus.R.gl; window.back = window.old.getExtension('WEBGL_lose_context'); window.back.loseContext(); });
    await page.waitForFunction(() => window.old.canvas !== document.getElementById('gl')); await show(true); await pageTime(page, 2500);
    await page.evaluate(() => { window.back.restoreContext(); window.refuse = false; }); await page.waitForFunction(() => !window.old.isContextLost());
    const drawn = await page.evaluate(() => window.__ikarus.drawnFrames); await show(false); await drawsOn(drawn);
  } finally { await ctx.close(); await ikarus.stop(); }
});

test('the Fleet card shows no zero before the first sample, and the zeros of an empty one', {timeout: 60000}, async () => {
  const ikarus = await startIkarus({host: 'mac', browser}), ctx = await browser.newContext({viewport: {width: 390, height: 844}, reducedMotion: 'reduce'});
  try {
    await ikarus.publish([]);
    const page = await ctx.newPage(); page.setDefaultTimeout(20000);
    let letGo; const held = new Promise(resolve => { letGo = resolve; }); await page.route('**/api/events*', async route => { await held; await route.continue().catch(() => {}); });
    await page.goto(ikarus.origin); await clearSoftware3d(page); await page.evaluate(() => window.__ikarus.select(window.__ikarus.W.core));
    const row = label => page.locator('#card').getByText(label, {exact: true}).locator('xpath=..').innerText().then(text => text.replace(label, '').trim());
    assert.deepEqual([await row('Actions per minute'), await row('Working')], ['unknown', 'unknown']);
    letGo(); await page.waitForFunction(() => document.getElementById('world').textContent === 'Live');
    await page.locator('#card').getByText('0 of 0', {exact: true}).waitFor();
    assert.deepEqual([await row('Actions per minute'), await row('Working')], ['0', '0 of 0']);
  } finally { await ctx.close(); await ikarus.stop(); }
});

test('a page whose frames keep the browser busy leaves as much time free for taps, also when the browser paints after the drawing, and never rests for a sleep', {timeout: 60000}, async () => {
  const ikarus = await startIkarus({host: 'mac', sessions: FLEET, contexts: CONTEXTS, browser});
  const ctx = await browser.newContext({viewport: {width: 390, height: 500}});
  try {
    const page = await ctx.newPage(); page.setDefaultTimeout(30000);
    // From the switch on, the browser is busy for `busy` ms after each drawn frame. `free` keeps the time from then to the next drawn frame.
    await page.addInitScript(() => { const raf = window.requestAnimationFrame; let end = 0; window.free = [];
      window.requestAnimationFrame = tick => raf.call(window, now => { const drawn = window.__ikarus?.drawnFrames, start = performance.now(); tick(now);
        if (!window.busy || window.__ikarus.drawnFrames === drawn) return;
        if (window.sleep) { window.sleep = false; const clock = performance.now.bind(performance); performance.now = () => clock() + 3e5; }
        if (end) window.free.push(start - end); const until = performance.now() + window.busy; while (performance.now() < until); end = performance.now(); }); });
    await page.goto(ikarus.origin); await clearSoftware3d(page); await waitSettled(page);
    for (const [busy, frames] of [[80, 15], [650, 5]]) {
      await page.evaluate(value => { window.busy = value; window.free = []; }, busy);
      await page.waitForFunction(n => window.free.length >= n, frames + 1);
      const free = (await page.evaluate(() => window.free.slice(1))).sort((a, b) => a - b); // the first one can belong to the frame before
      assert.ok(free[Math.floor(frames / 5)] >= busy - 10, `${busy}: ${free.map(Math.round)}`);
    }
    // The phone sleeps for five minutes between a frame and its timer. That is no frame time to rest for.
    const drawn = await page.evaluate(() => { window.sleep = true; return window.__ikarus.drawnFrames; });
    await page.waitForFunction(n => window.__ikarus.drawnFrames > n + 5, drawn, {timeout: 10000});
  } finally { await ctx.close(); await ikarus.stop(); }
});

test('a calm page keeps the size of its picture, also when each of its frames is slow', {timeout: 120000}, async () => {
  const ikarus = await startIkarus({sessions: FLEET, contexts: CONTEXTS, browser}), ctx = await browser.newContext({viewport: {width: 800, height: 600}});
  try {
    const page = await ctx.newPage();
    await page.goto(ikarus.origin + '/'); await clearSoftware3d(page);
    // Only calm frames are made slow here. The page may shrink the picture for slow frames with motion.
    await page.evaluate(() => {
      const E = window.__ikarus, gl = document.getElementById('gl'); let last = null; window.calm = 0; window.sizes = [];
      E.onDraw = (_, active) => {
        const size = active ? null : gl.width + 'x' + gl.height;
        if (size && last) { window.calm++; if (size !== last) window.sizes.push(last + ' to ' + size); }
        last = size;
        if (size) for (const end = performance.now() + 45; performance.now() < end;);
      };
    });
    await page.waitForFunction(() => window.calm >= 60, null, {timeout: 60000});
    assert.deepEqual(await page.evaluate(() => window.sizes), []);
  } finally { await ctx.close(); await ikarus.stop(); }
});

test('a page shows no zero before its first state, refreshes by itself when it is opened again, and pauses only while newer pages take every place', {timeout: 120000}, async () => {
  const ikarus = await startIkarus({host: 'mac', sessions: FLEET, contexts: CONTEXTS, browser}), stop = new AbortController();
  const ctx = await browser.newContext({viewport: {width: 390, height: 844}, isMobile: true, hasTouch: true, reducedMotion: 'reduce'});
  try {
    const raw = await (await fetch(ikarus.origin)).text();
    assert.match(raw, /id="world">Loading</); assert.ok(!/<b>0%?<\/b><span>(need you|done|working)/.test(raw));
    const page = await ctx.newPage(), opened = [], ended = [], errors = []; page.setDefaultTimeout(30000); page.on('pageerror', error => errors.push(error.message));
    page.on('request', r => { if (r.url().includes('/api/events')) opened.push(r); });
    for (const kind of ['requestfailed', 'requestfinished']) page.on(kind, r => { if (r.url().includes('/api/events')) ended.push(r); });
    // The server runs a new release from the second connection on, and that answer comes only when it is let go.
    let reads = 0, letGo; const held = new Promise(resolve => { letGo = resolve; });
    await page.route('**/api/version', async route => { if (++reads === 1) return route.continue(); await held; await route.fulfill({json: {integrity: true, revision: 'b'.repeat(40), content: 'b'.repeat(64)}}).catch(() => {}); });
    await page.goto(ikarus.origin); await clearSoftware3d(page);
    const live = () => page.waitForFunction(() => document.getElementById('world').textContent === 'Live' && /hosts/.test(document.getElementById('tag').textContent));
    await live(); assert.equal(opened.length, 1);
    const show = hidden => page.evaluate(value => { Object.defineProperty(document, 'hidden', {configurable: true, get: () => value}); document.dispatchEvent(new Event('visibilitychange')); }, hidden);
    await pageTime(page, 5000); await show(true);
    for (const end = Date.now() + 30000; !ended.length && Date.now() < end;) await pageTime(page, 100);
    assert.deepEqual([opened.length, ended.length], [1, 1]);
    const again = page.waitForResponse(r => r.url().includes('/api/events')); await show(false); await again; await live(); assert.equal(opened.length, 2);
    const others = []; // A response that nothing holds is collected, and that closes its stream.
    const fill = async () => { for (let i = 0; i < 10; i++) others.push(await fetch(ikarus.origin + '/api/events', {signal: stop.signal}));
      await page.waitForFunction(() => document.getElementById('world').textContent === 'Paused'); };
    await fill();
    assert.equal(await page.locator('#tag').innerText(), 'open on too many pages · tap to go on here');
    assert.equal(reads, 2); letGo(); await pageTime(page, 6000); assert.equal(opened.length, 2, 'a paused page does not come back by itself, also not for a new release');
    const loaded = page.waitForEvent('load', {timeout: 10000}); await show(true); await show(false); await loaded; await live(); assert.equal(opened.length, 4, 'opened again it goes on without a tap, and then with the new release');
    await fill(); await page.locator('#ov').tap({position: {x: 20, y: 400}}); await live(); assert.equal(opened.length, 5, 'a tap brings a visible page back');
    assert.deepEqual(errors, []);
    assert.ok(others.every(response => response.ok));
  } finally { stop.abort(); await ctx.close(); await ikarus.stop(); }
});

test('a consent question reads in sections on a phone, its quoted text as Markdown or as its exact characters, and nothing scrolls sideways', {timeout: 120000}, async () => {
  const wide = 'word_' + 'x'.repeat(120), comment = `\n**after** the \`fix\` <b>plain</b>\r\n1. one\n2. [\`path:12\`](https://example.test/a) ${wide}\n`;
  const ask = question(1, {title: 'Post a reply?', context: `Post one reply. Action: post a comment. Command: \`gh issue comment 1 ${wide}\`. **Target:** team/repo #1. Risk: low.\n\nExact text to post:\n\n\`\`\`\n${comment}\n\`\`\`\n\n\`\`\`sh\ngh issue comment 1 --body-file ${wide} *raw*\n\`\`\``,
    options: ['Post it', 'Hold'], table: {headers: ['Head_' + wide, 'Two', 'Three'], rows: [['a', wide, 'c']]}});
  const act = question(2, {title: 'Comment?', posted: 1796342500, actions: [{kind: 'pr-comment', target: {repository: 'team/repo', pull_request: 605}, command: 'gh pr comment 605', text: comment}]});
  const many = question(3, {title: 'Many columns?', posted: 1796342400, table: {headers: Array.from({length: 24}, (_, i) => 'Head' + i), rows: [Array(24).fill('cell')]}});
  const ikarus = await startIkarus({browser}), board = await standInBoard([ask, act, many], [ikarus.origin]); ikarus.config.board = board.origin;
  try {
    const page = await ikarus.open({width: 390, height: 844}), pane = page.locator('#dq-scroll'), source = pane.locator('[data-raw]');
    await page.waitForFunction(() => document.querySelector('#g-dz b').textContent === '3'); await page.locator('#g-dz').click();
    const sideways = () => pane.evaluate(el => [el, ...el.querySelectorAll('*')].filter(e => e.scrollWidth > e.clientWidth + 1 && e.clientWidth && getComputedStyle(e).display !== 'inline').map(e => e.outerHTML.slice(0, 80)));
    const full = () => pane.locator('blockquote').first().evaluate(e => e.offsetWidth === e.parentElement.clientWidth);
    const open = async n => { const row = page.locator(`#dz-body .qrow[data-q="${n}"]`); if (!await row.isVisible()) await page.locator('#dz-queue').click(); await row.click(); };
    await open(1);
    assert.deepEqual(await pane.locator('.b-ctx > h4').allInnerTexts(), ['Action', 'Command', 'Target', 'Risk', 'Exact text to post']);
    assert.equal(await pane.locator('.b-ctx blockquote b').innerText(), 'after'); assert.equal(await pane.locator('.b-ctx blockquote li').count(), 2);
    assert.equal(await pane.locator('.b-ctx blockquote a').innerText(), 'path:12', 'code inside the label of a link'); assert.ok(await full(), 'a quote uses the whole width');
    assert.match(await pane.locator('.b-ctx > pre').innerText(), /\*raw\*$/, 'a command stays as it is'); assert.deepEqual(await sideways(), []);
    await source.click(); assert.equal(await source.getAttribute('aria-pressed'), 'true'); assert.deepEqual(await sideways(), []);
    // The text of an action is what goes out, so Source gives every character of it, and a new question starts rendered again.
    await open(2); assert.equal(await source.getAttribute('aria-pressed'), 'false'); assert.equal(await pane.locator('.act blockquote b').innerText(), 'after');
    assert.ok(await full());
    assert.deepEqual(await pane.locator('.act h4').allInnerTexts(), ['Target', 'Command', 'Comment']); assert.deepEqual(await sideways(), []);
    await source.click(); assert.equal(await pane.locator('.act blockquote').evaluate(e => e.textContent), comment);
    await source.click(); assert.equal(await pane.locator('.act blockquote b').innerText(), 'after');
    await open(3); assert.deepEqual(await pane.locator('table').evaluate(e => [getComputedStyle(e.parentElement).overflowX, e.parentElement.scrollWidth > e.parentElement.clientWidth]), ['auto', true], 'a table with too many columns scrolls in its own box, so no column is lost');
    assert.deepEqual([...board.answers], []); assert.deepEqual(ikarus.errors, []);
  } finally { await ikarus.stop(); await board.stop(); }
});
