import test from 'node:test';
import assert from 'node:assert/strict';
import {standInBoard, startIkarus, launchBrowser, question, cameraStill} from './decisions-board.fixture.mjs';

const FLEET = [
  {id: 'mac:bot:Bobbin', host: 'mac', name: 'Bobbin', tool: 'Claude Code', role: 'dispatcher', status: 'connected', plot: 'bots', turn: 'open'},
  {id: 'mac:bot:Arlo', host: 'mac', name: 'Arlo', tool: 'Claude Code', role: 'bot', status: 'connected', plot: 'bots', turn: 'open', manager: 'Bobbin', managerHost: 'mac'},
  {id: 'mac:bot:Emery', host: 'mac', name: 'Emery', tool: 'Claude Code', role: 'bot', status: 'connected', plot: 'bots', turn: 'open', manager: 'Bobbin', managerHost: 'mac'},
  {id: 'mac:term-w1', host: 'mac', name: 'w1', tool: 'Claude Code', role: 'worker', status: 'connected', plot: 'hollow', turn: 'asks', manager: 'Arlo', managerHost: 'mac'},
  {id: 'mac:term-w2', host: 'mac', name: 'w2', tool: 'Claude Code', role: 'worker', status: 'connected', plot: 'hazel', turn: 'open', manager: 'Arlo', managerHost: 'mac'},
  {id: 'mac:term-w3', host: 'mac', name: 'w3', tool: 'Claude Code', role: 'worker', status: 'connected', plot: 'oak', turn: 'open', manager: 'Bobbin', managerHost: 'mac'},
  {id: 'mac:term-w4', host: 'mac', name: 'w4', tool: 'Claude Code', role: 'worker', status: 'connected', plot: 'kelp', turn: 'open', manager: 'Bobbin', managerHost: 'mac'},
];

