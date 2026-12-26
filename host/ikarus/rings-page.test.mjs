// The rings on the real page: Demo and Live, six window sizes, one whole turn, taps, a reload and reduced motion. The calculation is in rings.test.mjs.
import test, {after, before} from 'node:test';
import assert from 'node:assert/strict';
import {cameraStill, clearSoftware3d, FLEET, launchBrowser, startIkarus, tapped} from './decisions-board.fixture.mjs';
import {createServer} from './server.mjs';

const SIZES = [[390, 844], [844, 390], [768, 1024], [820, 1180], [1280, 800], [1920, 1080]];
let browser; before(async () => { browser = await launchBrowser(); }); after(() => browser.close());

// The server sends this block with every state, as docs/ikarus-live-data.md describes it. All data is invented.
const up = at => ({state: 'up', sampledAt: new Date(at).toISOString()});
const platform = now => ({
  computers: [{id: 'pine', label: 'Pine', ...up(now - 5000), cpu: 41.5, memory: 16}, {id: 'willow', label: 'Willow', ...up(now - 5000), cpu: 72.4, memory: 12}, {id: 'birch', label: 'Birch', state: 'unknown', sampledAt: null, cpu: null, memory: null}],
  services: [{id: 'github', ...up(now - 5000)}], ci: {computer: 'willow', ...up(now - 5000), jobs: ['passed', 'failed', 'running', 'queued'].map((state, i) => ({id: String(i), state}))}, events: []});
const withPlatform = (value, config, icon) => createServer(() => { const state = value(); return {...state, platform: platform(Date.parse(state.sampledAt))}; }, config, icon);

// Where an object stands in the window now.
const at = (page, id) => page.evaluate(id => { const {W, cam} = window.__ikarus, o = W.objs.find(o => o.id === id); cam.update(cam.w, cam.h); return cam.project(o.x, o.y, o.z); }, id);
const card = page => page.locator('#card-body').innerText();
// An open card moves the camera to its object, so close it and let the camera rest before the next tap.
async function open(page, id) { if (await page.locator('#card').isVisible()) await page.locator('#card-close').click(); await cameraStill(page); const p = await at(page, id); await tapped(page, () => page.mouse.click(p.x, p.y)); await page.locator('#card').waitFor(); return card(page); }
const words = page => page.evaluate(() => { const E = window.__ikarus; return Object.fromEntries([...E.W.machines, ...Object.values(E.W.hubs)].map(o => [o.id, E.W.health(o)])); });
// Counts how often the page writes the word unknown onto the picture.
const watch = page => page.addInitScript(() => { window.unknowns = window.signs = 0; const write = CanvasRenderingContext2D.prototype.fillText; CanvasRenderingContext2D.prototype.fillText = function (text, ...rest) { if (text === 'unknown') window.unknowns++; if (text === 'own CI') window.signs++; return write.call(this, text, ...rest); }; });

