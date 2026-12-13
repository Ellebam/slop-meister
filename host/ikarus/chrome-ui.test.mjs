import test from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import {mkdtemp, rm, realpath} from 'node:fs/promises';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {createRequire} from 'node:module';
import {LiveState} from './live-state.mjs';
import {createServer} from './server.mjs';
import {publishSnapshot, SNAPSHOT_VERSION} from './snapshot.mjs';

const require = createRequire(new URL('../package.json', import.meta.url));
const {chromium} = require('@playwright/test');

const overlaps = (a, b) => !(a.right <= b.left + 0.5 || b.right <= a.left + 0.5 || a.bottom <= b.top + 0.5 || b.bottom <= a.top + 0.5);

test('top-bar chips and controls bar use borderless fleet-heart glow and adapt cleanly down to 320px', {timeout: 120000}, async () => {
  let board, server, dir, browser;
  try {
    board = http.createServer((req, res) => {
      res.setHeader('Access-Control-Allow-Origin', req.headers.origin || '*');
      res.setHeader('Access-Control-Allow-Credentials', 'true');
      if (req.method === 'OPTIONS') { res.writeHead(204); res.end(); return; }
      res.writeHead(200, {'Content-Type': 'application/json'});
      res.end(JSON.stringify({actor: 'operator', questions: [{number: 1, title: 'Check glow', context: 'ctx', recommendation: 'ok', kind: 'choice', options: ['Yes', 'No'], plot: 'hollow', run: 'mac:term-0', posted: Math.floor(Date.now() / 1000) - 60, token: 'tok'}]}));
    });
    await new Promise(r => board.listen(0, '127.0.0.1', r));
    dir = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-chrome-ui-')));
    const live = new LiveState({host: 'spruce', senders: ['mac'], labels: {mac: 'Mac'}}), config = {host: '', origin: '', board: `http://127.0.0.1:${board.address().port}`};
    server = createServer(() => live.value(), config, id => live.icon(id));
    await new Promise(r => server.listen(0, '127.0.0.1', r));
    config.host = `127.0.0.1:${server.address().port}`; config.origin = `http://${config.host}`;

    const now = Date.now();
    await publishSnapshot(dir, {version: SNAPSHOT_VERSION, epoch: 'chrome', sequence: 0, aliases: {}, contexts: [], events: [],
      sessions: [{id: 'mac:term-0', host: 'mac', name: 'worker-0', tool: 'Claude Code', status: 'connected', plot: 'hollow', turn: 'asks'}],
      host: {id: 'mac', status: 'live', sampledAt: new Date(now).toISOString(), sources: {terminals: true, runs: true, inbox: true}}});
    await live.read(dir); server.broadcast();
    browser = await chromium.launch({headless: true});

    for (const [label, viewport, maxCtrlH] of [
      ['desktop', {width: 1440, height: 900}, 58],
      ['narrow-desktop', {width: 760, height: 720}, 58],
      ['phone', {width: 390, height: 844}, 105],
      ['too-narrow', {width: 320, height: 568}, 150],
    ]) {
      const page = await browser.newPage({viewport, hasTouch: viewport.width < 720});
      const errors = [];
      page.on('pageerror', err => errors.push(String(err)));
      await page.goto(config.origin + '/', {waitUntil: 'domcontentloaded'});
      await page.waitForFunction(() => !document.getElementById('g-dz').hidden && window.__ikarus?.W?.agents?.length === 1 && window.__ikarus?.R?.gl, null, {timeout: 20000});
      const f0 = await page.evaluate(() => { const E = window.__ikarus, {gl} = E.R; E.R.end = () => { gl.bindFramebuffer(gl.FRAMEBUFFER, null); gl.clear(gl.COLOR_BUFFER_BIT); }; return E.frames; });
      await page.waitForFunction(n => window.__ikarus.frames > n, f0);

      const layout = await page.evaluate(() => {
        const box = el => { const r = el.getBoundingClientRect(); return {left: r.left, right: r.right, top: r.top, bottom: r.bottom, width: r.width, height: r.height}; };
        const chips = [...document.querySelectorAll('#glance button:not([hidden])')].map(el => { const cs = getComputedStyle(el); return {id: el.id, box: box(el), border: cs.borderTopWidth, shadow: cs.boxShadow}; });
        const btns = [...document.querySelectorAll('#controls button')].map(el => { const cs = getComputedStyle(el); return {id: el.id || el.dataset.mode, box: box(el), border: cs.borderTopWidth, shadow: cs.boxShadow}; });
        const anyBorderedBtn = [...document.querySelectorAll('button')].filter(el => { const cs = getComputedStyle(el); return cs.borderTopWidth !== '0px' || cs.borderRightWidth !== '0px' || cs.borderBottomWidth !== '0px' || cs.borderLeftWidth !== '0px' || cs.boxShadow !== 'none'; }).map(el => el.id || el.className || el.textContent.trim());
        const seg = box(document.querySelector('#controls .seg'));
        const segStyle = getComputedStyle(document.querySelector('#controls .seg'));
        const demo = document.getElementById('b-demo');
        const labelsBefore = getComputedStyle(document.getElementById('b-labels'), '::before').content;
        return {vw: innerWidth, scrollW: document.documentElement.scrollWidth, chips, btns, anyBorderedBtn, seg, segBorder: segStyle.borderTopWidth, segBg: segStyle.backgroundColor, segOverflow: segStyle.overflow,
          demoInBrand: Boolean(demo?.closest('#brand')), demoBox: box(demo), labelsBefore, hasFleetbar: Boolean(document.getElementById('fleetbar')), hasHint: Boolean(document.getElementById('hint')),
          legend: box(document.getElementById('legend')), controls: box(document.getElementById('controls'))};
      });

      assert.equal(errors.length, 0, `${label}: ${errors.join('; ')}`);
      assert.ok(layout.scrollW <= layout.vw, `${label}: horizontal overflow ${layout.scrollW} > ${layout.vw}`);
      assert.equal(layout.segBorder, '0px', `${label}: .seg must have no hard border`);
      assert.deepEqual(layout.anyBorderedBtn, [], `${label}: all buttons must be borderless with no box-shadow`);
      assert.equal(layout.segBg, 'rgba(0, 0, 0, 0)', `${label}: .seg must have no inner container box`);
      assert.equal(layout.segOverflow, 'visible', `${label}: .seg must not clip focus outlines or glow`);
      assert.equal(layout.demoInBrand, true, `${label}: Demo must sit in #brand separated from Labels`);
      assert.equal(layout.labelsBefore, 'none', `${label}: Labels must have no static ::before dot`);
      assert.equal(layout.hasFleetbar, false, `${label}: #fleetbar must be removed`);
      assert.equal(layout.hasHint, false, `${label}: #hint must be removed`);
      assert.ok(layout.controls.height <= maxCtrlH, `${label}: controls height ${layout.controls.height} > ${maxCtrlH}`);
      assert.ok(layout.legend.bottom <= layout.controls.top + 1, `${label}: legend overlaps controls`);
      assert.equal(layout.chips.length, 4, `${label}: all 4 top-bar chips visible`);
      const minH = viewport.width < 720 ? 44 : 38;
      for (const item of [...layout.chips, ...layout.btns]) {
        assert.equal(item.border, '0px', `${label} ${item.id}: must have no hard border`);
        assert.ok(item.box.left >= -0.5 && item.box.right <= layout.vw + 0.5, `${label} ${item.id}: clipped horizontally`);
        assert.ok(item.box.height >= minH, `${label} ${item.id}: height ${item.box.height} < ${minH}`);
      }
      if (viewport.width < 720) assert.ok(layout.demoBox.height >= 44, `${label}: #b-demo touch height ${layout.demoBox.height} < 44`);
      for (let i = 0; i < layout.chips.length; i++) for (let j = i + 1; j < layout.chips.length; j++)
        assert.equal(overlaps(layout.chips[i].box, layout.chips[j].box), false, `${label}: chips ${layout.chips[i].id} and ${layout.chips[j].id} overlap`);
      for (let i = 0; i < layout.btns.length; i++) for (let j = i + 1; j < layout.btns.length; j++)
        assert.equal(overlaps(layout.btns[i].box, layout.btns[j].box), false, `${label}: controls ${layout.btns[i].id} and ${layout.btns[j].id} overlap`);

      if (label === 'phone') {
        // Dragging the scene (switching Auto on -> Auto 10 s) must stay two rows without shifting neighboring dock buttons.
        const beforeDrag = await page.evaluate(() => ({labelsLeft: document.getElementById('b-labels').getBoundingClientRect().left, boardLeft: document.getElementById('b-board').getBoundingClientRect().left}));
        await page.mouse.move(195, 240); await page.mouse.down(); await page.mouse.move(270, 240, {steps: 5}); await page.mouse.up();
        await page.waitForFunction(() => /Auto \d+ s/.test(document.getElementById('b-auto').textContent), null, {timeout: 10000});
        const afterDrag = await page.evaluate(() => ({
          ctrlH: document.getElementById('controls').getBoundingClientRect().height,
          labelsLeft: document.getElementById('b-labels').getBoundingClientRect().left,
          boardLeft: document.getElementById('b-board').getBoundingClientRect().left,
        }));
        assert.ok(afterDrag.ctrlH <= maxCtrlH, `phone Auto countdown wrapped controls to ${afterDrag.ctrlH}px`);
        assert.ok(Math.abs(afterDrag.labelsLeft - beforeDrag.labelsLeft) < 1, `Labels button shifted during Auto countdown: ${beforeDrag.labelsLeft} -> ${afterDrag.labelsLeft}`);
        assert.ok(Math.abs(afterDrag.boardLeft - beforeDrag.boardLeft) < 1, `Agents button shifted during Auto countdown: ${beforeDrag.boardLeft} -> ${afterDrag.boardLeft}`);

        // Opening Agents on phone hides #bottom (including #legend) and uses the full lower safe area.
        await page.click('#b-board');
        const sheetState = await page.evaluate(() => ({
          bottomVis: getComputedStyle(document.getElementById('bottom')).visibility,
          legendVis: getComputedStyle(document.getElementById('legend')).visibility,
          boardBorder: getComputedStyle(document.getElementById('board')).borderTopWidth,
          closeBox: document.getElementById('board-close').getBoundingClientRect(),
        }));
        assert.equal(sheetState.bottomVis, 'hidden', 'phone Agents sheet must hide #bottom');
        assert.equal(sheetState.legendVis, 'hidden', 'phone Agents sheet must hide #legend');
        assert.equal(sheetState.boardBorder, '0px', '#board must be borderless');
        assert.ok(sheetState.closeBox.width >= 44 && sheetState.closeBox.height >= 44, '#board-close must be >= 44x44 on phone');
      }

      if (label === 'desktop') {
        const styleOf = sel => page.evaluate(s => { const cs = getComputedStyle(document.querySelector(s)); return {bg: cs.backgroundImage, ts: cs.textShadow, sh: cs.boxShadow, tr: cs.transform}; }, sel);
        const beforeHoverChip = await styleOf('#g-done');
        await page.hover('#g-done');
        const hoverChip = await styleOf('#g-done');
        assert.equal(beforeHoverChip.bg, 'none');
        assert.match(hoverChip.bg, /radial-gradient/);
        assert.equal(hoverChip.sh, 'none');
        assert.notEqual(hoverChip.ts, 'none');

        const beforeHoverCtrl = await styleOf('#b-board');
        await page.hover('#b-board');
        assert.equal(beforeHoverCtrl.bg, 'none');
        assert.match((await styleOf('#b-board')).bg, /radial-gradient/);

        await page.click('#b-board'); await page.mouse.move(10, 10);
        assert.match((await styleOf('#b-board')).bg, /radial-gradient/);
        await page.click('#g-dz'); await page.mouse.move(10, 10);
        assert.match((await styleOf('#g-dz')).bg, /radial-gradient/);
        assert.equal(await page.evaluate(() => getComputedStyle(document.getElementById('g-dz')).borderTopWidth), '0px');

        // Reduced motion: holding pointer down on an already-selected .seg button must still brighten its glow with transform: none.
        await page.emulateMedia({reducedMotion: 'reduce'});
        const plotSel = '#controls button[data-mode="project"]';
        const restPlot = await styleOf(plotSel);
        const box = await page.locator(plotSel).boundingBox();
        await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
        await page.mouse.down();
        const activePlot = await styleOf(plotSel);
        await page.mouse.up();
        assert.notEqual(activePlot.bg, restPlot.bg, 'selected .seg button must brighten glow on pointer-down');
        assert.notEqual(activePlot.ts, restPlot.ts, 'selected .seg button text glow must brighten on pointer-down');
        assert.equal(activePlot.sh, 'none', 'selected .seg button must stay free of rectangular box-shadow');
        assert.equal(activePlot.tr, 'none', 'reduced motion must suppress scale transform');

        // Keyboard focus must keep buttons borderless with zero outline and zero box-shadow while showing radial glow.
        await page.keyboard.press('Tab');
        const focused = await page.evaluate(() => { const el = document.activeElement?.closest?.('button') || document.getElementById('b-demo'); const cs = getComputedStyle(el); return {outline: cs.outlineStyle, shadow: cs.boxShadow, border: cs.borderTopWidth, bg: cs.backgroundImage}; });
        assert.equal(focused.outline, 'none', 'keyboard-focused button must have no solid outline');
        assert.equal(focused.shadow, 'none', 'keyboard-focused button must have no box-shadow');
        assert.equal(focused.border, '0px', 'keyboard-focused button must stay borderless');
        assert.match(focused.bg, /radial-gradient/, 'keyboard-focused button must display feathered glow');
      }
      await page.close();
    }
  } finally {
    await browser?.close();
    if (server) { server.closeStreams(); server.closeAllConnections(); await new Promise(r => server.close(r)); }
    if (board) { board.closeAllConnections(); await new Promise(r => board.close(r)); }
    if (dir) await rm(dir, {recursive: true, force: true});
  }
});
