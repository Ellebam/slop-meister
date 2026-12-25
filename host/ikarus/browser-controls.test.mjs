import test from 'node:test';
import assert from 'node:assert/strict';
import {mkdtemp, rm, realpath} from 'node:fs/promises';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {chromium} from '../node_modules/@playwright/test/index.mjs';
import {viewer} from '../../fixtures/ikarus/viewer.mjs';
import {LiveState} from './live-state.mjs';
import {publishSnapshot, SNAPSHOT_VERSION} from './snapshot.mjs';
import {DEMO_TAG} from './demo.mjs';

function snapshot(host, now) {
  const id = host + ':term-fixture', t = new Date(now - 5000).toISOString();
  return {
    version: SNAPSHOT_VERSION, epoch: 'ctrl-epoch', sequence: 0, aliases: {},
    sessions: [{id, host, name: host + '-fixture', tool: 'Claude Code', role: 'worker', status: 'connected', plot: 'fixture', projectId: host + ':project:fixture'}],
    contexts: [{id: host + ':project:fixture', kind: 'project', name: 'fixture', parent: host, agents: [id]}],
    events: [{id: `${id}:e0`, sender: id, receiver: host, kind: 'command', status: 'completed', time: t, observedAt: t, program: 'git'}],
    host: {id: host, status: 'live', sampledAt: new Date(now).toISOString(), sources: {terminals: true, runs: true, inbox: host === 'spruce'}},
  };
}

