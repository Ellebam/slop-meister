import test from 'node:test';
import assert from 'node:assert/strict';
import {standInBoard, startIkarus, launchBrowser, question} from './decisions-board.fixture.mjs';
import {makeMix} from './theme.mjs';

const BOT_PNG = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==';
const bot = (host, name, extra = {}) => ({id: `${host}:bot:${name}`, host, name, tool: 'Claude Code', role: 'bot', status: 'connected', plot: 'bots', turn: 'open', manager: 'Bobbin', managerHost: host, icon: BOT_PNG, ...extra});
const worker = (host, name, plot, manager, extra = {}) => ({id: `${host}:term-${name}`, host, name, tool: 'Claude Code', status: 'connected', plot, turn: 'open', manager, managerHost: host, ...extra});

const FLEET = [
  bot('mac', 'Bobbin', {role: 'dispatcher', manager: undefined, managerHost: undefined}),
  bot('mac', 'Arlo'), bot('mac', 'Emery'), bot('mac', 'Kim'),
  worker('mac', 'hs-0', 'hollow', 'Arlo'), worker('mac', 'sm-0', 'slopmeister', 'Arlo'),
  worker('mac', 'em-0', 'self', 'Emery'), worker('mac', 'ask-0', 'kelp', undefined, {turn: 'approval'}),
  worker('mac', 'ag-free', 'garden', undefined, {tool: 'Antigravity', projectId: 'mac:project:garden', turn: 'quiet'}),
];
const CONTEXTS = [{id: 'mac:project:garden', kind: 'project', name: 'garden', parent: 'mac', agents: ['mac:term-ag-free']}];
const BOTS = ['Bobbin', 'Arlo', 'Emery', 'Kim'];

let browser;
test.before(async () => { browser = await launchBrowser(); });
test.after(async () => { await browser?.close(); });

// Verifies every known bot in a snapshot is both visible in the scene and actually drawn; fails if a snapshot with bots draws none.
export function verifyDrawnBots(snapshotBots, rendered, viewport, label) {
  assert.ok(snapshotBots.length > 0, `${label}: test fixture must include bots`);
  const drawn = rendered.filter(b => b.vis > 0.5 && b.inView && b.drawn);
  assert.ok(drawn.length > 0, `${label}: snapshot with ${snapshotBots.length} bots drew none`);
  assert.deepEqual(drawn.map(b => b.name).sort(), [...snapshotBots].sort(), `${label}: missing drawn bots (viewport ${viewport.width}x${viewport.height})`);
}

async function readRenderedBots(page) {
  return page.evaluate(async () => {
    const E = window.__ikarus, {W, R} = E, w = innerWidth, h = innerHeight, pts = [], origSp = R.sp, origSeg = R.seg;
    R.sp = function (x, y, z, ...rest) { pts.push([x, y, z]); return origSp.call(this, x, y, z, ...rest); };
    R.seg = function (ax, ay, az, bx, by, bz, ...rest) { pts.push([(ax + bx) / 2, (ay + by) / 2, (az + bz) / 2]); return origSeg.call(this, ax, ay, az, bx, by, bz, ...rest); };
    // The page rests after a slow frame, so wait for a drawn frame and not for a number of browser frames.
    const from = E.drawnFrames; E.markDirty();
    try { while (E.drawnFrames === from) await new Promise(requestAnimationFrame); } finally { R.sp = origSp; R.seg = origSeg; }
    return W.agents.filter(a => a.bot).map(a => {
      const av = Boolean(a.drawn && Number.isFinite(a.drawn.x) && Number.isFinite(a.drawn.y) && a.drawn.r > 0);
      const drew3d = pts.some(([x, y, z]) => Math.hypot(x - a.x, y - a.y, z - a.z) < 0.5);
      const inView = av && a.drawn.x >= 0 && a.drawn.x <= w && a.drawn.y >= 0 && a.drawn.y <= h;
      const drawn = E.frames > 0 && a.vis > 0.5 && av && drew3d;
      return {name: a.name, vis: a.vis, inView, drawn, x: Math.round(a.drawn?.x ?? -1), y: Math.round(a.drawn?.y ?? -1)};
    });
  });
}

