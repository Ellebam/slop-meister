import test from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import {inline, linkify, md} from './decisions-md.mjs';
import {standInBoard, startIkarus, launchBrowser, question} from './decisions-board.fixture.mjs';

// Local loopback page server so popup tabs complete real HTTP navigation with zero network calls.
async function startTarget() {
  const hits = [];
  const server = http.createServer((req, res) => {
    hits.push(req.url);
    res.setHeader('Content-Type', 'text/html; charset=utf-8');
    res.setHeader('Connection', 'close');
    res.end(`<!doctype html><title>Target</title><h1>reached ${req.url}</h1>`);
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  const {port} = server.address();
  return {origin: `http://127.0.0.1:${port}`, hits, stop: () => { server.closeAllConnections(); return new Promise(resolve => server.close(resolve)); }};
}

test('decisions-md linkifies bare URLs, angle autolinks, and Markdown links safely', () => {
  const bare = inline('Preview: https://preview.example.test:8443/bloom.html. See (https://example.test/a?x=1&y=2) and **https://example.test/bold**.');
  assert.match(bare, /href="https:\/\/preview\.example\.test:8443\/bloom\.html"[^>]*>https:\/\/preview\.example\.test:8443\/bloom\.html<\/a>\./);
  assert.match(bare, /\(<a href="https:\/\/example\.test\/a\?x=1&#38;y=2"[^>]*>https:\/\/example\.test\/a\?x=1&#38;y=2<\/a>\)/);
  assert.match(bare, /<b><a href="https:\/\/example\.test\/bold"[^>]*>https:\/\/example\.test\/bold<\/a><\/b>\./);
  assert.match(inline('Angle <https://example.test/angle> ok'), /<a href="https:\/\/example\.test\/angle"[^>]*>https:\/\/example\.test\/angle<\/a>/);
  assert.match(inline('Keep `https://example.test/code` literal'), /<code>https:\/<wbr>\/<wbr>example\.test\/<wbr>code<\/code>/);
  assert.equal(inline('No anchor https://example.test/btn inside button', false).includes('<a '), false);
  // Hostile schemes and attribute breakout payloads stay inert text.
  const hostile = inline('javascript:alert(1) https://evil.test/"onclick="window.hacked=1 <https://evil.test/<script>>');
  assert.equal(hostile.includes('javascript:alert(1)"'), false);
  assert.equal(/<a [^>]*javascript:/.test(hostile), false);
  assert.equal(hostile.includes('onclick="'), false);
  assert.match(linkify('PR *draft* https://example.test/pr/605;'), /PR \*draft\* <a href="https:\/\/example\.test\/pr\/605"[^>]*>https:\/\/example\.test\/pr\/605<\/a>;/);
  assert.match(inline('**Preview: https://example.test/bloom.html**'), /^<b>Preview: <a href="https:\/\/example\.test\/bloom\.html"[^>]*>https:\/\/example\.test\/bloom\.html<\/a><\/b>$/);
  assert.match(inline('**https://example.test/bloom.html.**'), /^<b><a href="https:\/\/example\.test\/bloom\.html"[^>]*>https:\/\/example\.test\/bloom\.html<\/a>\.<\/b>$/);
  assert.match(inline('*See https://example.test/bloom.html.*'), /^<i>See <a href="https:\/\/example\.test\/bloom\.html"[^>]*>https:\/\/example\.test\/bloom\.html<\/a>\.<\/i>$/);
  const adjCode = inline('https://example.test/pr/`<id>`');
  assert.equal(adjCode.includes('\u0000'), false);
  assert.match(adjCode, /^<a href="https:\/\/example\.test\/pr\/"[^>]*>https:\/\/example\.test\/pr\/<\/a><code>&#60;id&#62;<\/code>$/);
});

test('decisions-md keeps an escaped pipe in its table cell and a section word inside its link', () => {
  const cells = src => [...md(src).matchAll(/<td>(.*?)<\/td>/g)].map(m => m[1]);
  assert.deepEqual(cells('| Key | Value |\n| --- | --- |\n| a \\| b | c |'), ['a | b', 'c']);
  const link = md('See [Read this. Command: run](https://example.test/run) first. Target: main');
  assert.match(link, /<a href="https:\/\/example\.test\/run"[^>]*>Read this\. Command: run<\/a>/);
  assert.match(link, /<h4>Target<\/h4><p>main<\/p>/); assert.equal(link.includes('<h4>Command</h4>'), false);
});

let browser;
test.before(async () => { browser = await launchBrowser(); });
test.after(async () => { await browser?.close(); });

async function openPopup(context, action) {
  const [popup] = await Promise.all([context.waitForEvent('page', {timeout: 30000}), action()]);
  await popup.waitForLoadState('domcontentloaded', {timeout: 30000});
  const url = popup.url(), heading = await popup.locator('h1').innerText();
  await popup.close();
  return {url, heading};
}

for (const mode of [
  {name: 'touch phone (390x844)', opts: {viewport: {width: 390, height: 844}, hasTouch: true, isMobile: true, reducedMotion: 'reduce'}, touch: true},
  {name: 'desktop (1440x900)', opts: {viewport: {width: 1440, height: 900}, reducedMotion: 'reduce'}, touch: false},
]) {
  test(`Decisions links and agent card handoff open cleanly on ${mode.name}, and camera drag opens no link`, {timeout: 180000}, async () => {
    let target, ikarus, board, context;
    try {
      target = await startTarget();
      const q1 = question(1, {
        title: `Review [title link](${target.origin}/title)`,
        context: `Preview page: ${target.origin}/bloom.html.\n\nAngle link: <${target.origin}/angle>\n\nUnsafe: javascript:alert(1) <img src=x onerror="window.hacked=1">`,
        recommendation: `Open [the spec](${target.origin}/rec) before merging.`,
        options: [`Ship [PR #605](${target.origin}/opt) now`, `Hold (${target.origin}/hold)`],
        run: 'run_000001', environment: 'spruce',
      });
      const q2 = question(2, {
        title: 'Approve pull request comment',
        actions: [{kind: 'pr-comment', target: {repository: 'team/repo', pull_request: 605, url: `${target.origin}/pr/605`}, command: 'gh pr comment 605', text: `Preview ${target.origin}/action-text`}],
      });
      ikarus = await startIkarus({host: 'spruce', aliases: {'spruce:run:run_000001': 'spruce:term-fixture'}, browser});
      board = await standInBoard([q1, q2], [ikarus.origin]);
      ikarus.config.board = board.origin; await ikarus.restart();
      context = await browser.newContext(mode.opts);
      const page = await context.newPage();
      page.setDefaultTimeout(60000);
      const cdp = mode.touch ? await context.newCDPSession(page) : null;
      const touch = (type, pts) => cdp.send('Input.dispatchTouchEvent', {type, touchPoints: pts.map(([x, y], id) => ({x, y, id}))});
      // Match browser.test.mjs, chrome-ui.test.mjs, and camera-page.test.mjs: use .click() for DOM controls/links because Linux headless Chromium does not reliably synthesize click from Input.dispatchTouchEvent, while still exercising real CDP touch on #ov and #dq.
      const act = loc => loc.click();
      await page.goto(ikarus.origin);
      await page.waitForFunction(() => window.__ikarus?.frames > 10 && window.__ikarus?.W?.agents?.some(a => a.name === 'fixture') && document.querySelector('#g-dz b')?.textContent === '2');
      // Software rendering slows DOM checks on headless Linux; clear the 3D pass once drawn while keeping camera/input live.
      await page.evaluate(() => { const {R} = window.__ikarus, {gl} = R; R.end = () => { gl.bindFramebuffer(gl.FRAMEBUFFER, null); gl.clear(gl.COLOR_BUFFER_BIT); }; });
      assert.equal(await page.evaluate(() => document.body.classList.contains('touch')), mode.touch);

      // Wrong input: dragging the camera across the scene moves the camera and opens neither a link nor a card.
      let popups = 0;
      const onPage = () => { popups++; };
      context.on('page', onPage);
      const yawBefore = await page.evaluate(() => window.__ikarus.cam.yaw);
      const box = await page.locator('#ov').boundingBox();
      const sx = box.x + box.width * 0.5, sy = box.y + box.height * 0.35;
      if (mode.touch) {
        await touch('touchStart', [[sx, sy]]);
        for (let i = 1; i <= 6; i++) await touch('touchMove', [[sx + i * 20, sy + i * 6]]);
        await touch('touchEnd', []);
      } else {
        await page.mouse.move(sx, sy); await page.mouse.down(); await page.mouse.move(sx + 120, sy + 36, {steps: 6}); await page.mouse.up();
      }
      await page.waitForFunction(() => /Auto.*\d+ s/.test(document.getElementById('b-auto').textContent));
      const yawAfter = await page.evaluate(() => window.__ikarus.cam.yaw);
      assert.notEqual(yawAfter, yawBefore, 'camera drag must turn the scene');
      assert.equal(popups, 0, 'camera drag must not open a link');
      assert.equal(await page.locator('#card').isHidden(), true, 'camera drag must not open a card');
      context.off('page', onPage);

      // Agent card handoff: open the asking agent's card via Agents and follow its Decisions button to Q1.
      await act(page.locator('#b-board'));
      await page.locator('#board').waitFor();
      await act(page.locator('#board-body button.row', {hasText: 'fixture'}));
      await page.locator('#cq [data-q="1"]').waitFor();
      await act(page.locator('#cq [data-q="1"]'));
      await page.locator('#dq-title', {hasText: 'Review title link'}).waitFor();

      // Verify link styling across context, recommendation, and options (no browser default blue rgb(0, 0, 238)) and zero horizontal overflow.
      const styleCheck = await page.evaluate(() => {
        const scroll = document.querySelector('#dq-scroll');
        const colors = [...document.querySelectorAll('#dq a')].map(a => ({href: a.getAttribute('href'), color: getComputedStyle(a).color, touchAction: getComputedStyle(a).touchAction}));
        return {overflow: scroll.scrollWidth > scroll.clientWidth, colors};
      });
      assert.equal(styleCheck.overflow, false, 'bare URLs must wrap without horizontal overflow');
      assert.ok(styleCheck.colors.length >= 6, 'all Markdown, bare, and angle links rendered as anchors');
      for (const item of styleCheck.colors) {
        assert.notEqual(item.color, 'rgb(0, 0, 238)', `unstyled link color for ${item.href}`);
        assert.equal(item.touchAction, 'manipulation', `touch-action for ${item.href}`);
      }

      if (mode.touch) {
        // Real CDP touchStart/touchEnd on a Decisions link while D.here is false must not mutate #dq-foot during pointerdown (mobile Safari tap-cancellation bug).
        const probeLink = page.locator('.b-rec a');
        await probeLink.scrollIntoViewIfNeeded();
        const lb = await probeLink.boundingBox();
        await page.evaluate(() => {
          window.__footMuts = 0; window.__touchDown = null;
          window.__footObs = new MutationObserver(m => { window.__footMuts += m.length; });
          window.__footObs.observe(document.getElementById('dq-foot'), {childList: true, subtree: true, characterData: true});
          document.querySelector('.b-rec a').addEventListener('pointerdown', e => { window.__touchDown = e.pointerType; }, {once: true});
        });
        const extraPages = [];
        const onExtra = p => extraPages.push(p);
        context.on('page', onExtra);
        await touch('touchStart', [[lb.x + lb.width / 2, lb.y + lb.height / 2]]);
        const downCheck = await page.evaluate(() => {
          const footMuts = window.__footMuts + window.__footObs.takeRecords().length;
          window.__footObs.disconnect();
          return {pointerType: window.__touchDown, footMuts};
        });
        await touch('touchEnd', []);
        await page.evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
        context.off('page', onExtra);
        for (const p of new Set([...extraPages, ...context.pages().filter(x => x !== page)])) await p.close().catch(() => {});
        await cdp.detach();
        assert.equal(downCheck.pointerType, 'touch', 'real CDP touchStart must fire touch pointerdown on the Decisions link');
        assert.equal(downCheck.footMuts, 0, 'touch pointerdown inside Decisions must not mutate #dq-foot');
      }

      // Tap/click every link surface in Q1: recommendation Markdown link, context bare URL, angle autolink, and option link.
      for (const [selector, expectedPath] of [
        ['.b-rec a', '/rec'],
        [`.b-ctx a[href="${target.origin}/bloom.html"]`, '/bloom.html'],
        [`.b-ctx a[href="${target.origin}/angle"]`, '/angle'],
        ['.opt a >> nth=0', '/opt'],
      ]) {
        const loc = page.locator(selector);
        await loc.scrollIntoViewIfNeeded();
        const got = await openPopup(context, () => act(loc));
        assert.equal(got.url, `${target.origin}${expectedPath}`);
        assert.equal(got.heading, `reached ${expectedPath}`);
      }
      assert.equal(await page.locator('.opt input').first().isChecked(), false, 'tapping a link inside an option must not select the radio');

      // Full-screen mode on phone/desktop: bare URL in approval action target and text opens cleanly.
      await act(page.locator('#dz-full'));
      await act(page.locator('.pill.nv[data-nav="1"]'));
      await page.locator('#dq-title', {hasText: 'Approve pull request comment'}).waitFor();
      for (const expectedPath of ['/pr/605', '/action-text']) {
        const loc = page.locator(`.act a[href="${target.origin}${expectedPath}"]`);
        await loc.scrollIntoViewIfNeeded();
        const got = await openPopup(context, () => act(loc));
        assert.equal(got.url, `${target.origin}${expectedPath}`);
        assert.equal(got.heading, `reached ${expectedPath}`);
      }

      assert.equal(await page.evaluate(() => window.hacked), undefined);
      assert.deepEqual(ikarus.errors, []);
    } finally {
      await context?.close();
      await ikarus?.stop();
      await board?.stop();
      await target?.stop();
    }
  });
}