test('touch and mouse gestures drive the camera, scene click opens a card, and Demo toggles invented mode without reading the feed', {timeout: 300000}, async () => {
  const directory = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-ctrl-'))), live = new LiveState({host: 'spruce', senders: ['mac'], labels: {mac: 'Mac'}}), config = {host: '', origin: ''};
  const server = await viewer(directory, live, config);
  let browser;
  try {
    browser = await chromium.launch({headless: true});
    for (const [layout, viewport] of [['desktop', {width: 1280, height: 800}], ['phone', {width: 390, height: 844}]]) {
      const now = Date.now(); for (const host of ['mac', 'spruce']) await publishSnapshot(directory, {...snapshot(host, now), epoch: 'ctrl-' + layout});
      await new Promise(resolve => setTimeout(resolve, 2)); await server.sync();
      const page = await browser.newPage({viewport, hasTouch: layout === 'phone'}), errors = [], requests = [];
      page.setDefaultTimeout(120000);
      page.on('pageerror', error => errors.push(error.message)); page.on('request', request => requests.push(request.url()));
      page.on('console', message => { if (message.type() === 'error') errors.push(message.text()); });
      await page.goto(config.origin + '/');
      await page.waitForFunction(() => window.__ikarus?.W?.agents?.length === 2 && window.__ikarus.frames > 3);
      await page.evaluate(() => { const {R} = window.__ikarus, {gl} = R; R.end = () => { gl.bindFramebuffer(gl.FRAMEBUFFER, null); gl.clear(gl.COLOR_BUFFER_BIT); }; });
      assert.equal(await page.getByRole('button', {name: 'Machine', exact: true}).count(), 0, 'the Machine view is gone');
      await page.locator('#b-home').click();
      await page.waitForFunction(() => window.__ikarus.W.machines.find(m => m.id === 'mac').vis > .5);
      const macAt = () => page.evaluate(() => { const E = window.__ikarus, m = E.W.machines.find(m => m.id === 'mac'); E.cs.auto = false; return E.cam.project(m.x, m.y, m.z); });
      let point = await macAt();
      for (let last = null; !last || Math.hypot(point.x - last.x, point.y - last.y) > .5; ) { last = point; await page.waitForTimeout(250); point = await macAt(); }
      const cdp = layout === 'phone' ? await page.context().newCDPSession(page) : null;
      const touch = (type, points) => cdp.send('Input.dispatchTouchEvent', {type, touchPoints: points.map(([x, y], id) => ({x, y, id}))});
      const swipe = async (from, to, steps = 10) => { await touch('touchStart', from);
        for (let i = 1; i <= steps; i++) await touch('touchMove', from.map(([x, y], k) => [x + (to[k][0] - x) * i / steps, y + (to[k][1] - y) * i / steps]));
        await touch('touchEnd', []); };
      if (cdp) { await touch('touchStart', [[point.x, point.y]]); await touch('touchEnd', []); } else await page.mouse.click(point.x, point.y);
      await page.waitForFunction(() => document.getElementById('card-title').textContent === 'Mac');
      assert.match(await page.locator('#card-body').innerText(), /Orca inbox\s+unavailable/);
      assert.match(await page.locator('#card-body').innerText(), /Orca terminals\s+available/);
      await page.locator('#card-close').click();
      await page.waitForFunction(() => { const {cam, cs} = window.__ikarus; return Math.abs(cam.ox - (cs.m.l - cs.m.r) / cam.w) < 1e-3 && Math.abs(cam.oy - (cs.m.b - cs.m.t) / cam.h) < 1e-3; });
      const camera = () => page.evaluate(() => { const {cam, cs} = window.__ikarus; cs.auto = cs.home = false; cs.vy = cs.vp = 0;
        return {target: [cam.tx, cam.ty, cam.tz], dist: cam.dist, yaw: cam.yaw, pitch: cam.pitch}; });
      const moved = (a, b) => Math.hypot(...a.target.map((v, i) => v - b.target[i])), near = (a, b, label) => assert.ok(Math.abs(a - b) < 1e-3, `${label} ${a} ${b}`);
      // Where the heart stands in the window, and whether every thing is in the picture. The camera first comes to rest.
      const rest = () => page.waitForFunction(() => { const {cam} = window.__ikarus, now = [cam.dist, cam.yaw, cam.pitch, cam.tx, cam.ty, cam.tz].map(v => v.toFixed(4)).join(), same = window.lastCam === now; window.lastCam = now; return same; }, null, {polling: 150});
      const heart = () => page.evaluate(() => { const {cam, W} = window.__ikarus; cam.update(cam.w, cam.h); const p = cam.project(W.core.x, W.core.y, W.core.z); return [p.x, p.y]; }), still = (a, b, label) => assert.ok(Math.hypot(a[0] - b[0], a[1] - b[1]) < 1, `${label} ${a} ${b}`);
      const outside = () => page.evaluate(() => { const {cam, W} = window.__ikarus; return W.objs.filter(o => o.vis > .5).filter(o => { const p = cam.project(o.x, o.y, o.z); return !p || p.x < 0 || p.y < 0 || p.x > innerWidth || p.y > innerHeight; }).map(o => o.id); });
      if (cdp) {
        const x = viewport.width / 2, y = viewport.height / 2;
        const ground = at => page.evaluate(at => { const {cam} = window.__ikarus; cam.update(cam.w, cam.h); at ??= [cam.tx, cam.ty, cam.tz]; const o = cam.project(...at), e = cam.project(at[0] + 10, at[1], at[2]);
          return {at, o, span: Math.hypot(e.x - o.x, e.y - o.y)}; }, at);
        let h0 = await heart(), before = await camera(); await swipe([[x, y]], [[x + 60, y + 40]]); let after = await camera();
        assert.ok(before.yaw - after.yaw > .1, `one finger to the right turns like a mouse drag ${before.yaw} ${after.yaw}`); assert.ok(after.pitch > before.pitch, 'one finger down tilts like a mouse drag');
        await rest(); still(await heart(), h0, 'one finger does not move the heart'); assert.deepEqual(await outside(), [], 'a turn of the whole picture keeps it whole');
        await page.evaluate(() => { const E = window.__ikarus; E.cs.whole = false; E.cam.dist = 120; }); h0 = await heart(); before = await camera(); await swipe([[x, y]], [[x - 60, y - 40]]); after = await camera(); near(after.dist, before.dist, 'one finger keeps a chosen zoom'); still(await heart(), h0, 'one finger does not move the heart of a closer view');
        await page.evaluate(() => { window.__ikarus.cam.pitch = 1.5; }); before = await camera(); let g0 = await ground(); await swipe([[x, y - 30], [x, y + 30]], [[x, y - 90], [x, y + 90]]); after = await camera(); let g1 = await ground(g0.at);
        assert.ok(after.dist < before.dist, 'a pinch zooms in'); assert.ok(g1.span > g0.span * 2, `spread fingers enlarge the picture ${g0.span} ${g1.span}`);
        near(after.pitch, before.pitch, 'a pinch keeps the tilt'); near(after.yaw, before.yaw, 'a pinch keeps the turn'); assert.ok(Math.hypot(g1.o.x - g0.o.x, g1.o.y - g0.o.y) < 3, `a centred pinch keeps the pivot in place`);
        before = await camera(); g0 = await ground(); await swipe([[x - 30, y], [x + 30, y]], [[x - 90, y], [x + 90, y]], 2); g1 = await ground(g0.at); after = await camera();
        assert.ok(Math.hypot(g1.o.x - g0.o.x, g1.o.y - g0.o.y) < 1, 'a fast centred pinch keeps the pivot'); assert.ok(after.dist < before.dist, 'a fast pinch zooms in');
        before = await camera(); await swipe([[x - 50, y], [x + 50, y]], [[x, y - 50], [x, y + 50]]); after = await camera(); near(after.yaw, before.yaw, 'a twist does not turn');
        await page.evaluate(() => { window.__ikarus.cam.dist = 120; }); before = await camera(); await swipe([[x - 40, y], [x + 40, y]], [[x + 10, y + 30], [x + 90, y + 30]]); after = await camera();
        near(after.dist, before.dist, 'two fingers keep a middle zoom'); near(after.yaw, before.yaw, 'two fingers at a middle zoom do not turn'); assert.ok(moved(before, after) > 1, 'two fingers at a middle zoom move');
        await page.evaluate(() => { const E = window.__ikarus; E.cam.dist = E.zoomMax(); }); await swipe([[x - 40, y], [x + 40, y]], [[x - 41, y], [x + 41, y]]); h0 = await heart(); await swipe([[x - 40, y], [x + 40, y]], [[x + 10, y + 30], [x + 90, y + 30]]); assert.ok(Math.hypot(...(await heart()).map((v, i) => v - h0[i])) < 2, 'two fingers leave the heart of the whole picture in its place');
        await page.evaluate(() => { window.__ikarus.cam.dist = 60; }); before = await camera(); g0 = await ground(); await swipe([[x - 40, y], [x + 40, y]], [[x + 10, y + 30], [x + 90, y + 30]]); after = await camera(); g1 = await ground(g0.at);
        const fx = (g1.o.x - g0.o.x) / 50, fy = (g1.o.y - g0.o.y) / 30; assert.ok(fx > .9 && fx < 1.05 && fy > .9 && fy < 1.05, `two fingers move the picture with them ${fx} ${fy}`);
        near(after.yaw, before.yaw, 'two fingers do not turn'); near(after.pitch, before.pitch, 'two fingers do not tilt'); near(after.dist, before.dist, 'two fingers keep the zoom');
      } else {
        const [ex, ey] = await page.evaluate((([x0, y0, dx, dy]) => { const E = window.__ikarus, m = E.cs.m, free = (x, y) => !E.pick(x, y) && !E.ringAt(x, y, 24) && E.W.objs.every(o => { const p = o.tvis > .3 && E.cam.project(o.x, o.y, o.z); return !p || Math.hypot(p.x - x, p.y - y) > 44; });
      for (let r = 0; r < 700; r += 8) for (let a = 0; a < 6.28; a += .2) { const x = Math.round(x0 + r * Math.cos(a)), y = Math.round(y0 + r * Math.sin(a)); if (x > 14 && x + dx < innerWidth - 14 && y > m.t && y + dy < innerHeight - m.b && document.elementFromPoint(x, y)?.id === 'ov' && free(x, y)) return [x, y]; } throw new Error('no empty place'); }), [640, 400, 60, 0]), h0 = await heart();
        let before = await camera(); await page.mouse.move(ex, ey); await page.mouse.down(); await page.mouse.move(ex + 60, ey, {steps: 5}); await page.mouse.up();
        let after = await camera(); assert.ok(Math.abs(after.yaw - before.yaw) > .1, 'a mouse drag turns'); await rest(); still(await heart(), h0, 'a mouse drag does not move the heart'); after = await camera();
        before = after; await page.locator('#ov').focus(); await page.keyboard.press('ArrowLeft'); after = await camera(); near(after.yaw, before.yaw - .12, 'a key turns');
      }
      // Demo toggle lives in #brand and marks invented mode without calling /api/.
      const edge = await page.locator('#brand #b-demo').boundingBox(), mark = requests.length;
      assert.ok(edge && edge.x >= 0 && edge.x + edge.width <= viewport.width && edge.y + edge.height <= viewport.height);
      await Promise.all([page.waitForURL(config.origin + '/?demo'), page.locator('#b-demo').click()]);
      await page.waitForFunction(tag => window.__ikarus?.frames > 0 && document.getElementById('tag').textContent === tag, DEMO_TAG);
      assert.deepEqual([await page.locator('#world').innerText(), await page.locator('#b-demo').getAttribute('aria-pressed'), await page.evaluate(() => document.body.classList.contains('demo'))], ['Demo', 'true', true]);
      assert.deepEqual(requests.slice(mark).filter(url => url.includes('/api/')), []);
      await Promise.all([page.waitForURL(config.origin + '/'), page.locator('#b-demo').click()]);
      await page.waitForFunction(() => window.__ikarus?.W.stats.events > 0 && document.getElementById('world')?.textContent === 'Live');
      assert.deepEqual([await page.locator('#world').innerText(), await page.locator('#b-demo').getAttribute('aria-pressed'), await page.evaluate(() => document.body.classList.contains('demo'))], ['Live', 'false', false]);
      assert.deepEqual(requests.filter(url => !url.startsWith(config.origin + '/')), []); assert.deepEqual(errors, []);
      await page.close();
    }
  } finally {
    if (browser) await browser.close(); await server.stop(); await rm(directory, {recursive: true});
  }
});
