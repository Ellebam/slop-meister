import test from 'node:test';
import assert from 'node:assert/strict';
import {standInBoard, startIkarus, launchBrowser, question, clearSoftware3d, cameraStill} from './decisions-board.fixture.mjs';

const FLEET = [
  {id: 'mac:bot:Bobbin', host: 'mac', name: 'Bobbin', tool: 'Claude Code', role: 'dispatcher', status: 'connected', plot: 'bots', turn: 'open'},
  {id: 'mac:bot:Arlo', host: 'mac', name: 'Arlo', tool: 'Claude Code', role: 'bot', status: 'connected', plot: 'bots', turn: 'open', manager: 'Bobbin', managerHost: 'mac'},
  {id: 'mac:term-w1', host: 'mac', name: 'w1', tool: 'Claude Code', role: 'worker', status: 'connected', plot: 'hollow', turn: 'asks', manager: 'Arlo', managerHost: 'mac'},
  {id: 'mac:term-w2', host: 'mac', name: 'w2', tool: 'Claude Code', role: 'worker', status: 'connected', plot: 'hazel', turn: 'open', manager: 'Arlo', managerHost: 'mac'},
  {id: 'mac:term-w3', host: 'mac', name: 'w3', tool: 'Claude Code', role: 'worker', status: 'connected', plot: 'oak', turn: 'open', manager: 'Bobbin', managerHost: 'mac'},
];