async function clearSoftware3d(page) {
  await page.waitForFunction(() => window.__ikarus?.frames > 2, null, {timeout: 60000});
  // Software WebGL at 3x DPR slows headless CI; clear 3D pass after proving WebGL boot while keeping 2D labels/icons/layout live.
  await page.evaluate(() => { const {R} = window.__ikarus, {gl} = R; R.end = () => { gl.bindFramebuffer(gl.FRAMEBUFFER, null); gl.clear(gl.COLOR_BUFFER_BIT); }; });
}

async function waitSettled(page, minBots = BOTS.length) {
  await page.waitForFunction(n => {
    const E = window.__ikarus;
    return E && E.frames > 5 && E.W.agents.filter(a => a.bot && a.vis > 0.5 && a.drawn).length >= n && !E.cs.home;
  }, minBots, {timeout: 60000});
}

test('verifyDrawnBots fails when a snapshot with bots draws none', () => {
  assert.throws(
    () => verifyDrawnBots(BOTS, BOTS.map(name => ({name, vis: 0, inView: false, drawn: false})), {width: 1440, height: 900}, 'zero-drawn'),
    /snapshot with 4 bots drew none/,
  );
});

test('issue 578 polish: chrome, legend, cards, phone safe areas, viewports, and half-open Decisions on desktop and iPhone', {timeout: 240000}, async () => {
  // Legend palette has 8 distinct colours.
  const mix = makeMix(), keys = ['files', 'run', 'model', 'talk', 'world', 'you', 'ok', 'over'];
  assert.equal(new Set(keys.map(k => mix.colors[k].toLowerCase())).size, 8, 'legend colours must all be distinct');

  const ikarus = await startIkarus({host: 'mac', sessions: FLEET, contexts: CONTEXTS, browser});
  const board = await standInBoard([question(1, {title: 'Half-open check', run: 'bot:Arlo', environment: 'mac', options: ['Yes', 'No']})], [ikarus.origin]);
  ikarus.config.board = board.origin; await ikarus.restart();
  let deskCtx, phoneCtx;
  try {
    // ---- Desktop 1440x900 ----
    deskCtx = await browser.newContext({viewport: {width: 1440, height: 900}, reducedMotion: 'reduce'});
    const page = await deskCtx.newPage(); page.setDefaultTimeout(60000);
    await page.goto(ikarus.origin);
    await clearSoftware3d(page);
    await waitSettled(page);
    assert.equal(await page.locator('#g-done b').innerText(), '–');
    assert.equal(await page.locator('#g-done span').innerText(), 'untracked');
    assert.equal(await page.locator('#g-done .fbar').isHidden(), true, 'untracked fleet hides #g-done glow bar');

    // Clean Orca bot card and freeform Antigravity card (3.2).
    await page.evaluate(() => window.__ikarus.select(window.__ikarus.W.agents.find(a => a.name === 'Arlo')));
    await page.locator('#card').waitFor();
    const botText = await page.locator('#card-body').innerText();
    assert.match(botText, /Orca bot/); assert.doesNotMatch(botText, /Ticket progress|unknown|Actions so far|Last actions/);
    assert.equal(await page.locator('#card-body .pbar').count(), 0);
    await page.evaluate(() => window.__ikarus.select(window.__ikarus.W.agents.find(a => a.name === 'ag-free')));
    const agText = await page.locator('#card-body').innerText();
    assert.match(agText, /Antigravity/); assert.match(agText, /No steps recorded/);
    assert.doesNotMatch(agText, /repository garden|Actions so far|Last actions/);
    await page.locator('#card-close').click();

    // Labels off keeps waiting need chips visible while dropping non-waiting agent labels (4.1).
    await page.locator('#b-labels').click();
    await page.waitForFunction(() => { const t = window.__ikarus.placed.map(r => r[4]).filter(Boolean); return t.some(s => s.includes('ask-0')) && !t.includes('Arlo'); }, null, {timeout: 15000});
    await page.locator('#b-labels').click();

    // Comment 1 (desktop half-open #dz): drag/wheel do not close, modes re-arrange into free right half, click outside closes.
    await page.waitForFunction(() => document.querySelector('#g-dz b')?.textContent === '1');
    await page.locator('#g-dz').click();
    await page.locator('#dz').waitFor();
    const dzBox = await page.locator('#dz').boundingBox();
    const freeX = Math.round(dzBox.x + dzBox.width + (1440 - dzBox.x - dzBox.width) / 2);
    // Drag and wheel on free scene keep #dz open.
    await page.mouse.move(freeX, 450); await page.mouse.down(); await page.mouse.move(freeX + 50, 450, {steps: 4}); await page.mouse.up();
    await page.mouse.wheel(0, -120);
    assert.equal(await page.locator('#dz').isVisible(), true, 'drag/wheel on scene must not close half-open #dz');
    // The camera alone fits the map into the free right half in Plot, Machine, and Boss modes.
    await page.locator('#b-home').click();
    for (const mode of ['project', 'machine', 'boss']) {
      await page.locator(`#controls button[data-mode="${mode}"]`).click();
      await waitSettled(page);
      const layout = await page.evaluate(() => {
        const E = window.__ikarus, {W, cam} = E; cam.update(cam.w, cam.h);
        const pts = W.agents.map(a => cam.project(a.tx, a.ty, a.tz)).filter(Boolean);
        return {portrait: W.portrait, phone: W.phone, minX: Math.min(...pts.map(p => p.x)), maxX: Math.max(...pts.map(p => p.x)), minY: Math.min(...pts.map(p => p.y)), maxY: Math.max(...pts.map(p => p.y))};
      });
      assert.equal(layout.portrait, false, `${mode} must keep the landscape map when half-open #dz is shown`);
      assert.equal(layout.phone, false, `${mode} on desktop keeps desktop spacing`);
      assert.ok(layout.minX >= dzBox.width - 25, `${mode} agents overlapped #dz: minX=${layout.minX}, dzW=${dzBox.width}`);
      assert.ok(Math.max(layout.maxX - layout.minX, layout.maxY - layout.minY) > 180, `${mode} did not fill free area`);
    }
    // Plain click outside half-open #dz closes it and keeps the landscape map.
    await page.mouse.click(freeX, 450);
    await page.waitForFunction(() => document.getElementById('dz').hidden);
    await waitSettled(page);
    assert.equal(await page.evaluate(() => window.__ikarus.W.portrait), false, 'closing #dz keeps the landscape map');
    // Fullscreen #dz is unaffected by clicks inside it; Tab-focused Decisions button keeps zero outline/box-shadow.
    await page.locator('#g-dz').click(); await page.locator('#dz-full').click();
    await page.keyboard.press('Tab');
    const dzFocus = await page.evaluate(() => { const el = document.activeElement?.closest?.('button') || document.getElementById('dz-full'); el.focus({focusVisible: true}); const cs = getComputedStyle(el); return {outline: cs.outlineStyle, shadow: cs.boxShadow}; });
    assert.deepEqual(dzFocus, {outline: 'none', shadow: 'none'}, 'desktop Decisions button focus must stay borderless');
    await page.mouse.click(1200, 450);
    assert.equal(await page.locator('#dz').isVisible(), true);
    await page.locator('#dz-full').click(); await page.locator('#dz-close').click();

    // Tall desktop 900x1100 keeps W.phone=false, W.portrait=true (2.3).
    await page.setViewportSize({width: 900, height: 1100});
    await page.waitForFunction(() => window.__ikarus.W.phone === false && window.__ikarus.W.portrait === true, null, {timeout: 15000});

    // ---- iPhone 393x852 @ 3x with 59 px top / 34 px bottom safe areas ----
    phoneCtx = await browser.newContext({viewport: {width: 393, height: 852}, deviceScaleFactor: 3, hasTouch: true, isMobile: true, reducedMotion: 'reduce'});
    const p = await phoneCtx.newPage(); p.setDefaultTimeout(60000);
    await p.goto(ikarus.origin);
    await clearSoftware3d(p);
    await p.evaluate(() => { document.documentElement.style.setProperty('--sat', '59px'); document.documentElement.style.setProperty('--sab', '34px'); });
    await waitSettled(p);
    assert.deepEqual(await p.evaluate(() => ({phone: window.__ikarus.W.phone, portrait: window.__ikarus.W.portrait})), {phone: true, portrait: true});
    // Safe-area geometry and >= 44 px phone touch targets (2.1, 2.2).
    const geom = await p.evaluate(() => {
      const r = id => document.getElementById(id).getBoundingClientRect();
      const btns = [...document.querySelectorAll('#controls button, #b-board, #b-auto, #b-labels')].map(b => Math.round(b.getBoundingClientRect().height));
      return {topBrand: Math.round(r('brand').top), bottomEnd: Math.round(r('controls').bottom), minBtn: Math.min(...btns)};
    });
    assert.ok(geom.topBrand >= 59, `top chrome entered top safe area: y=${geom.topBrand}`);
    assert.ok(geom.bottomEnd <= 818, `bottom bar entered bottom safe area: bottom=${geom.bottomEnd}`);
    assert.ok(geom.minBtn >= 44, `phone button smaller than 44 px: ${geom.minBtn}`);
    // Phone #board Full keeps its header and body within safe areas, hides #bottom, and keeps Full button reachable across rotation.
    await p.locator('#b-board').click(); await p.locator('#board-full').click();
    const bHdr = await p.locator('#board > header').boundingBox(), bBody = await p.locator('#board-body').boundingBox();
    assert.ok(bHdr.y >= 59 && bBody.y + bBody.height <= 819, `full board content violated safe areas: hdr=${JSON.stringify(bHdr)} body=${JSON.stringify(bBody)}`);
    assert.equal(await p.locator('#bottom').isHidden(), true);
    await p.setViewportSize({width: 852, height: 393});
    await p.waitForFunction(() => window.__ikarus.W.phone === true && window.__ikarus.W.portrait === false, null, {timeout: 15000});
    assert.equal(await p.locator('#board-full').isVisible(), true, 'Full toggle must stay visible after rotating to landscape while fullscreen');
    await p.locator('#board-full').click(); await p.locator('#board-close').click();
    await p.setViewportSize({width: 393, height: 852});
    await p.waitForFunction(() => window.__ikarus.W.phone === true && window.__ikarus.W.portrait === true, null, {timeout: 15000});
    // Phone Decisions: reload in Full -> exit Full -> grip resize works without snapping back to Full; Tab focus stays borderless.
    await p.locator('#g-dz').click(); await p.locator('#dz').waitFor();
    await p.locator('#dz-full').click();
    await p.reload(); await clearSoftware3d(p);
    await p.evaluate(() => { document.documentElement.style.setProperty('--sat', '59px'); document.documentElement.style.setProperty('--sab', '34px'); });
    await p.locator('#dz').waitFor();
    await p.locator('#dz-full').click();
    const hBefore = Math.round((await p.locator('#dz').boundingBox()).height);
    await p.locator('#dz-sheet-grip').focus(); await p.keyboard.press('ArrowDown');
    const afterGrip = await p.evaluate(() => ({full: document.getElementById('dz').dataset.full, h: Math.round(document.getElementById('dz').getBoundingClientRect().height)}));
    assert.equal(afterGrip.full, '0', 'Decisions grip ArrowDown must not snap back to fullscreen');
    assert.ok(afterGrip.h < hBefore, `Decisions grip must resize after exiting reloaded Full: ${hBefore} -> ${afterGrip.h}`);
    await p.locator('#dz-full').focus(); await p.keyboard.press('Tab');
    const pdzFocus = await p.evaluate(() => { const el = document.activeElement?.closest?.('button') || document.getElementById('dz-close'); const cs = getComputedStyle(el); return {outline: cs.outlineStyle, shadow: cs.boxShadow}; });
    assert.deepEqual(pdzFocus, {outline: 'none', shadow: 'none'}, 'phone Decisions button focus must stay borderless');
    // Comment 1 (phone half-open #dz): drag on scene keeps open, click/tap on scene closes.
    const pdz = await p.locator('#dz').boundingBox();
    const tapY = Math.max(130, Math.round(pdz.y - 40));
    await p.mouse.move(196, tapY); await p.mouse.down(); await p.mouse.move(250, tapY, {steps: 4}); await p.mouse.up();
    assert.equal(await p.locator('#dz').isVisible(), true, 'phone drag above half-open #dz must not close it');
    await p.mouse.click(196, tapY);
    await p.waitForFunction(() => document.getElementById('dz').hidden);
    // Landscape phone 852x393 keeps W.phone=true, W.portrait=false (2.3).
    await p.setViewportSize({width: 852, height: 393});
    await p.waitForFunction(() => window.__ikarus.W.phone === true && window.__ikarus.W.portrait === false, null, {timeout: 15000});
    assert.deepEqual(ikarus.errors, []);
  } finally {
    await deskCtx?.close(); await phoneCtx?.close(); await ikarus.stop(); await board.stop();
  }
});