test('Demo keeps the rings in the window at six sizes, through a whole turn and while the window changes', {timeout: 240000}, async () => {
  const ikarus = await startIkarus({browser}), context = await browser.newContext({viewport: {width: SIZES[0][0], height: SIZES[0][1]}}), page = await context.newPage(), errors = [];
  page.setDefaultTimeout(60000); page.on('pageerror', error => errors.push(error.message));
  try {
    await page.goto(ikarus.origin + '/?demo'); await clearSoftware3d(page); await page.waitForFunction(() => window.__ikarus.cs.rest);
    assert.deepEqual(await page.locator('#controls button[data-mode]').evaluateAll(all => all.map(b => b.dataset.mode)), ['project', 'machine', 'boss']);
    for (const [width, height] of SIZES) {
      // The window glides to its new form. No picture may jump there, and it ends at the form that a fresh page would have.
      await page.evaluate(() => { const E = window.__ikarus; window.glide = []; E.onDraw = () => window.glide.push([E.dt, E.W.shape.wide, E.W.core.x, E.W.hubs.github.x, E.W.hubs.github.z]); });
      await page.setViewportSize({width, height}); await page.waitForFunction(([w, h]) => window.__ikarus.cam.w === w && window.__ikarus.cam.h === h, [width, height]); await cameraStill(page);
      const glide = await page.evaluate(() => { window.__ikarus.onDraw = null; return window.glide; });
      for (let i = 1; i < glide.length; i++) assert.ok(Math.abs(glide[i][1] - glide[i - 1][1]) <= 5.2 * glide[i][0] + 1e-6, `${width}x${height}: the form jumps from ${glide[i - 1][1]} to ${glide[i][1]} in ${glide[i][0]} s`);
      for (const mode of ['boss', 'project']) {
        await page.locator(`#controls button[data-mode="${mode}"]`).click(); await page.waitForFunction(m => window.__ikarus.W.mode === m && window.__ikarus.W.objs.every(o => !o.route) && window.__ikarus.cs.rest, mode);
        // Eight places of one turn. The camera rests, so every plot must stay in the window and off the bars all the way.
        const seen = await page.evaluate(async turning => { const E = window.__ikarus, {W, cam} = E, out = [], start = W.epoch, view = () => [cam.yaw, cam.dist, cam.tx, cam.tz]; const first = view();
          for (let n = 0; n < (turning ? 8 : 1); n++) { W.epoch = start + n * 90; const frame = E.frames; while (E.frames < frame + 4) await new Promise(requestAnimationFrame);
            for (const o of [W.core, ...W.machines, ...Object.values(W.hubs), ...W.projects]) { const p = cam.project(o.x, o.y, o.z); if (!p || p.x < 0 || p.x > cam.w || p.y < 0 || p.y > cam.h) out.push(`${o.name} at ${n * 90} s: ${p && Math.round(p.x)}, ${p && Math.round(p.y)}`); } }
          W.epoch = start; return {out, moved: Math.max(...view().map((v, i) => Math.abs(v - first[i])))}; }, mode === 'project');
        assert.deepEqual(seen.out, [], `${mode} at ${width}x${height}`); assert.ok(seen.moved < .5, `${mode} at ${width}x${height}: the camera moved by ${seen.moved} while the plots turned`);
      }
      assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), `${width}x${height} scrolls sideways`);
    }
    assert.deepEqual(errors, []);
  } finally { await context.close(); await ikarus.stop(); }
});

test('Live shows a computer with its numbers and our CI, says unknown without data, and a reload keeps the angle', {timeout: 180000}, async () => {
  const ikarus = await startIkarus({host: 'mac', sessions: FLEET, browser, create: withPlatform});
  try {
    for (const [width, height] of [[390, 844], [1280, 800]]) {
      const context = await browser.newContext({viewport: {width, height}}), page = await context.newPage(), errors = []; page.setDefaultTimeout(60000); page.on('pageerror', error => errors.push(error.message)); await watch(page);
      const ready = async () => { await clearSoftware3d(page); await page.waitForFunction(() => window.__ikarus.W.computers.length === 3 && window.__ikarus.cs.rest && window.__ikarus.W.objs.every(o => !o.route)); };
      await page.goto(ikarus.origin + '/'); await ready();
      const known = await words(page); assert.deepEqual([known.pine, known.willow, known.birch, known['#github'], known['#web']], ['up', 'up', 'unknown', 'up', '']);
      // Tap and read: a computer with numbers, the one that runs our CI and one without data.
      const pine = await open(page, 'pine'); assert.match(pine, /State\s+up/); assert.match(pine, /41[.,]?5?\s*%|42\s*%/); assert.doesNotMatch(pine, /CI/);
      const willow = await open(page, 'willow'); assert.match(willow, /72\s*%/); assert.match(willow, /12\s*%/); assert.match(willow, /1 failed/);
      const birch = await open(page, 'birch'); assert.match(birch, /State\s+unknown/); assert.doesNotMatch(birch, /\b0\s*%/);
      await page.locator('#card-close').click();
      // The angle hangs on the clock alone, so a reload puts every plot back on its way.
      const angles = () => page.evaluate(() => { const {W} = window.__ikarus; return {clock: W.clock, t: Date.now() / 1000, a: W.projects.map(p => [p.name, Math.round(p.turn.a * 1e6)])}; }), before = await angles();
      await page.reload(); await ready(); const later = await angles(), turned = (later.clock - before.clock + 2 * Math.PI) % (2 * Math.PI), due = (later.t - before.t) / 720 * 2 * Math.PI;
      assert.ok(Math.abs(turned - due) < .02, `the ring turned by ${turned} in place of ${due}`); assert.deepEqual(later.a, before.a); assert.deepEqual(errors, []);
      await context.close();
    }
    assert.deepEqual(ikarus.errors, []);
  } finally { await ikarus.stop(); }
});