test('closing Decisions and other panels removes only the panel shift across all close paths, preserves manual view, and leaves no drift on desktop and phone', {timeout: 240000}, async () => {
  const ikarus = await startIkarus({host: 'mac', aliases: {'mac:run:run_000007': 'mac:term-w1'}, sessions: FLEET});
  const board = await standInBoard([
    question(7, {title: 'No scene agent?', run: 'run_missing', environment: 'mac', options: ['Yes', 'No']}),
    question(8, {title: 'Focused agent Q', run: 'run_000007', environment: 'mac', options: ['Yes', 'No']}),
  ], [ikarus.origin]);
  ikarus.config.board = board.origin; await ikarus.restart();
  let browser;
  try {
    const read = page => page.evaluate(() => {
      const E = window.__ikarus, {W, cam, cs} = E;
      cam.update(cam.w, cam.h);
      const core = cam.project(W.core.x, W.core.y, W.core.z);
      return {
        coreX: core.x, coreY: core.y, ox: cam.ox ?? 0, oy: cam.oy ?? 0,
        yaw: cam.yaw, pitch: cam.pitch, dist: cam.dist, tx: cam.tx, ty: cam.ty, tz: cam.tz,
        userLeft: cs.userUntil - E.now,
      };
    });
    const frames = async (page, n) => { const from = await page.evaluate(() => window.__ikarus.frames); await page.waitForFunction(at => window.__ikarus.frames >= at, from + n); };
    // Auto takes the camera back ten seconds after the last input. A busy computer can need longer for a check, so an input holds the camera from here on.
    const holdManual = page => page.evaluate(() => { const {cs} = window.__ikarus; let until = cs.userUntil;
      Object.defineProperty(cs, 'userUntil', {configurable: true, get: () => until, set(at) { until = at > window.__ikarus.now ? at + 600 : at; }}); });
    const openLive = async viewport => {
      const ctx = await browser.newContext({viewport, hasTouch: viewport.width < 720});
      const p = await ctx.newPage(); p.setDefaultTimeout(60000);
      p.on('pageerror', err => ikarus.errors.push(err.message));
      p.on('console', msg => { if (msg.type() === 'error') ikarus.errors.push(msg.text()); });
      await p.goto(ikarus.origin + '/');
      await clearSoftware3d(p);
      return {ctx, page: p};
    };
    browser = await launchBrowser();

    // 1. Wide desktop (1920x900, normal motion): every close path smoothly returns galaxy to center without pausing Auto.
    const desk = await openLive({width: 1920, height: 900}), {page} = desk;
    await page.waitForFunction(() => window.__ikarus?.cs?.rest === true && !document.getElementById('g-dz').hidden);
    const baseline = await read(page);
    for (const how of ['outside', 'close', 'chip', 'escape']) {
      await page.locator('#g-dz').click();
      await page.locator('#dz').waitFor();
      await cameraStill(page);
      const opened = await read(page);
      assert.ok(opened.coreX > baseline.coreX + 250, `${how}: opening Decisions must shift galaxy right (${baseline.coreX} -> ${opened.coreX})`);
      if (how === 'outside') {
        const box = await page.locator('#dz').boundingBox();
        await page.mouse.click(Math.round(box.x + box.width + (1920 - box.x - box.width) / 2), 450);
      } else if (how === 'close') await page.locator('#dz-close').click();
      else if (how === 'chip') await page.locator('#g-dz').click();
      else await page.keyboard.press('Escape');
      await page.waitForFunction(() => document.getElementById('dz').hidden);
      await cameraStill(page);
      const closed = await read(page);
      assert.ok(Math.abs(closed.coreX - baseline.coreX) < 15, `${how}: closing Decisions must recenter galaxy (${baseline.coreX} vs ${closed.coreX})`);
      assert.ok(closed.userLeft <= 0, `${how}: dismissing Decisions must not pause Auto (${closed.userLeft})`);
    }

    // 2. Owner turns, zooms out past full-screen zoomMax, and pans while Decisions is open (1440x900): closing keeps turn/zoom/pan and removes only panel shift.
    await page.setViewportSize({width: 1440, height: 900});
    await cameraStill(page);
    await page.locator('#g-dz').click();
    await page.locator('#dz').waitFor();
    await page.waitForFunction(() => window.__ikarus?.cs?.rest === true);
    await cameraStill(page);
    const dzBox = await page.locator('#dz').boundingBox();
    const rx = Math.round(dzBox.x + dzBox.width + (1440 - dzBox.x - dzBox.width) / 2);
    await page.locator('#b-auto').click();
    await page.mouse.move(rx, 450); await page.mouse.down(); await page.mouse.move(rx + 90, 500, {steps: 5}); await page.mouse.up();
    await page.mouse.move(rx, 450); await page.mouse.wheel(0, 200);
    await page.keyboard.down('Shift');
    await page.mouse.move(rx, 450); await page.mouse.down(); await page.mouse.move(rx + 60, 420, {steps: 5}); await page.mouse.up();
    await page.keyboard.up('Shift');
    await cameraStill(page);
    const manualOpen = await read(page);
    await page.mouse.click(rx, 450);
    await page.waitForFunction(() => document.getElementById('dz').hidden);
    await cameraStill(page);
    const manualClosed = await read(page);
    assert.ok(Math.abs(manualClosed.yaw - manualOpen.yaw) < 0.02, `yaw changed on close: ${manualOpen.yaw} -> ${manualClosed.yaw}`);
    assert.ok(Math.abs(manualClosed.pitch - manualOpen.pitch) < 0.02, `pitch changed on close: ${manualOpen.pitch} -> ${manualClosed.pitch}`);
    assert.ok(Math.abs(manualClosed.dist - manualOpen.dist) < 1, `zoom-out dist changed on close: ${manualOpen.dist} -> ${manualClosed.dist}`);
    assert.ok(Math.hypot(manualClosed.tx - manualOpen.tx, manualClosed.ty - manualOpen.ty, manualClosed.tz - manualOpen.tz) < 1, 'pan target changed on close');
    assert.ok(manualOpen.coreX - manualClosed.coreX > 250, `panel shift was not removed on close: ${manualOpen.coreX} -> ${manualClosed.coreX}`);
    assert.ok(Math.abs(manualClosed.ox) < 1e-3, `leftover horizontal shift after close: ${manualClosed.ox}`);
    // Horizontal wheel (deltaY = 0) after close keeps preserved zoom-out distance.
    await page.mouse.move(720, 450); await page.mouse.wheel(60, 0);
    await cameraStill(page);
    assert.ok(Math.abs((await read(page)).dist - manualClosed.dist) < 1, 'horizontal wheel must keep preserved zoom-out distance');

    // 3. Repeated open/close, resize while open, and Full view leave zero leftover shift.
    await page.locator('#b-home').click();
    await cameraStill(page);
    const home1440 = await read(page);
    for (let i = 0; i < 5; i++) {
      await page.locator('#g-dz').click();
      await frames(page, 2);
      await page.locator('#dz-close').click();
      await frames(page, 2);
    }
    await cameraStill(page);
    const afterCycles = await read(page);
    assert.ok(Math.abs(afterCycles.ox) < 1e-3 && Math.abs(afterCycles.coreX - home1440.coreX) < 5, `drift after repeated cycles: ${afterCycles.ox}`);

    await page.locator('#g-dz').click();
    await cameraStill(page);
    await page.setViewportSize({width: 1920, height: 900});
    await cameraStill(page);
    await page.locator('#dz-close').click();
    await cameraStill(page);
    const afterResize = await read(page);
    assert.ok(Math.abs(afterResize.ox) < 1e-3 && Math.abs(afterResize.coreX - 960) < 30, `drift after resize while open: ox=${afterResize.ox} coreX=${afterResize.coreX}`);

    await page.setViewportSize({width: 1440, height: 900});
    await cameraStill(page);
    await page.locator('#g-dz').click();
    await cameraStill(page);
    await page.locator('#dz-full').click();
    await cameraStill(page);
    assert.ok(Math.abs((await read(page)).ox) < 1e-3, 'Full view must have zero horizontal panel shift');
    await page.locator('#dz-close').click();
    await cameraStill(page);
    assert.ok(Math.abs((await read(page)).ox) < 1e-3, 'closing from Full view must leave zero shift');
    await page.locator('#g-dz').click();
    await page.locator('#dz-full').click();
    await page.locator('#dz-close').click();
    await cameraStill(page);
    assert.ok(Math.abs((await read(page)).ox) < 1e-3, 'exiting Full and closing must leave zero shift');

    // 4. Other panels on desktop (#board and #card) with Auto off, plus focused-agent manual view under Auto ON.
    const beforeBoard = await read(page);
    await page.locator('#b-board').click();
    await cameraStill(page);
    assert.ok((await read(page)).coreX > beforeBoard.coreX + 100, 'Agents panel must shift galaxy right');
    await page.locator('#board-close').click();
    await cameraStill(page);
    const closedBoard = await read(page);
    assert.ok(Math.abs(closedBoard.ox) < 1e-3 && Math.abs(closedBoard.coreX - beforeBoard.coreX) < 5, 'closing Agents must recenter');

    await page.evaluate(() => window.__ikarus.select(window.__ikarus.W.agents.find(a => a.name === 'w2')));
    await page.locator('#card').waitFor();
    await cameraStill(page);
    assert.ok((await read(page)).ox < -0.1, 'Card on desktop must shift galaxy left');
    await page.mouse.move(500, 450); await page.mouse.down(); await page.mouse.move(580, 490, {steps: 5}); await page.mouse.up();
    await page.mouse.wheel(0, -150);
    await cameraStill(page);
    const cardManual = await read(page);
    await page.locator('#card-close').click();
    await cameraStill(page);
    const cardClosed = await read(page);
    assert.ok(Math.abs(cardClosed.ox) < 1e-3, `closing Card must remove horizontal shift (ox=${cardClosed.ox})`);
    assert.ok(Math.abs(cardClosed.yaw - cardManual.yaw) < 0.02 && Math.abs(cardClosed.dist - cardManual.dist) < 1, 'closing Card must preserve manual turn/zoom');

    await page.locator('#b-auto').click();
    await page.locator('#b-home').click();
    await cameraStill(page);
    await page.locator('#g-dz').click();
    await page.locator('#dz').waitFor();
    await page.locator('#dz [data-nav="1"]').click();
    await page.waitForFunction(() => window.__ikarus.W.sel?.name === 'w1');
    await cameraStill(page);
    await page.mouse.move(rx, 450); await page.mouse.down(); await page.mouse.move(rx + 80, 490, {steps: 5}); await page.mouse.up();
    await page.mouse.wheel(0, -160);
    await cameraStill(page);
    await page.evaluate(() => { window.__ikarus.cs.userUntil = window.__ikarus.now - 2; });
    await holdManual(page);
    const focusedManual = await read(page);
    await page.mouse.click(rx, 450);
    await page.waitForFunction(() => document.getElementById('dz').hidden);
    await cameraStill(page);
    const focusedClosed = await read(page);
    assert.ok(Math.abs(focusedClosed.ox) < 1e-3, `focused-agent close must clear shift (ox=${focusedClosed.ox})`);
    assert.ok(Math.abs(focusedClosed.yaw - focusedManual.yaw) < 0.02 && Math.abs(focusedClosed.dist - focusedManual.dist) < 1, 'focused-agent close must keep manual turn/zoom under Auto ON');
    await desk.ctx.close();

    // 5. Phone viewport (390x844): #dz and #board shift vertically when open, preserve manual turn/dist on close, and recenter cleanly.
    const mob = await openLive({width: 390, height: 844}), phone = mob.page;
    await phone.waitForFunction(() => window.__ikarus?.cs?.rest === true && !document.getElementById('g-dz').hidden);
    const phoneBase = await read(phone);
    await holdManual(phone);
    await phone.locator('#g-dz').click();
    await phone.locator('#dz').waitFor();
    await phone.waitForFunction(() => window.__ikarus?.cs?.rest === true);
    await cameraStill(phone);
    assert.ok((await read(phone)).coreY < phoneBase.coreY - 80, 'phone Decisions must shift galaxy up');
    const pdzBox = await phone.locator('#dz').boundingBox(), tapY = Math.max(120, Math.round(pdzBox.y - 40));
    // A pull that starts on a thing takes the thing, so the turn starts on an empty place.
    const [ex, ey] = await phone.evaluate((([x0, y0, dx, dy]) => { const E = window.__ikarus, m = E.cs.m, free = (x, y) => !E.pick(x, y) && !E.ringAt(x, y, 24) && E.W.objs.every(o => { const p = o.tvis > .3 && E.cam.project(o.x, o.y, o.z); return !p || Math.hypot(p.x - x, p.y - y) > 44; });
      for (let r = 0; r < 700; r += 8) for (let a = 0; a < 6.28; a += .2) { const x = Math.round(x0 + r * Math.cos(a)), y = Math.round(y0 + r * Math.sin(a)); if (x > 14 && x + dx < innerWidth - 14 && y > m.t && y + dy < innerHeight - m.b && document.elementFromPoint(x, y)?.id === 'ov' && free(x, y)) return [x, y]; } throw new Error('no empty place'); }), [195, tapY, 55, 20]);
    await phone.mouse.move(ex, ey); await phone.mouse.down(); await phone.mouse.move(ex + 55, ey + 20, {steps: 5}); await phone.mouse.up();
    await cameraStill(phone);
    const phoneTurnOpen = await read(phone);
    await phone.mouse.click(195, tapY);
    await phone.waitForFunction(() => document.getElementById('dz').hidden);
    await cameraStill(phone);
    const phoneTurnClosed = await read(phone);
    assert.ok(Math.abs(phoneTurnClosed.dist - phoneTurnOpen.dist) < 1, `phone close must keep open-panel dist after turn (${phoneTurnOpen.dist} -> ${phoneTurnClosed.dist})`);
    assert.ok(Math.abs(phoneTurnClosed.oy - phoneBase.oy) < 1e-3, `closing phone Decisions must clear vertical shift (${phoneTurnClosed.oy} vs ${phoneBase.oy})`);
    // Constant-spread two-finger pan after close keeps preserved distance.
    const cdp = await mob.ctx.newCDPSession(phone);
    await cdp.send('Input.dispatchTouchEvent', {type: 'touchStart', touchPoints: [{x: 145, y: 370, id: 0}, {x: 245, y: 370, id: 1}]});
    for (let y = 380; y <= 420; y += 10) await cdp.send('Input.dispatchTouchEvent', {type: 'touchMove', touchPoints: [{x: 145, y, id: 0}, {x: 245, y, id: 1}]});
    await cdp.send('Input.dispatchTouchEvent', {type: 'touchEnd', touchPoints: []});
    await cameraStill(phone);
    assert.ok(Math.abs((await read(phone)).dist - phoneTurnClosed.dist) < 1, 'constant-spread two-finger pan must keep preserved distance');

    await phone.locator('#b-auto').click();
    await phone.locator('#b-home').click();
    await cameraStill(phone);
    await phone.locator('#b-board').click();
    await phone.locator('#board').waitFor();
    await cameraStill(phone);
    assert.ok((await read(phone)).coreY < phoneBase.coreY - 80, 'phone Agents must shift galaxy up');
    await phone.locator('#board-close').click();
    await cameraStill(phone);
    assert.ok(Math.abs((await read(phone)).coreY - phoneBase.coreY) < 10, 'closing phone Agents must recenter vertically');
    await mob.ctx.close();
    assert.deepEqual(ikarus.errors, []);
  } finally { await browser?.close(); await ikarus.stop(); await board.stop(); }
});