test('Comment 2: every known bot stays visible and drawn across Plot, Machine, and Boss through SSE reconnect and reload on desktop and iPhone', {timeout: 240000}, async () => {
  const ikarus = await startIkarus({host: 'mac', sessions: FLEET, contexts: CONTEXTS, browser});
  let ctx;
  try {
    for (const [label, opts] of [['desktop', {viewport: {width: 1440, height: 900}}], ['iPhone', {viewport: {width: 393, height: 852}, deviceScaleFactor: 3, hasTouch: true, isMobile: true}]]) {
      ctx = await browser.newContext({...opts, reducedMotion: 'reduce'});
      const page = await ctx.newPage(); page.setDefaultTimeout(60000);
      await page.goto(ikarus.origin);
      await clearSoftware3d(page);
      const checkAllViews = async phase => {
        for (const mode of ['project', 'machine', 'boss']) {
          await page.locator(`#controls button[data-mode="${mode}"]`).click();
          await waitSettled(page);
          // The first projected coordinates can still be outside the viewport while the group moves into place.
          await page.waitForFunction(() => window.__ikarus.W.agents.filter(a => a.bot).every(({drawn}) =>
            drawn && drawn.x >= 0 && drawn.x <= innerWidth && drawn.y >= 0 && drawn.y <= innerHeight));
          verifyDrawnBots(BOTS, await readRenderedBots(page), opts.viewport, `${label}/${phase}/${mode}`);
        }
      };
      await checkAllViews('initial');
      // Simulate SSE drop: badge shows Reconnecting and glance marks stale, then reconnect restores live + all bots.
      await ikarus.restart();
      await page.waitForFunction(() => document.getElementById('world')?.textContent === 'Reconnecting' && document.getElementById('glance')?.dataset.stale === '1', null, {timeout: 20000});
      await page.waitForFunction(() => document.getElementById('world')?.textContent === 'Live' && !document.getElementById('glance')?.dataset.stale, null, {timeout: 20000});
      await checkAllViews('after-reconnect');
      // Reload page: all bots remain visible and drawn across all views.
      await page.reload();
      await clearSoftware3d(page);
      await checkAllViews('after-reload');
      await ctx.close(); ctx = null;
    }
    assert.deepEqual(ikarus.errors, []);
  } finally {
    await ctx?.close(); await ikarus.stop();
  }
});