test('with reduced motion the plots stand still, and data that gets old turns into unknown on the picture without a new state', {timeout: 120000}, async () => {
  const ikarus = await startIkarus({host: 'mac', sessions: FLEET, browser, create: withPlatform}), context = await browser.newContext({viewport: {width: 1280, height: 800}, reducedMotion: 'reduce'}), page = await context.newPage();
  page.setDefaultTimeout(30000); await watch(page);
  try {
    // From here on the server sends nothing new, and the page's clock alone moves on. The page checks every 5 s whether its last message is old and then connects again, which would bring a new state, so this check stays off.
    await page.addInitScript(() => { const now = Date.now, every = window.setInterval; window.ahead = 0; Date.now = () => now() + window.ahead; window.setInterval = (run, ms, ...rest) => ms === 5000 ? 0 : every(run, ms, ...rest); });
    await page.goto(ikarus.origin + '/'); await clearSoftware3d(page); await page.waitForFunction(() => window.__ikarus.W.computers.length === 3 && window.__ikarus.frames > 95);
    const spots = () => page.evaluate(() => window.__ikarus.W.projects.map(p => [p.name, p.x, p.z])), still = await spots(); await page.evaluate(() => { window.__ikarus.W.epoch += 180; const f = window.__ikarus.frames; return new Promise(done => { const wait = () => window.__ikarus.frames > f + 5 ? done() : requestAnimationFrame(wait); wait(); }); }); assert.deepEqual(await spots(), still);
    assert.equal((await words(page)).willow, 'up');
    const seen = await page.evaluate(async () => { const E = window.__ikarus, {W} = E, willow = W.machines.find(m => m.id === 'willow'), next = () => new Promise(requestAnimationFrame);
      // How often the word stands in one picture. A picture at rest is not drawn again, so the first one is asked for.
      E.markDirty(); for (const n = E.drawnFrames; E.drawnFrames === n;) await next(); await next(); let last = window.unknowns; E.markDirty(); for (const n = E.drawnFrames; E.drawnFrames === n;) await next(); await next(); const before = window.unknowns - last;
      // Now nobody asks. The page itself must see that the data got old.
      last = window.unknowns; window.signs = 0; window.ahead = 70000; const from = performance.now(); while (window.unknowns === last && performance.now() - from < 8000) await next(); await next();
      return {before, count: window.unknowns - last, signs: window.signs > 0, willow: W.health(willow), ci: W.ciJobs(willow), github: W.health(W.hubs.github)}; });
    // Birch has no data and spruce never sent, then Pine and Willow join them.
    assert.deepEqual({...seen, ci: seen.ci?.length}, {before: 2, count: 4, signs: true, willow: 'unknown', ci: 4, github: 'up'}, 'a computer is fresh for 60 s and a service for 120 s, and the picture says so at once');
    assert.deepEqual(ikarus.errors, []);
  } finally { await context.close(); await ikarus.stop(); }
});
