import test from 'node:test';
import assert from 'node:assert/strict';
import {mkdtemp, rm, realpath} from 'node:fs/promises';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {chromium} from '../node_modules/@playwright/test/index.mjs';
import {createServer} from './server.mjs';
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
  const server = createServer(() => live.value(), config);
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  config.host = `127.0.0.1:${server.address().port}`; config.origin = `http://${config.host}`;
  let browser;
  try {
    browser = await chromium.launch({headless: true});
    for (const [layout, viewport] of [['desktop', {width: 1280, height: 800}], ['phone', {width: 390, height: 844}]]) {
      const now = Date.now(); for (const host of ['mac', 'spruce']) await publishSnapshot(directory, {...snapshot(host, now), epoch: 'ctrl-' + layout});
      await new Promise(resolve => setTimeout(resolve, 2)); await live.read(directory); server.broadcast();
      const page = await browser.newPage({viewport, hasTouch: layout === 'phone'}), errors = [], requests = [];
      page.setDefaultTimeout(120000);
      page.on('pageerror', error => errors.push(error.message)); page.on('request', request => requests.push(request.url()));
      page.on('console', message => { if (message.type() === 'error') errors.push(message.text()); });
      await page.goto(config.origin + '/');
      await page.waitForFunction(() => window.__ikarus?.W?.agents?.length === 2 && window.__ikarus.frames > 3);
      await page.evaluate(() => { const {R} = window.__ikarus, {gl} = R; R.end = () => { gl.bindFramebuffer(gl.FRAMEBUFFER, null); gl.clear(gl.COLOR_BUFFER_BIT); }; });
      await page.getByRole('button', {name: 'Machine', exact: true}).click();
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
      const camera = () => page.evaluate(() => { const {cam, cs} = window.__ikarus; cs.auto = cs.home = false; cs.vy = cs.vp = 0;
        return {target: [cam.tx, cam.ty, cam.tz], dist: cam.dist, yaw: cam.yaw, pitch: cam.pitch}; });
      const moved = (a, b) => Math.hypot(...a.target.map((v, i) => v - b.target[i])), near = (a, b, label) => assert.ok(Math.abs(a - b) < 1e-3, `${label} ${a} ${b}`);
      if (cdp) {
        const x = viewport.width / 2, y = viewport.height / 2;
        const ground = at => page.evaluate(at => { const {cam} = window.__ikarus; cam.update(cam.w, cam.h); at ??= [cam.tx, cam.ty, cam.tz]; const o = cam.project(...at), e = cam.project(at[0] + 10, at[1], at[2]);
          return {at, o, span: Math.hypot(e.x - o.x, e.y - o.y)}; }, at);
        let before = await camera(); await swipe([[x, y]], [[x + 60, y + 40]]); let after = await camera();
        assert.ok(before.yaw - after.yaw > .1, `one finger to the right turns like a mouse drag ${before.yaw} ${after.yaw}`); assert.ok(after.pitch > before.pitch, 'one finger down tilts like a mouse drag');
        assert.equal(moved(before, after), 0, 'one finger does not move'); near(after.dist, before.dist, 'one finger keeps the zoom');
        await page.evaluate(() => { window.__ikarus.cam.pitch = 1.5; }); before = await camera(); let g0 = await ground(); await swipe([[x, y - 30], [x, y + 30]], [[x, y - 90], [x, y + 90]]); after = await camera(); let g1 = await ground(g0.at);
        assert.ok(after.dist < before.dist, 'a pinch zooms in'); assert.ok(g1.span > g0.span * 2, `spread fingers enlarge the picture ${g0.span} ${g1.span}`);
        near(after.pitch, before.pitch, 'a pinch keeps the tilt'); near(after.yaw, before.yaw, 'a pinch keeps the turn'); assert.ok(Math.hypot(g1.o.x - g0.o.x, g1.o.y - g0.o.y) < 3, `a centred pinch keeps the pivot in place`);
        before = await camera(); g0 = await ground(); await swipe([[x - 30, y], [x + 30, y]], [[x - 90, y], [x + 90, y]], 2); g1 = await ground(g0.at); after = await camera();
        assert.ok(Math.hypot(g1.o.x - g0.o.x, g1.o.y - g0.o.y) < 1, 'a fast centred pinch keeps the pivot'); assert.ok(after.dist < before.dist, 'a fast pinch zooms in');
        before = await camera(); await swipe([[x - 50, y], [x + 50, y]], [[x, y - 50], [x, y + 50]]); after = await camera(); near(after.yaw, before.yaw, 'a twist does not turn');
        await page.evaluate(() => { window.__ikarus.cam.dist = 120; }); before = await camera(); await swipe([[x - 40, y], [x + 40, y]], [[x + 10, y + 30], [x + 90, y + 30]]); after = await camera();
        near(after.dist, before.dist, 'two fingers keep a middle zoom'); near(after.yaw, before.yaw, 'two fingers at a middle zoom do not turn'); assert.ok(moved(before, after) > 1, 'two fingers at a middle zoom move');
        await page.evaluate(() => { const E = window.__ikarus; E.cam.dist = E.zoomMax(); }); before = await camera(); g0 = await ground(); await swipe([[x - 40, y], [x + 40, y]], [[x + 10, y + 30], [x + 90, y + 30]]); after = await camera(); g1 = await ground(g0.at);
        const fx = (g1.o.x - g0.o.x) / 50, fy = (g1.o.y - g0.o.y) / 30; assert.ok(fx > .9 && fx < 1.05 && fy > .9 && fy < 1.05, `two fingers move the picture with them ${fx} ${fy}`);
        near(after.yaw, before.yaw, 'two fingers do not turn'); near(after.pitch, before.pitch, 'two fingers do not tilt'); near(after.dist, before.dist, 'two fingers keep the zoom');
      } else {
        let before = await camera(); await page.mouse.move(640, 400); await page.mouse.down(); await page.mouse.move(700, 400, {steps: 5}); await page.mouse.up();
        let after = await camera(); assert.ok(Math.abs(after.yaw - before.yaw) > .1, 'a mouse drag turns'); assert.equal(moved(before, after), 0, 'a mouse drag does not move');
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
    if (browser) await browser.close(); server.closeStreams(); server.closeAllConnections();
    await new Promise(resolve => server.close(resolve)); await rm(directory, {recursive: true});
  }
});
