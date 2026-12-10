import test from 'node:test';
import assert from 'node:assert/strict';
import {mkdtemp, rm, realpath} from 'node:fs/promises';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {chromium} from '../node_modules/@playwright/test/index.mjs';
import {createServer} from './server.mjs';
import {LiveState} from './live-state.mjs';
import {publishSnapshot, SNAPSHOT_VERSION} from './snapshot.mjs';
import {makeMix} from './theme.mjs';

test('Auto fits once and then rests while the agents circle, and zoom out stops at one and a half times the fit', {timeout: 240000}, async () => {
  const directory = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-camera-'))), live = new LiveState({host: 'spruce', senders: ['mac'], labels: {mac: 'Mac'}}), config = {host: '', origin: ''}, now = Date.now();
  const names = Array.from({length: 12}, (_, i) => 'w' + String(i).padStart(2, '0'));
  const session = (name, i) => ({id: 'mac:term-' + name, host: 'mac', name, tool: 'Claude Code', status: 'connected', plot: i < 7 ? 'alpha' : 'beta', turn: 'open'});
  const server = createServer(() => live.value(), config, id => live.icon(id));
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  config.host = `127.0.0.1:${server.address().port}`; config.origin = `http://${config.host}`;
  let browser;
  try {
    await publishSnapshot(directory, {version: SNAPSHOT_VERSION, epoch: 'camera', sequence: 0, aliases: {}, contexts: [], events: [], sessions: names.map(session),
      host: {id: 'mac', status: 'live', sampledAt: new Date(now).toISOString(), sources: {terminals: true, runs: true, inbox: true}}});
    await new Promise(resolve => setTimeout(resolve, 2)); await live.read(directory); server.broadcast();
    browser = await chromium.launch({headless: true});
    const page = await browser.newPage({viewport: {width: 1280, height: 800}}), errors = []; page.setDefaultTimeout(120000);
    page.on('pageerror', error => errors.push(error.message)); page.on('console', message => { if (message.type() === 'error') errors.push(message.text()); });
    await page.goto(config.origin + '/');
    await page.waitForFunction(() => { const E = window.__ikarus; return E && E.W.agents.length === 12 && E.frames > 30; });
    const view = () => page.evaluate(() => { const {cam} = window.__ikarus; return [cam.yaw, cam.pitch, cam.dist, cam.tx, cam.ty, cam.tz]; });
    // Auto glides to its fit and then rests: the view stays put for four seconds while the agents keep moving.
    await page.waitForFunction(() => window.__ikarus.cs.rest === true, null, {timeout: 60000});
    const before = await view(), mover = await page.evaluate(() => window.__ikarus.W.agents[0].x);
    await page.waitForTimeout(4000);
    const after = await view();
    assert.deepEqual(after.map((v, i) => Math.abs(v - before[i]) < 1e-6), after.map(() => true), 'the view moved while Auto rested: ' + before + ' / ' + after);
    assert.notEqual(await page.evaluate(() => window.__ikarus.W.agents[0].x), mover, 'the agents keep circling');
    // The wheel zooms out only to one and a half times the fit.
    await page.mouse.move(640, 400);
    for (let i = 0; i < 30; i++) await page.mouse.wheel(0, 400);
    await page.waitForTimeout(600);
    const {dist, fit} = await page.evaluate(() => ({dist: window.__ikarus.cam.dist, fit: window.__ikarus.cs.goal.dist}));
    assert.ok(dist <= fit * 1.5 + 1 && dist >= fit * 1.2, `zoom out stops at 1.5 x the fit: ${dist} against ${fit}`);
    // A hidden tab loses no orbit time: the orbit clock keeps the wall clock, so the agents stand where a reload would put them.
    const skew = () => page.evaluate(() => window.__ikarus.W.epoch + window.__ikarus.W.t - Date.now() / 1000), skew0 = await skew();
    await page.evaluate(() => Object.defineProperty(document, 'hidden', {configurable: true, get: () => true}));
    await page.waitForTimeout(3000);
    await page.evaluate(() => { delete document.hidden; });
    await page.waitForTimeout(500);
    assert.ok(Math.abs(await skew() - skew0) < .5, `the orbit clock lost ${skew0 - await skew()} s while hidden`);
    assert.deepEqual(errors, []);
  } finally { await browser?.close(); server.closeStreams(); server.closeAllConnections(); await new Promise(resolve => server.close(resolve)); await rm(directory, {recursive: true}); }
});

