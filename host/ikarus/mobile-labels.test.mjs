import test from 'node:test';
import assert from 'node:assert/strict';
import {mkdtemp, rm, realpath} from 'node:fs/promises';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {chromium} from '../node_modules/@playwright/test/index.mjs';
import {viewer} from '../../fixtures/ikarus/viewer.mjs';
import {LiveState} from './live-state.mjs';
import {liveFixtures, waitSettled} from './mobile-labels.fixture.mjs';
import {publishSnapshot} from './snapshot.mjs';

async function inspectScene(page) {
  return page.evaluate(async () => {
    const E = window.__ikarus, {W, cam, R, THEME, placed} = E;
    // Count what the next picture of the page itself draws: the shapes of each plot, and the clouds of bots and workers.
    const drawn = new Map(), clouds = {bot: 0, worker: 0}, {project} = THEME.draw, cloudDraws = W.agents.map(a => [a, a.cloud.draw]), shown = E.drawnFrames, end = performance.now() + 10000;
    THEME.draw.project = (e, o) => { const [sp, seg, tri] = R.counts(); project(e, o); const after = R.counts(); drawn.set(o, {sp: after[0] - sp, seg: after[1] - seg, tri: after[2] - tri}); };
    for (const [a, draw] of cloudDraws) a.cloud.draw = function (...args) { if (a.vis > 0.5) clouds[a.bot && a.drawn ? 'bot' : 'worker']++; return draw.apply(this, args); };
    while (E.drawnFrames === shown && performance.now() < end) await new Promise(requestAnimationFrame);
    THEME.draw.project = project; for (const [a, draw] of cloudDraws) a.cloud.draw = draw;
    cam.update(innerWidth, innerHeight);
    const m = E.cs.m, inSafe = p => p && p.x >= m.l && p.x <= innerWidth - m.r && p.y >= m.t && p.y <= innerHeight - m.b;
    const labels = placed.filter(r => r[4]).map(([x, y, w, h, txt]) => ({x, y, w, h, txt}));
    const boxDist = (px, py, b) => Math.hypot(Math.max(b.x - px, 0, px - (b.x + b.w)), Math.max(b.y - py, 0, py - (b.y + b.h)));
    const overlaps = [];
    for (let i = 0; i < labels.length; i++) for (let j = i + 1; j < labels.length; j++) {
      const a = labels[i], b = labels[j];
      if (a.x < b.x + b.w && a.x + a.w > b.x && a.y < b.y + b.h && a.y + a.h > b.y) overlaps.push(`${a.txt}/${b.txt}`);
    }
    const plots = W.projects.filter(o => o.vis > 0.5).map(o => {
      const p = cam.project(o.x, o.y, o.z);
      const lbl = labels.find(l => l.txt === o.name.toUpperCase());
      let barCover = null;
      if (lbl && o.total > 0) {
        const d = o.r * 2.05, bp = cam.project(o.x - cam.up[0] * d, o.y - cam.up[1] * d, o.z - cam.up[2] * d);
        if (bp) {
          const bw = o.r * bp.s * 1.9, x = Math.min(bp.x + bw - lbl.x, lbl.x + lbl.w - bp.x + bw), y = Math.min(bp.y + 4 - lbl.y, lbl.y + lbl.h - bp.y + 4);
          if (x > 0 && y > 0) barCover = {x: Number(x.toFixed(1)), y: Number(y.toFixed(1))};
        }
      }
      return {
        name: o.name, total: o.total, inSafe: inSafe(p), barCover,
        drawn: drawn.get(o),
        labelDist: lbl && p ? Number(boxDist(p.x, p.y, lbl).toFixed(1)) : null,
      };
    });
    const hubs = Object.values(W.hubs).filter(o => o.vis > 0.5).map(o => {
      const p = cam.project(o.x, o.y, o.z);
      const lbl = labels.find(l => l.txt === o.name);
      return {name: o.name, inSafe: inSafe(p), labelDist: lbl && p ? Number(boxDist(p.x, p.y, lbl).toFixed(1)) : null};
    });
    const bots = W.agents.filter(a => a.bot && a.drawn).map(a => ({name: a.name, x: a.drawn.x, y: a.drawn.y, r: a.drawn.r}));
    let minBotGap = Infinity;
    for (let i = 0; i < bots.length; i++) for (let j = i + 1; j < bots.length; j++) {
      minBotGap = Math.min(minBotGap, Math.hypot(bots[i].x - bots[j].x, bots[i].y - bots[j].y) - bots[i].r - bots[j].r);
    }
    return {plots, hubs, botCount: bots.length, minBotGap: Number(minBotGap.toFixed(2)), overlaps, botCloudDraws: clouds.bot, workerCloudDraws: clouds.worker, hosts: W.machines.length};
  });
}