test('Decisions open/close moves only camera (~300 ms ease), keeps plots still, fits with Auto off, and restores exact view even when Q1 belongs to a scene agent', {timeout: 240000}, async () => {
  const ikarus = await startIkarus({host: 'mac', aliases: {'mac:run:run_000001': 'mac:term-w1', 'mac:run:run_000002': 'mac:term-w2'}, sessions: FLEET});
  const board = await standInBoard([
    question(1, {title: 'Asking agent first', run: 'run_000001', environment: 'mac', plot: 'hollow', options: ['Yes', 'No']}),
    question(2, {title: 'Second asking agent', run: 'run_000002', environment: 'mac', plot: 'hazel', options: ['Yes', 'No']}),
  ], [ikarus.origin]);
  ikarus.config.board = board.origin; await ikarus.restart();
  let browser;
  try {
    browser = await launchBrowser();
    const ctx = await browser.newContext({viewport: {width: 1440, height: 900}});
    const page = await ctx.newPage(); page.setDefaultTimeout(60000);
    page.on('pageerror', err => ikarus.errors.push(err.message));
    await page.goto(ikarus.origin + '/');
    await page.waitForFunction(() => window.__ikarus?.frames > 5 && !document.getElementById('g-dz').hidden);
    await page.evaluate(() => {
      const E = window.__ikarus, {gl} = E.R;
      E.R.end = () => { gl.bindFramebuffer(gl.FRAMEBUFFER, null); gl.clear(gl.COLOR_BUFFER_BIT); };
      window.__layoutCalls = 0;
      const orig = E.W.layout;
      E.W.layout = function (...a) { window.__layoutCalls++; return orig.apply(this, a); };
      const {cam, cs} = E, update = cam.update; let frame = E.frames;
      window.__settled = () => {
        const tox = (cs.m.l - cs.m.r) / cam.w, toy = (cs.m.b - cs.m.t) / cam.h;
        return Math.abs(cam.ox - tox) < 1e-3 && Math.abs(cam.oy - toy) < 1e-3 && !cs.home;
      };
      // Add up the steps of the camera, not the real time: a busy machine draws fewer frames, and the page rests after a slow one.
      window.__easeSec = 0;
      cam.update = function (...a) {
        if (E.frames !== frame && !window.__settled()) window.__easeSec += E.dt;
        frame = E.frames;
        return update.apply(this, a);
      };
    });

    const snap = () => page.evaluate(() => {
      const E = window.__ikarus, {W, cam} = E; cam.update(cam.w, cam.h);
      const plots = W.projects.map(p => [p.name, Number(p.tx.toFixed(4)), Number(p.ty.toFixed(4)), Number(p.tz.toFixed(4))]);
      const agents = W.agents.map(a => { const q = cam.project(a.x, a.y, a.z); return {name: a.name, x: q?.x ?? -1, y: q?.y ?? -1}; });
      const core = cam.project(W.core.x, W.core.y, W.core.z);
      return {portrait: W.portrait, sel: W.sel?.name ?? null, layouts: window.__layoutCalls, plots, agents, coreX: core.x, coreY: core.y,
        cam: {yaw: cam.yaw, pitch: cam.pitch, dist: cam.dist, tx: cam.tx, ty: cam.ty, tz: cam.tz, ox: cam.ox, oy: cam.oy}};
    });

    await page.waitForFunction(() => window.__ikarus?.cs?.rest === true);
    for (const mode of ['project', 'machine', 'boss']) {
      await page.locator(`#controls button[data-mode="${mode}"]`).click();
      await page.waitForFunction(m => window.__ikarus.W.mode === m && window.__ikarus.W.objs.every(o => !o.route && !o.swap) && window.__ikarus.cs.rest === true, mode);
      await cameraStill(page);
      const before = await snap();
      await page.evaluate(() => { window.__easeSec = 0; });
      await page.locator('#g-dz').click();
      await page.locator('#dz').waitFor();
      await cameraStill(page);
      const openSec = await page.evaluate(() => window.__easeSec);
      const opened = await snap();
      const dzBox = await page.locator('#dz').boundingBox();
      assert.equal(opened.layouts, before.layouts, `${mode}: opening Decisions must not re-run W.layout`);
      assert.equal(opened.portrait, false, `${mode}: opening Decisions must not flip W.portrait`);
      assert.deepEqual(opened.plots, before.plots, `${mode}: plot map coordinates must not change on open`);
      assert.equal(opened.sel, 'w1', `${mode}: Decisions still highlights asking agent w1`);
      assert.ok(opened.cam.ox > 0.35, `${mode}: camera lens shift must move right (${opened.cam.ox})`);
      assert.ok(opened.agents.every(a => a.x >= dzBox.width - 25), `${mode}: all agents must fit clear of #dz: ${JSON.stringify(opened.agents)}`);
      assert.ok(openSec > 0 && openSec < .9, `${mode}: the camera ease must take less than 0.9 s of its own steps (${openSec.toFixed(2)} s)`);

      await page.locator('#dz-close').click();
      await page.waitForFunction(() => document.getElementById('dz').hidden);
      await cameraStill(page);
      const closed = await snap();
      assert.equal(closed.layouts, before.layouts, `${mode}: closing Decisions must not re-run W.layout`);
      assert.deepEqual(closed.plots, before.plots, `${mode}: plot map coordinates must match baseline after close`);
      assert.ok(Math.abs(closed.cam.dist - before.cam.dist) < 1.2, `${mode}: close must restore exact dist (${before.cam.dist} -> ${closed.cam.dist})`);
      assert.ok(Math.hypot(closed.cam.tx - before.cam.tx, closed.cam.ty - before.cam.ty, closed.cam.tz - before.cam.tz) < 0.8, `${mode}: close must restore exact camera target`);
      assert.ok(Math.abs(closed.coreX - before.coreX) < 3 && Math.abs(closed.coreY - before.coreY) < 3, `${mode}: close must restore exact screen framing`);
    }

    // Auto OFF with custom manual zoom (dist = 62) + navigating Q1 (w1) -> Q2 (w2): opening fits clear of #dz and closing restores exact dist = 62.
    await page.locator('#controls button[data-mode="project"]').click();
    await page.waitForFunction(() => window.__ikarus.W.mode === 'project' && window.__ikarus.W.objs.every(o => !o.route && !o.swap));
    await cameraStill(page);
    await page.locator('#b-auto').click();
    await page.evaluate(() => { const E = window.__ikarus; E.cs.manual = true; E.cam.dist = 62; E.cam.yaw = -0.1; E.cam.tx = 4; E.cam.tz = 2; });
    await cameraStill(page);
    const manualBefore = await snap();
    await page.locator('#g-dz').click();
    await page.locator('#dz').waitFor();
    await cameraStill(page);
    const manualOpen = await snap();
    const dzBox = await page.locator('#dz').boundingBox();
    assert.equal(manualOpen.layouts, manualBefore.layouts, 'Auto-off open must not run W.layout');
    assert.ok(manualOpen.agents.every(a => a.x >= dzBox.width - 25), `Auto-off open must fit all agents clear of #dz: ${JSON.stringify(manualOpen.agents)}`);
    await page.locator('#dz [data-nav="1"]').click();
    await page.waitForFunction(() => window.__ikarus.W.sel?.name === 'w2');
    await page.locator('#dz-close').click();
    await page.waitForFunction(() => document.getElementById('dz').hidden);
    await cameraStill(page);
    const manualClosed = await snap();
    assert.ok(Math.abs(manualClosed.cam.dist - 62) < 0.6, `Auto-off close after Q1->Q2 nav must restore manual dist 62, got ${manualClosed.cam.dist}`);
    assert.ok(Math.abs(manualClosed.cam.yaw - manualBefore.cam.yaw) < 0.01, 'Auto-off close must restore manual yaw');
    assert.ok(Math.hypot(manualClosed.cam.tx - 4, manualClosed.cam.tz - 2) < 0.5, 'Auto-off close must restore manual pan target');
    assert.equal(manualClosed.layouts, manualBefore.layouts, 'Auto-off close must not run W.layout');

    // Real layout change: adding a crew worker moves Emery smoothly from bots corner to 'self' along a routed arc, staying visible and never crossing core.
    await page.evaluate(() => {
      const E = window.__ikarus;
      window.__emeryCrossedCore = false;
      window.__emeryRouted = false;
      window.__emeryMinVis = 1;
      const origOnDraw = E.onDraw;
      E.onDraw = (...a) => {
        const em = E.W.agents.find(x => x.name === 'Emery');
        if (em?.route) window.__emeryRouted = true;
        if (em && em.vis < window.__emeryMinVis) window.__emeryMinVis = em.vis;
        if (em && em.vis > 0.05 && Math.hypot(em.x - E.W.core.x, em.y - E.W.core.y, em.z - E.W.core.z) < em.r + E.W.core.r) window.__emeryCrossedCore = true;
        return origOnDraw?.(...a);
      };
    });
    await ikarus.publish([...FLEET, {id: 'mac:term-em1', host: 'mac', name: 'em1', tool: 'Claude Code', role: 'worker', status: 'connected', plot: 'self', turn: 'open', manager: 'Emery', managerHost: 'mac'}]);
    await page.waitForFunction(() => window.__ikarus.W.agents.some(a => a.name === 'em1'));
    // The worker can appear one frame before Emery starts moving.
    await page.waitForFunction(() => window.__emeryRouted && !window.__ikarus.W.agents.find(x => x.name === 'Emery')?.route, null, {timeout: 10000});
    const transition = await page.evaluate(() => { const em = window.__ikarus.W.agents.find(x => x.name === 'Emery'); return {anchor: em?.anchor?.name, routed: window.__emeryRouted, crossedCore: window.__emeryCrossedCore, minVis: window.__emeryMinVis, routeActive: Boolean(em?.route)}; });
    assert.equal(transition.anchor, 'self'); assert.equal(transition.routed, true); assert.ok(transition.minVis > 0.95); assert.equal(transition.crossedCore, false); assert.equal(transition.routeActive, false);

    // Machine -> Boss: previously hidden plots snap before fading in, hubs fade in place (never crossing Fleet heart), and local shared agents glide smoothly without fading.
    await page.locator('#controls button[data-mode="machine"]').click();
    await page.waitForFunction(() => window.__ikarus.W.objs.every(o => !o.route && !o.swap) && window.__ikarus.W.projects.every(p => p.vis <= 0.02), null, {timeout: 15000});
    await page.evaluate(() => {
      const E = window.__ikarus; window.__plotCrossCore = false; window.__modeMinLocalVis = 1; window.__modeRouted = 0; window.__modeSwapped = 0;
      const prev = E.onDraw;
      E.onDraw = (...a) => {
        for (const p of [...E.W.projects, ...Object.values(E.W.hubs)]) if (p.vis > 0.05 && Math.hypot(p.x - E.W.core.x, p.y - E.W.core.y, p.z - E.W.core.z) < p.r + E.W.core.r) window.__plotCrossCore = true;
        for (const ag of E.W.agents) { if (ag.route) { window.__modeRouted++; if (!ag.faded && ag.vis < window.__modeMinLocalVis) window.__modeMinLocalVis = ag.vis; } if (ag.swap) window.__modeSwapped++; }
        return prev?.(...a);
      };
    });
    await page.locator('#controls button[data-mode="boss"]').click();
    await page.waitForFunction(() => window.__ikarus.W.objs.every(o => !o.route && !o.swap) && window.__ikarus.W.projects.every(p => p.vis > 0.8), null, {timeout: 15000});
    const mb = await page.evaluate(() => ({plotCrossCore: window.__plotCrossCore, minVis: window.__modeMinLocalVis, routed: window.__modeRouted, swapped: window.__modeSwapped}));
    assert.equal(mb.plotCrossCore, false, 'Machine->Boss landmarks must not cross Fleet heart while visible');
    assert.ok(mb.routed > 0, 'Machine->Boss must smoothly glide local shared agents');
    assert.ok(mb.minVis > 0.95, `Machine->Boss must not fade out locally gliding agents (minVis=${mb.minVis})`);

    // Machine view: removing one of two workers routes its neighbor smoothly around the Mac node without fading or crossing it.
    const twoWorkers = [
      {id: 'mac:term-m0', host: 'mac', name: 'm0', tool: 'Claude Code', role: 'worker', status: 'connected', plot: 'hollow', turn: 'open'},
      {id: 'mac:term-m1', host: 'mac', name: 'm1', tool: 'Claude Code', role: 'worker', status: 'connected', plot: 'hazel', turn: 'open'},
    ];
    await ikarus.publish(twoWorkers);
    await page.locator('#controls button[data-mode="machine"]').click();
    await page.waitForFunction(() => window.__ikarus.W.agents.length === 2 && window.__ikarus.W.agents.every(a => !a.route && a.vis > 0.95), null, {timeout: 15000});
    await page.evaluate(() => {
      const E = window.__ikarus; window.__m1CrossMac = false; window.__m1Routed = false; window.__m1MinVis = 1;
      const prev = E.onDraw;
      E.onDraw = (...a) => {
        const m1 = E.W.agents.find(x => x.name === 'm1'), mac = E.W.machines.find(m => m.id === 'mac');
        if (m1?.route) window.__m1Routed = true;
        if (m1 && m1.vis < window.__m1MinVis) window.__m1MinVis = m1.vis;
        if (m1 && mac && m1.vis > 0.05 && Math.hypot(m1.x - mac.x, m1.y - mac.y, m1.z - mac.z) < m1.r + mac.r) window.__m1CrossMac = true;
        return prev?.(...a);
      };
    });
    await ikarus.publish([twoWorkers[1]]);
    await page.waitForFunction(() => window.__ikarus.W.agents.length === 1 && window.__ikarus.W.agents[0].oang === 0 && !window.__ikarus.W.agents[0].route, null, {timeout: 10000});
    const macMove = await page.evaluate(() => ({routed: window.__m1Routed, crossed: window.__m1CrossMac, minVis: window.__m1MinVis}));
    assert.equal(macMove.routed, true, 'Machine worker removal must route neighbor smoothly around its anchor');
    assert.ok(macMove.minVis > 0.95, `Machine worker must stay visible while routing (minVis=${macMove.minVis})`);
    assert.equal(macMove.crossed, false, 'Machine worker must never cross its machine while visible');
    await ctx.close();

    // Reduced motion: adding a new plot snaps all plots to targets immediately with zero residual animation.
    const rCtx = await browser.newContext({viewport: {width: 1440, height: 900}, reducedMotion: 'reduce'});
    const rPage = await rCtx.newPage(); rPage.setDefaultTimeout(60000);
    rPage.on('pageerror', err => ikarus.errors.push(err.message));
    await ikarus.publish(FLEET); await rPage.goto(ikarus.origin + '/');
    await rPage.waitForFunction(n => window.__ikarus?.frames > 5 && window.__ikarus.W.agents.length === n, FLEET.length);
    // The first picture with the new plot counts, because a glide would be over a moment later.
    await rPage.evaluate(() => { const E = window.__ikarus; E.onDraw = () => { if (E.W.projects.some(p => p.name === 'zeta')) window.lag ??= Math.max(...E.W.objs.map(o => Math.hypot(o.x - o.tx, o.y - o.ty, o.z - o.tz))); }; });
    await ikarus.publish([...FLEET, {id: 'mac:term-extra', host: 'mac', name: 'extra', tool: 'Claude Code', role: 'worker', status: 'connected', plot: 'zeta', turn: 'open'}]);
    const maxLag = await (await rPage.waitForFunction(() => window.lag !== undefined && [window.lag])).evaluate(([lag]) => lag);
    assert.ok(maxLag < 0.01, `reduced motion must snap all objects immediately, got max lag ${maxLag}`);
    await rCtx.close();
    assert.deepEqual(ikarus.errors, []);
  } finally { await browser?.close(); await ikarus.stop(); await board.stop(); }
});