test('one bot with many sessions fits on a phone and on a desktop: Boss shows the whole tree after every change without overlaps, and Plot spreads the crew', {timeout: 300000}, async t => {
  const directory = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-crowd-'))), live = new LiveState({host: 'spruce', senders: ['mac'], labels: {mac: 'Mac'}}), config = {host: '', origin: ''};
  const server = createServer(() => live.value(), config, id => live.icon(id));
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  config.host = `127.0.0.1:${server.address().port}`; config.origin = `http://${config.host}`;
  const bot = (name, extra = {}) => ({id: 'mac:bot:' + name, host: 'mac', name, tool: 'Claude Code', role: 'bot', status: 'connected', plot: 'bots', turn: 'open', manager: 'Bobbin', managerHost: 'mac', ...extra});
  const worker = (name, plot, manager) => ({id: 'mac:term-' + name, host: 'mac', name, tool: 'Claude Code', status: 'connected', plot, turn: 'open', manager, managerHost: 'mac'});
  // The live shape of board 1230: one bot with nine sessions beside smaller teams.
  const fleet = crew => [bot('Bobbin', {role: 'dispatcher', manager: undefined, managerHost: undefined}), bot('Arlo'), bot('Emery'), bot('Kim'),
    ...Array.from({length: crew}, (_, i) => worker('self-' + i, 'self', 'Emery')), worker('hs-0', 'hollow', 'Arlo'), worker('hs-1', 'hollow', 'Arlo'), ...['kelp', 'oak', 'hazel', 'birch', 'personal'].map((plot, i) => worker('k-' + i, plot, 'Kim'))];
  let sequence = 0;
  const publish = async crew => { await publishSnapshot(directory, {version: SNAPSHOT_VERSION, epoch: 'crowd', sequence: sequence++, aliases: {}, contexts: [], events: [], sessions: fleet(crew),
    host: {id: 'mac', status: 'live', sampledAt: new Date().toISOString(), sources: {terminals: true, runs: true, inbox: true}}}); await new Promise(resolve => setTimeout(resolve, 2)); await live.read(directory); server.broadcast(); };
  let browser;
  try {
    browser = await chromium.launch({headless: true});
    for (const viewport of [{width: 390, height: 844}, {width: 1280, height: 800}]) {
      const phone = viewport.width < 600, where = phone ? 'on a phone' : 'on a desktop';
      const open = async () => { await publish(9); const page = await browser.newPage({viewport, isMobile: phone, hasTouch: phone}), errors = []; page.setDefaultTimeout(120000);
        page.on('pageerror', error => errors.push(error.message)); page.on('console', message => { if (message.type() === 'error') errors.push(message.text()); });
        await page.goto(config.origin + '/'); return {page, errors}; };
      // The screen place and disc radius in pixels of every agent at its target place.
      const discs = page => page.evaluate(() => { const {W, cam} = window.__ikarus; cam.update(cam.w, cam.h); const r = cam.right;
        return W.agents.map(a => { const o = cam.project(a.tx, a.ty, a.tz), e = cam.project(a.tx + r[0] * a.r, a.ty + r[1] * a.r, a.tz + r[2] * a.r); return {name: a.name, x: o.x, y: o.y, r: Math.hypot(e.x - o.x, e.y - o.y)}; }); });
      // A new snapshot lays out on a later frame, so the check waits a few frames after the count changed, then for the camera to come home and the tree to stand.
      const settled = async (page, n) => { await page.waitForFunction(n => window.__ikarus.W.agents.length === n, n); const f = await page.evaluate(() => window.__ikarus.frames);
        await page.waitForFunction(f => { const {W, cs, frames} = window.__ikarus; return frames > f + 5 && !cs.home && W.agents.every(a => a.anchor || Math.hypot(a.x - a.tx, a.y - a.ty, a.z - a.tz) < .05); }, f, {timeout: 60000}); };
      const inside = (all, label, {width, height} = viewport) => { for (const d of all) assert.ok(d.x > d.r && d.x < width - d.r && d.y > d.r && d.y < height - d.r, `${d.name} is off screen in ${label} ${where}: ${Math.round(d.x)},${Math.round(d.y)}`); };
      await t.test(`Boss ${where}`, async () => { const {page, errors} = await open();
        const tree = async (n, label) => { await settled(page, n); const all = await discs(page), size = page.viewportSize(); inside(all, 'Boss, ' + label, size);
          // The tree is seen straight on, so the bot row stands level, and the plot floor does not squeeze the tree to a fifth of the screen width.
          const bots = all.filter(d => ['Arlo', 'Emery', 'Kim'].includes(d.name)).map(d => d.y), xs = all.map(d => d.x);
          assert.ok(Math.max(...bots) - Math.min(...bots) < 2, `the bot row is tilted in Boss, ${label}, ${where}`);
          if (size.width === viewport.width) assert.ok(Math.max(...xs) - Math.min(...xs) > size.width / 5, `the tree is squeezed in Boss, ${label}, ${where}`);
          for (const a of all) for (const b of all) if (a.name < b.name) assert.ok(Math.hypot(a.x - b.x, a.y - b.y) > a.r + b.r, `${a.name} and ${b.name} overlap in Boss, ${label}, ${where}`); };
        await settled(page, 20);
        // Also with Auto off and the camera moved away, opening Boss flies to the whole tree (and on desktop keeps an open agent card selected).
        await page.locator('#b-auto').click();
        if (!phone) {
          await page.evaluate(() => window.__ikarus.select(window.__ikarus.W.agents.find(a => a.name === 'hs-0')));
          await page.locator('#card').waitFor();
        }
        await page.evaluate(() => { const {cam} = window.__ikarus; cam.tx += 60; cam.dist *= .4; });
        await page.locator('.seg button[data-mode="boss"]').click();
        if (!phone) {
          assert.equal(await page.locator('#card').isVisible(), true, 'switching to Boss must keep the open card visible');
          assert.equal(await page.evaluate(() => window.__ikarus.W.sel?.name), 'hs-0', 'switching to Boss must preserve W.sel');
          await page.locator('#card-close').click();
        }
        await tree(20, 'the first tree');
        // Unchanged snapshot after Boss layout must not trigger a redundant cs.home refly.
        await publish(9); await page.waitForTimeout(200);
        assert.equal(await page.evaluate(() => window.__ikarus.cs.home), false, 'unchanged Boss snapshot must not retrigger cs.home');
        // A changed tree flies the camera to it again: a tenth session joins the bot.
        await page.evaluate(() => { window.__ikarus.cam.tx += 60; }); await publish(10); await tree(21, 'the changed tree');
        // A turned phone lays the tree out anew, and the camera flies to it again; an unchanged snapshot after rotation does not refly.
        if (phone) {
          await page.setViewportSize({width: 844, height: 390}); await tree(21, 'a landscape phone');
          await publish(10); await page.waitForTimeout(200);
          assert.equal(await page.evaluate(() => window.__ikarus.cs.home), false, 'unchanged snapshot after rotation must not retrigger cs.home');
          await page.setViewportSize(viewport); await tree(21, 'the phone turned back');
        }
        assert.deepEqual(errors, []); await page.close(); });
      await t.test(`Plot ${where}`, async () => { const {page, errors} = await open(); await settled(page, 20); await page.waitForFunction(() => window.__ikarus.cs.rest === true, null, {timeout: 60000});
        inside(await discs(page), 'Plot');
        // The crew of nine spreads: at 120 fixed wall times its agents stand on average more than one disc width from their nearest neighbour. The fixed times keep the result off the clock.
        const spread = await page.evaluate(orbit => { const {W, cam} = window.__ikarus, t0 = W.t, r = cam.right, self = W.agents.filter(a => a.project?.name === 'self'); let sum = 0;
          for (let k = 0; k < 120; k++) { W.t = 1.8e9 + k * 7.3 - W.epoch; W.place(orbit, false);
            const at = self.map(a => { const o = cam.project(a.tx, a.ty, a.tz), e = cam.project(a.tx + r[0] * a.r, a.ty + r[1] * a.r, a.tz + r[2] * a.r); return {x: o.x, y: o.y, r: Math.hypot(e.x - o.x, e.y - o.y)}; });
            sum += at.map(a => Math.min(...at.filter(b => b !== a).map(b => Math.hypot(a.x - b.x, a.y - b.y))) / (2 * a.r)).reduce((s, v) => s + v, 0) / at.length; }
          W.t = t0; return sum / 120; }, makeMix().orbit);
        assert.ok(spread > 1.1, `the crew of nine bunches up in Plot ${where}: ${spread.toFixed(2)} disc widths apart`);
        assert.deepEqual(errors, []); await page.close(); });
    }
  } finally { await browser?.close(); server.closeStreams(); server.closeAllConnections(); await new Promise(resolve => server.close(resolve)); await rm(directory, {recursive: true}); }
});