function assertStage(state, label, {expectedBots, expectedHosts, maxPlotDist = 42, maxBotsPlotDist = 54, maxHubDist = 56}) {
  assert.equal(state.hosts, expectedHosts, `${label}: host count`);
  assert.equal(state.botCount, expectedBots, `${label}: drawn bot count`);
  assert.ok(state.minBotGap >= 4.5, `${label}: phone bot avatars overlap or crowd (minGap=${state.minBotGap})`);
  assert.equal(state.botCloudDraws, 0, `${label}: 3D cloud must skip drawn bot avatars`);
  assert.ok(state.workerCloudDraws > 0, `${label}: active workers must still draw 3D clouds`);
  assert.deepEqual(state.overlaps, [], `${label}: labels overlap`);
  const names = new Set(state.plots.map(p => p.name));
  for (const required of ['planet unknown', 'clover', 'hollow', 'meadow', 'self', 'bots']) {
    assert.ok(names.has(required), `${label}: missing shown plot ${required}`);
  }
  for (const p of state.plots) {
    assert.ok(p.drawn?.sp >= 16 && p.drawn.seg >= 18, `${label}: plot ${p.name} (total=${p.total}) lacks visible orb geometry: ${JSON.stringify(p.drawn)}`);
    if (p.total === 0) assert.ok(p.drawn.seg === 18 && p.drawn.tri >= 36, `${label}: zero-total plot ${p.name} must draw muted crystal (18 edges, >=36 tri verts, 0 bar cells): ${JSON.stringify(p.drawn)}`);
    if (p.inSafe) {
      assert.notEqual(p.labelDist, null, `${label}: plot label ${p.name.toUpperCase()} dropped`);
      assert.equal(p.barCover, null, `${label}: plot title ${p.name.toUpperCase()} covers its ticket progress bar by ${p.barCover?.x} px across and ${p.barCover?.y} px down`);
      const limit = p.name === 'bots' ? maxBotsPlotDist : maxPlotDist;
      assert.ok(p.labelDist <= limit, `${label}: plot ${p.name} label drifted ${p.labelDist} px (> ${limit})`);
    }
  }
  const safeHubs = state.hubs.filter(h => h.inSafe);
  assert.ok(safeHubs.length >= 5, `${label}: expected visible hubs`);
  for (const h of safeHubs) {
    assert.notEqual(h.labelDist, null, `${label}: visible hub ${h.name} dropped its label: ${JSON.stringify(safeHubs)}`);
    assert.ok(h.labelDist <= maxHubDist, `${label}: hub ${h.name} label drifted ${h.labelDist} px (> ${maxHubDist})`);
  }
}

