// The heart stays the centre on the real page: after a change of the group and after a visit to one planet, with Auto off and right after a move by hand. The camera itself is in throw.test.mjs.
import test from 'node:test';
import assert from 'node:assert/strict';
import {cameraStill, clearSoftware3d, launchBrowser, startIkarus} from './decisions-board.fixture.mjs';

test('Planet shows the heart in its place after Boss and after a card, with Auto off and right after a zoom', {timeout: 240000}, async () => {
  const browser = await launchBrowser(), ikarus = await startIkarus({browser});
  try {
    for (const [width, height] of [[390, 844], [1440, 900]]) {
      const context = await browser.newContext({viewport: {width, height}}), page = await context.newPage(), errors = []; page.setDefaultTimeout(60000); page.on('pageerror', error => errors.push(error.message));
      await page.goto(ikarus.origin + '/?demo'); await clearSoftware3d(page); await page.waitForFunction(() => window.__ikarus.cs.rest);
      const see = () => page.evaluate(() => { const {W, cam} = window.__ikarus; cam.update(cam.w, cam.h); const p = cam.project(W.core.x, W.core.y, W.core.z); return {heart: p ? [p.x, p.y] : [1e4, 1e4], yaw: cam.yaw, dist: cam.dist}; });
      const mode = async name => { await page.locator(`#controls button[data-mode="${name}"]`).click(); await page.waitForFunction(m => window.__ikarus.W.mode === m && window.__ikarus.W.objs.every(o => !o.route), name); };
      const auto = on => page.evaluate(on => { window.__ikarus.cs.auto = on; }, on), out = async () => { await page.mouse.move(width / 2, height / 2); await page.mouse.wheel(0, 3000); };
      const turn = () => page.evaluate(() => { const {cs} = window.__ikarus; cs.manual = true; cs.vy = 4; window.__ikarus.markDirty(); });
      const start = (await see()).heart, near = async name => { await cameraStill(page); const now = await see(), off = Math.hypot(now.heart[0] - start[0], now.heart[1] - start[1]); assert.ok(off < 3, `${name} at ${width}: the heart stands ${off.toFixed(0)} px beside its place`); return now; };
      await mode('boss'); await cameraStill(page); await out(); await mode('project'); await near('Boss, all the way out, at once Planet');
      await auto(false); await mode('boss'); await cameraStill(page); await mode('project'); await near('Auto off, Boss, Planet');
      await mode('boss'); await cameraStill(page); await turn(); await cameraStill(page); await out(); await cameraStill(page); const {yaw} = await see(); assert.ok(Math.abs(yaw) > .5); await mode('project'); assert.ok(Math.abs((await near('Auto off, Boss, turned, zoomed out, Planet')).yaw - yaw) < .01, 'the angle changes');
      await page.evaluate(() => { const E = window.__ikarus; E.select(E.W.projects[0]); }); await cameraStill(page); await turn(); await cameraStill(page); await page.locator('#card-close').click(); await near('Auto off, a card, turned, closed');
      assert.deepEqual(errors, []); await context.close();
    }
  } finally { await browser.close(); await ikarus.stop(); }
});

test('zooming out with the wheel or a key leaves the heart where it is, also after a turn, after a zoom in and when a panel closes', {timeout: 240000}, async () => {
  const browser = await launchBrowser(), ikarus = await startIkarus({browser});
  try {
    for (const [width, height] of [[390, 844], [1440, 900]]) {
      const context = await browser.newContext({viewport: {width, height}}), page = await context.newPage(), errors = []; page.setDefaultTimeout(60000); page.on('pageerror', error => errors.push(error.message));
      await page.goto(ikarus.origin + '/?demo'); await clearSoftware3d(page); await page.waitForFunction(() => window.__ikarus.cs.rest); await page.evaluate(() => { window.__ikarus.cs.auto = false; });
      const see = () => page.evaluate(() => { const {W, cam} = window.__ikarus; cam.update(cam.w, cam.h); const p = cam.project(W.core.x, W.core.y, W.core.z); return {heart: p ? [p.x, p.y] : [1e4, 1e4], dist: cam.dist}; });
      const start = (await see()).heart, near = async name => { const now = await see(), off = Math.hypot(now.heart[0] - start[0], now.heart[1] - start[1]); assert.ok(off < 1, `${name} at ${width}: the heart stands ${off.toFixed(1)} px beside its place`); return now.dist; };
      const wheel = async delta => { const {dist} = await see(); await page.mouse.move(width / 2, height / 2); await page.mouse.wheel(0, delta); await page.waitForFunction(d => window.__ikarus.cam.dist !== d, dist); }, home = async () => { await page.locator('#b-home').click(); await cameraStill(page); };
      await near('at the start'); await wheel(100); await near('one step of the wheel'); await wheel(2000); await cameraStill(page); await near('all the way out');
      await home(); await page.evaluate(() => { const {cs} = window.__ikarus; cs.manual = true; cs.vy = 9; window.__ikarus.markDirty(); }); await cameraStill(page); await wheel(200); await near('turned, out'); await wheel(2000); await cameraStill(page); await near('turned, all the way out');
      await home(); await wheel(-900); await cameraStill(page); await wheel(900); await cameraStill(page); await near('in and out');
      await home(); await page.locator('#ov').focus(); const before = (await see()).dist; await page.keyboard.press('-'); await page.waitForFunction(d => window.__ikarus.cam.dist > d, before); await near('the minus key');
      await home(); await page.locator('#b-board').click(); await cameraStill(page); if (width > 720) { await page.mouse.move(width * .7, height / 2); await page.mouse.wheel(0, 200); } await cameraStill(page); await page.locator('#board-close').click(); await cameraStill(page); await near('a panel closed');
      assert.deepEqual(errors, []); await context.close();
    }
  } finally { await browser.close(); await ikarus.stop(); }
});