test('phone 393x852@3x keeps visible orbs, tight plot/hub labels, and separate 9-bot avatars across load, tilt/zoom Auto cycle, reload, and host leave/join', {timeout: 240000}, async () => {
  const dirBoth = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-labels-both-')));
  const dirOne = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-labels-one-')));
  const liveBoth = new LiveState({host: 'spruce', senders: ['mac'], labels: {mac: 'Mac', spruce: 'Spruce'}});
  const liveOne = new LiveState({host: 'mac', senders: [], labels: {mac: 'Mac'}});
  const config = {host: '', origin: '', colours: {bobbin: 5, arlo: 4, emery: 6, bark: 7, fern: 2, hazel: 3, oak: 0, kelp: 1}};
  let server;
  // A viewer has a fixed list of machines, so another list is another viewer on the same address, and the open page connects again by itself.
  const serve = async (directory, live) => {
    await server?.stop();
    server = await viewer(directory, live, config, config.origin ? Number(new URL(config.origin).port) : 0);
    await server.sync();
  };
  let browser;
  try {
    const snaps = liveFixtures(Date.now());
    await publishSnapshot(dirBoth, snaps.mac);
    await publishSnapshot(dirBoth, snaps.spruce);
    await publishSnapshot(dirOne, snaps.mac);
    await new Promise(r => setTimeout(r, 5));
    await serve(dirBoth, liveBoth);

    browser = await chromium.launch({headless: true});
    const ctx = await browser.newContext({viewport: {width: 393, height: 852}, deviceScaleFactor: 3, hasTouch: true, isMobile: true});
    const page = await ctx.newPage();
    page.setDefaultTimeout(60000);
    const pageErrors = [];
    page.on('pageerror', err => pageErrors.push(err.message));

    const waitReady = async (bots, hosts) => {
      // Hold the orbits at the moment when the zoomed-out view needs a hub's last label place. Without it the machine's speed picks the moment.
      await page.waitForFunction(() => window.__ikarus?.W);
      await page.evaluate(at => { const {W} = window.__ikarus; Object.defineProperty(W, 'epoch', {configurable: true, get: () => at - W.t, set() {}}); }, 1.8e9 + 22);
      await page.waitForFunction(({bots, hosts}) => {
        const E = window.__ikarus;
        return E && E.frames > 15 && E.W.machines.length === hosts &&
          E.W.agents.filter(a => a.bot && a.drawn && a.vis > 0.5).length === bots &&
          E.W.projects.filter(o => o.vis > 0.5).length >= 6 && E.cs.rest;
      }, {bots, hosts}, {timeout: 30000});
      await waitSettled(page, `${bots} bots on ${hosts} hosts`);
    };

    // Start the orbits at the same time on load and reload. Animation still uses performance.now().
    await page.clock.setFixedTime(new Date(1.8e12));
    // 1. First load
    await page.goto(config.origin + '/');
    await waitReady(9, 2);
    assertStage(await inspectScene(page), 'first load', {expectedBots: 9, expectedHosts: 2});

    // 2. Tilted and zoomed Auto cycle (tilt + zoom in -> verify, zoom out -> verify, then Auto returns)
    const pitch0 = await page.evaluate(() => window.__ikarus.cam.pitch);
    const dist0 = await page.evaluate(() => window.__ikarus.cam.dist);
    // A turn goes on for a moment after the mouse, and Auto takes the camera back 10 s after the last input. Both depend on the speed of the machine, so hold them.
    await page.evaluate(() => {
      let until = 0;
      const still = {configurable: true, get: () => 0, set() {}};
      Object.defineProperties(window.__ikarus.cs, {vy: still, vp: still, userUntil: {configurable: true, get: () => until, set(at) { until = at && at + 600; }}});
    });
    await page.mouse.move(196, 420);
    await page.mouse.down();
    await page.mouse.move(250, 310);
    await page.mouse.up();
    // A turn from the whole picture keeps it whole, so the camera steps back first. The wheel then leads to the same close view as before.
    await waitSettled(page, 'tilted');
    await page.mouse.wheel(0, -1115);
    await page.waitForFunction(() => /Auto.*\d+ s/.test(document.getElementById('b-auto').textContent));
    await waitSettled(page, 'tilted and zoomed in', {maxDist: dist0 * 0.9});
    const tilted = await page.evaluate(() => ({pitch: window.__ikarus.cam.pitch, dist: window.__ikarus.cam.dist}));
    assert.ok(Math.abs(tilted.pitch - pitch0) > 0.1 && tilted.dist < dist0 * 0.9, `expected tilted zoomed view: ${JSON.stringify({pitch0, dist0, tilted})}`);
    assertStage(await inspectScene(page), 'tilted and zoomed in', {expectedBots: 9, expectedHosts: 2, maxPlotDist: 56, maxBotsPlotDist: 62, maxHubDist: 66});

    await page.mouse.wheel(0, 650);
    await waitSettled(page, 'tilted and zoomed out', {minDist: tilted.dist});
    // The last place of hub "Web" is 65 px down and 36 px aside, 68.2 px in the font of CI.
    assertStage(await inspectScene(page), 'tilted and zoomed out', {expectedBots: 9, expectedHosts: 2, maxPlotDist: 56, maxBotsPlotDist: 60, maxHubDist: 69});

    // Let Auto resume and frame back to rest.
    await page.evaluate(() => { const {cs, now} = window.__ikarus; Object.defineProperty(cs, 'userUntil', {value: now + 0.05, writable: true}); });
    await page.waitForFunction(() => document.getElementById('b-auto').textContent.includes('on') && window.__ikarus.cs.rest, null, {timeout: 20000});
    await waitSettled(page, 'after Auto cycle');
    assertStage(await inspectScene(page), 'after Auto cycle', {expectedBots: 9, expectedHosts: 2});

    // 3. Reload
    await page.reload();
    await waitReady(9, 2);
    assertStage(await inspectScene(page), 'after reload', {expectedBots: 9, expectedHosts: 2});

    // 4. Host leaving (spruce leaves -> 1 host, 8 bots) and rejoining (spruce returns -> 2 hosts, 9 bots)
    await serve(dirOne, liveOne);
    await waitReady(8, 1);
    assertStage(await inspectScene(page), 'host left', {expectedBots: 8, expectedHosts: 1});

    await serve(dirBoth, liveBoth);
    await waitReady(9, 2);
    assertStage(await inspectScene(page), 'host rejoined', {expectedBots: 9, expectedHosts: 2});

    // The full fleet moves between Plot and Boss and stays visible.
    await page.waitForFunction(() => window.__ikarus.W.agents.every(a => a.faded || a.vis > 0.96), null, {timeout: 15000});
    await page.evaluate(() => {
      const E = window.__ikarus;
      window.__sw = {minVis: 1, routedFrames: 0, landmarkSlid: false};
      const orig = E.onDraw;
      E.onDraw = (...a) => {
        const sw = window.__sw;
        for (const o of [...E.W.projects, ...Object.values(E.W.hubs), E.W.core]) if (o.route) sw.landmarkSlid = true;
        for (const o of E.W.agents) {
          if (o.route) {
            sw.routedFrames++;
            if (!o.faded && o.vis < sw.minVis) sw.minVis = o.vis;
          }
        }
        return orig?.(...a);
      };
    });
    await page.locator('#controls button[data-mode="boss"]').click();
    await page.waitForFunction(() => window.__ikarus.W.mode === 'boss' && window.__ikarus.W.objs.every(o => !o.route) && window.__ikarus.cs.rest, null, {timeout: 20000});
    const bossStrip = await page.evaluate(() => {
      const E = window.__ikarus, leg = document.getElementById('legend');
      return {missing: E.W.projects.filter(p => p.vis > .5 && !E.placed.some(r => r[4] === p.name.toUpperCase())).map(p => p.name), rows: new Set([...leg.querySelectorAll(':scope > span')].map(s => Math.round(s.getBoundingClientRect().y))).size, overflowX: leg.scrollWidth > leg.clientWidth};
    });
    assert.deepEqual(bossStrip, {missing: [], rows: 2, overflowX: false}, `Boss floor labels and 4x2 phone legend must stay clean: ${JSON.stringify(bossStrip)}`);
    await page.locator('#controls button[data-mode="project"]').click();
    await page.waitForFunction(() => window.__ikarus.W.mode === 'project' && window.__ikarus.W.objs.every(o => !o.route) && window.__ikarus.cs.rest, null, {timeout: 20000});
    const sw = await page.evaluate(() => window.__sw);
    assert.equal(sw.landmarkSlid, true, 'the landmarks must move into formation');
    assert.ok(sw.routedFrames > 10, `expected visible travel for shared objects: ${JSON.stringify(sw)}`);
    assert.ok(sw.minVis > 0.95, `gliding agents must stay visible: ${JSON.stringify(sw)}`);
    await waitReady(9, 2);
    assertStage(await inspectScene(page), 'after mode switches', {expectedBots: 9, expectedHosts: 2});

    assert.deepEqual(pageErrors, [], 'no page errors across phone flows');
    await ctx.close();
  } finally {
    await browser?.close();
    await server?.stop();
    await rm(dirBoth, {recursive: true, force: true});
    await rm(dirOne, {recursive: true, force: true});
  }
});
