import test from 'node:test';
import assert from 'node:assert/strict';
import {mkdtemp, rm, realpath} from 'node:fs/promises';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {chromium} from '../node_modules/@playwright/test/index.mjs';
import {viewer} from '../../fixtures/ikarus/viewer.mjs';
import {cameraStill, tapped} from './decisions-board.fixture.mjs';
import {LiveState} from './live-state.mjs';
import {publishSnapshot, SNAPSHOT_VERSION} from './snapshot.mjs';
import {makeMix} from './theme.mjs';

test('Auto fits once and then rests while the agents circle, zoom out stops at one and a half times the fit, and Focus and Replay show a request and its reply', {timeout: 240000}, async () => {
  const directory = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-camera-'))), live = new LiveState({host: 'spruce', senders: ['mac'], labels: {mac: 'Mac'}}), config = {host: '', origin: ''}, now = Date.now();
  const names = Array.from({length: 12}, (_, i) => 'w' + String(i).padStart(2, '0'));
  const session = (name, i) => ({id: 'mac:term-' + name, host: 'mac', name, tool: 'Claude Code', status: 'connected', plot: i < 7 ? 'alpha' : 'beta', turn: 'open'});
  const server = await viewer(directory, live, config);
  let browser;
  try {
    await publishSnapshot(directory, {version: SNAPSHOT_VERSION, epoch: 'camera', sequence: 0, aliases: {}, contexts: [], events: [], sessions: names.map(session),
      host: {id: 'mac', status: 'live', sampledAt: new Date(now).toISOString(), sources: {terminals: true, runs: true, inbox: true}}});
    await new Promise(resolve => setTimeout(resolve, 2)); await server.sync();
    browser = await chromium.launch({headless: true});
    const page = await browser.newPage({viewport: {width: 1280, height: 800}}), errors = []; page.setDefaultTimeout(120000);
    page.on('pageerror', error => errors.push(error.message)); page.on('console', message => { if (message.type() === 'error') errors.push(message.text()); });
    await page.goto(config.origin + '/');
    await page.waitForFunction(() => { const E = window.__ikarus; return E && E.W.agents.length === 12 && E.frames > 2; });
    // Software rendering is slow. Clear the 3D layer after boot, as browser.test.mjs and orbit-page.test.mjs do.
    await page.evaluate(() => { const {R} = window.__ikarus, {gl} = R; R.end = () => { gl.bindFramebuffer(gl.FRAMEBUFFER, null); gl.clear(gl.COLOR_BUFFER_BIT); }; });
    const view = () => page.evaluate(() => { const {cam} = window.__ikarus; return [cam.yaw, cam.pitch, cam.dist, cam.tx, cam.ty, cam.tz]; });
    // Auto glides to its fit and then rests: the view stays put while the agents keep moving across simulated time and frames.
    await page.waitForFunction(() => window.__ikarus.cs.rest === true);
    const before = await view(), start = await page.evaluate(() => ({f: window.__ikarus.frames, t: window.__ikarus.W.t, x: window.__ikarus.W.agents[0].x}));
    await page.waitForFunction(({f, t, x}) => { const E = window.__ikarus; return E.frames >= f + 5 && E.W.t >= t + 2 && E.W.agents[0].x !== x; }, start);
    const after = await view();
    assert.deepEqual(after.map((v, i) => Math.abs(v - before[i]) < 1e-6), after.map(() => true), 'the view moved while Auto rested: ' + before + ' / ' + after);
    assert.notEqual(await page.evaluate(() => window.__ikarus.W.agents[0].x), start.x, 'the agents keep circling');
    for (const mode of ['boss', 'project']) {
      await page.evaluate(() => {
        const {cam, W} = window.__ikarus, yaw = cam.yaw, plot = W.projects[0], machine = W.machines[0];
        const tracks = [plot, machine].map(o => ({o, points: []}));
        window.arc = 0;
        window.__ikarus.onDraw = () => {
          window.arc = Math.max(window.arc, Math.abs(cam.yaw - yaw));
          for (const {o, points} of tracks) if (o.vis > .2) points.push([o.x, o.y, o.z]);
        };
        window.motion = () => tracks.map(({points}) => points.some(p => Math.hypot(...p.map((v, i) => v - points[0][i])) > 1));
      });
      await page.locator('#controls [data-mode="' + mode + '"]').click();
      await page.waitForFunction(() => window.__ikarus.cs.rest && window.__ikarus.W.objs.every(o => !o.route));
      const motion = await page.evaluate(() => { window.__ikarus.onDraw = null; return [window.arc, ...window.motion()]; });
      assert.ok(motion[0] > .08, 'the camera should arc between Plot and Boss');
      assert.deepEqual(motion.slice(1), [true, true], 'a plot and a computer must travel in sight');
    }
    // The wheel zooms out only to one and a half times the fit.
    await page.mouse.move(640, 400);
    for (let i = 0; i < 30; i++) await page.mouse.wheel(0, 400);
    const wheelFrame = await page.evaluate(() => window.__ikarus.frames);
    await page.waitForFunction(f => window.__ikarus.frames >= f + 2, wheelFrame);
    const {dist, fit} = await page.evaluate(() => ({dist: window.__ikarus.cam.dist, fit: window.__ikarus.cs.goal.dist}));
    assert.ok(dist <= fit * 1.5 + 1 && dist >= fit * 1.2, `zoom out stops at 1.5 x the fit: ${dist} against ${fit}`);
    // A returning Auto starts slowly, accelerates and coasts into the exact fit.
    const path = await page.evaluate(async () => {
      const E = window.__ikarus, samples = [];
      E.cs.userUntil = E.now;
      do {
        for (const from = E.frames; E.frames === from;) await new Promise(requestAnimationFrame); // the page rests after a slow frame
        samples.push([E.cam.dist, E.now]);
      } while ((E.cs.manual || !E.cs.rest) && samples.length < 200);
      return samples;
    });
    const steps = path.slice(1).map(([v, t], i) => (path[i][0] - v) / (t - path[i][1])).filter(v => v > 0);
    assert.ok(steps[0] < Math.max(...steps) / 2 && steps.at(-1) < Math.max(...steps) / 2, 'Auto must ease at both ends');
    assert.ok(Math.abs(path.at(-1)[0] - fit) < .001, 'Auto must reach the exact fit');
    // A live request and its real reply share a record. Viewing either must never launch a second action.
    await page.evaluate(() => { const E = window.__ikarus; E.select(E.W.agents[0]); });
    assert.ok(await page.locator('#b-focus').isVisible(), 'agent card offers Focus even without an Orca link');
    await page.locator('#b-focus').click();
    assert.ok(await page.locator('#card').isHidden());
    await page.evaluate(() => {
      const W = window.__ikarus.W;
      const f = W.launch(W.sel, W.hubs.gpt, 'model', 'ask GPT', {noReturn:true});
      f.onArrive = () => W.launchBack(f.to, f.from, f.kc, f.rec);
    });
    await page.waitForFunction(() => document.getElementById('b-follow').textContent.includes('Request'));
    await page.waitForFunction(() => document.getElementById('b-follow').textContent.includes('Reply'));
    await page.keyboard.press('Escape');
    assert.ok(await page.locator('#b-follow').isHidden());
    await page.locator('#b-replay').click();
    const scrub = page.locator('#scrub');
    // Replay opens on the last action, which is the reply.
    await page.waitForFunction(() => window.__ikarus.historyView?.flights.some(f => f.back));
    await scrub.press('Home');
    assert.equal(await page.evaluate(() => window.__ikarus.historyView.flights.length), 0);
    await page.locator('#b-now').click();
    assert.deepEqual(await page.evaluate(() => [!!window.__ikarus.historyView, window.__ikarus.W.agents[0].cnt.model]), [false, 1]);
    // A hidden tab loses no orbit time: the orbit clock keeps the wall clock, so the agents stand where a reload would put them.
    const clockState = () => page.evaluate(() => { const E = window.__ikarus; return {skew: E.W.epoch + E.W.t - E.now, now: E.now, frames: E.frames}; });
    const beforeHide = await clockState();
    const hideAt = await page.evaluate(() => { Object.defineProperty(document, 'hidden', {configurable: true, get: () => true}); return performance.now(); });
    await page.waitForFunction(t0 => performance.now() - t0 >= 2000, hideAt);
    // A browser says when a page comes back, and only that starts the drawing loop again.
    const hiddenFrames = await page.evaluate(() => { const f = window.__ikarus.frames; delete document.hidden; document.dispatchEvent(new Event('visibilitychange')); return f; });
    await page.waitForFunction(f => window.__ikarus.frames > f, hiddenFrames);
    const afterHide = await clockState();
    assert.ok(afterHide.now - beforeHide.now >= 2, `hidden window did not advance wall time: ${afterHide.now - beforeHide.now} s`);
    assert.ok(Math.abs(afterHide.skew - beforeHide.skew) < .5, `the orbit clock lost ${beforeHide.skew - afterHide.skew} s while hidden`);
    assert.deepEqual(errors, []);
  } finally { await browser?.close(); await server.stop(); await rm(directory, {recursive: true}); }
});

test('one bot with many sessions fits on a phone and on a desktop: Boss shows the whole tree after every change without overlaps, and Plot spreads the crew', {timeout: 300000}, async t => {
  const directory = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-crowd-'))), live = new LiveState({host: 'spruce', senders: ['mac'], labels: {mac: 'Mac'}}), config = {host: '', origin: ''};
  const server = await viewer(directory, live, config);
  const bot = (name, extra = {}) => ({id: 'mac:bot:' + name, host: 'mac', name, tool: 'Claude Code', role: 'bot', status: 'connected', plot: 'bots', turn: 'open', manager: 'Bobbin', managerHost: 'mac', ...extra});
  const worker = (name, plot, manager, turn = 'open') => ({id: 'mac:term-' + name, host: 'mac', name, tool: 'Claude Code', status: 'connected', plot, turn, manager, managerHost: 'mac'});
  // One bot with nine sessions beside smaller teams.
  const fleet = (crew, turn = 'open') => [bot('Bobbin', {role: 'dispatcher', manager: undefined, managerHost: undefined}), bot('Arlo'), bot('Emery'), bot('Kim'),
    ...Array.from({length: crew}, (_, i) => worker('self-' + i, 'self', 'Emery')), worker('hs-0', 'hollow', 'Arlo', turn), worker('hs-1', 'hollow', 'Arlo'), ...['kelp', 'oak', 'hazel', 'birch', 'personal'].map((plot, i) => worker('k-' + i, plot, 'Kim'))];
  let sequence = 0;
  const publish = async (crew, turn = 'open') => { await publishSnapshot(directory, {version: SNAPSHOT_VERSION, epoch: 'crowd', sequence: sequence++, aliases: {}, contexts: [], events: [], sessions: fleet(crew, turn),
    host: {id: 'mac', status: 'live', sampledAt: new Date().toISOString(), sources: {terminals: true, runs: true, inbox: true}}}); await new Promise(resolve => setTimeout(resolve, 2)); await server.sync(); };
  let browser;
  try {
    browser = await chromium.launch({headless: true});
    for (const viewport of [{width: 390, height: 844}, {width: 1280, height: 800}]) {
      const phone = viewport.width < 600, where = phone ? 'on a phone' : 'on a desktop';
      const open = async () => { await publish(9); const page = await browser.newPage({viewport, isMobile: phone, hasTouch: phone}), errors = []; page.setDefaultTimeout(120000);
        await page.addInitScript(() => { window.__stateMessages = 0; const add = EventSource.prototype.addEventListener;
          EventSource.prototype.addEventListener = function (type, listener, ...rest) {
            if (type === 'state' && typeof listener === 'function')
              return add.call(this, type, function (...a) { try { return listener.apply(this, a); } finally { window.__stateMessages++; } }, ...rest);
            return add.call(this, type, listener, ...rest); }; });
        page.on('pageerror', error => errors.push(error.message)); page.on('console', message => { if (message.type() === 'error') errors.push(message.text()); });
        await page.goto(config.origin + '/');
        await page.waitForFunction(() => window.__ikarus?.frames > 2);
        await page.evaluate(() => { const {R} = window.__ikarus, {gl} = R; R.end = () => { gl.bindFramebuffer(gl.FRAMEBUFFER, null); gl.clear(gl.COLOR_BUFFER_BIT); }; });
        return {page, errors}; };
      // The screen place and disc radius in pixels of every agent at its target place.
      const discs = page => page.evaluate(() => { const {W, cam} = window.__ikarus; cam.update(cam.w, cam.h); const r = cam.right;
        return W.agents.map(a => { const o = cam.project(a.tx, a.ty, a.tz), e = cam.project(a.tx + r[0] * a.r, a.ty + r[1] * a.r, a.tz + r[2] * a.r); return {name: a.name, x: o.x, y: o.y, r: Math.hypot(e.x - o.x, e.y - o.y)}; }); });
      // A new snapshot lays out on a later frame, so the check waits a few frames after the count changed, then for the camera to come home, the tree to stand and the glide of a changed window to end.
      const settled = async (page, n) => { await page.waitForFunction(n => window.__ikarus.W.agents.length === n, n); const f = await page.evaluate(() => window.__ikarus.frames);
        await page.waitForFunction(f => { const {W, cs, frames} = window.__ikarus; return frames > f + 5 && !cs.home && W.agents.every(a => a.anchor || Math.hypot(a.x - a.tx, a.y - a.ty, a.z - a.tz) < .05); }, f); await cameraStill(page); };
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
        const publishStateAndWait = async (crew, turn) => {
          const before = await page.evaluate(() => window.__stateMessages);
          await publish(crew, turn);
          await page.waitForFunction(n => window.__stateMessages > n, before);
          const f = await page.evaluate(() => window.__ikarus.frames);
          await page.waitForFunction(count => window.__ikarus.frames > count + 1, f);
        };
        // A full state snapshot with the same Boss tree must not trigger a redundant cs.home refly.
        await publishStateAndWait(9, 'quiet');
        assert.equal(await page.evaluate(() => window.__ikarus.cs.home), false, 'unchanged Boss snapshot must not retrigger cs.home');
        // A changed tree flies the camera to it again: a tenth session joins the bot.
        await page.evaluate(() => { window.__ikarus.cam.tx += 60; }); await publish(10); await tree(21, 'the changed tree');
        // A turned phone lays the tree out anew, and the camera flies to it again (even after manual drag/zoom); an unchanged tree snapshot after rotation does not refly.
        if (phone) {
          await page.mouse.move(195, 420); await page.mouse.down(); await page.mouse.move(265, 370, {steps: 5}); await page.mouse.up();
          await page.mouse.wheel(0, -180);
          await page.setViewportSize({width: 844, height: 390}); await tree(21, 'a landscape phone');
          await publishStateAndWait(10, 'quiet');
          assert.equal(await page.evaluate(() => window.__ikarus.cs.home), false, 'unchanged snapshot after rotation must not retrigger cs.home');
          await page.setViewportSize(viewport); await tree(21, 'the phone turned back');
        }
        assert.deepEqual(errors, []); await page.close(); });
      await t.test(`Plot ${where}`, async () => { const {page, errors} = await open(); await settled(page, 20); await page.waitForFunction(() => window.__ikarus.cs.rest === true);
        inside(await discs(page), 'Plot');
        // The crew of nine spreads: at 120 fixed wall times its agents stand on average more than one disc width from their nearest neighbour. The fixed times keep the result off the clock.
        const spread = await page.evaluate(orbit => { const {W, cam} = window.__ikarus, t0 = W.t, r = cam.right, self = W.agents.filter(a => a.project?.name === 'self'); let sum = 0;
          for (let k = 0; k < 120; k++) { W.t = 1.8e9 + k * 7.3 - W.epoch; W.place(orbit, false);
            const at = self.map(a => { const o = cam.project(a.tx, a.ty, a.tz), e = cam.project(a.tx + r[0] * a.r, a.ty + r[1] * a.r, a.tz + r[2] * a.r); return {x: o.x, y: o.y, r: Math.hypot(e.x - o.x, e.y - o.y)}; });
            sum += at.map(a => Math.min(...at.filter(b => b !== a).map(b => Math.hypot(a.x - b.x, a.y - b.y))) / (2 * a.r)).reduce((s, v) => s + v, 0) / at.length; }
          W.t = t0; return sum / 120; }, makeMix().orbit);
        assert.ok(spread > 1.1, `the crew of nine bunches up in Plot ${where}: ${spread.toFixed(2)} disc widths apart`);
        if (phone) {
          // Use a fixed orbit time so the plot cannot hide the worker under the future Focus button.
          const [x, y] = await page.evaluate(() => {
            const {W, cam, cs, select} = window.__ikarus, a = W.agents.find(o => o.name === 'self-0');
            W.epoch = 1.8e9 - W.t;
            W.place(window.__ikarus.THEME.orbit, false);
            for (const o of W.agents) { o.x = o.tx; o.y = o.ty; o.z = o.tz; }
            select(a);
            const box = document.getElementById('b-focus').getBoundingClientRect();
            const x = box.x + box.width / 2, y = box.y + box.height / 2;
            select(null, {fly: false}); cs.auto = false; cs.manual = true;
            cam.dist = 24; cam.tx = a.x; cam.ty = a.y; cam.tz = a.z; cam.update(innerWidth, innerHeight);
            const p = cam.project(a.x, a.y, a.z);
            for (const [i, k] of ['tx', 'ty', 'tz'].entries()) cam[k] += ((p.x - x) * cam.right[i] + (y - p.y) * cam.up[i]) / p.s;
            cam.update(innerWidth, innerHeight);
            return [x, y];
          });
          await page.touchscreen.tap(x, y);
          assert.ok(await page.locator('#card').isVisible(), 'one tap opens the card without activating Focus');
          assert.equal(await page.evaluate(() => window.__ikarus.W.sel?.name), 'self-0');
          await tapped(page, () => page.locator('#b-focus').tap());
          assert.ok(await page.locator('#b-follow').isVisible(), 'a separate tap starts Focus');
          await tapped(page, () => page.locator('#b-replay').tap());
          const scrub = page.locator('#scrub'), track = await scrub.boundingBox();
          for (const fraction of [.25, .75]) {
            await page.touchscreen.tap(track.x + track.width * fraction, track.y + track.height / 2);
            await page.waitForFunction(at => Math.abs((document.getElementById('scrub').valueAsNumber + 30) / 30 - at) < .1, fraction, {timeout: 20000}); // a tap on the track seeks
            const seconds = Number(await scrub.inputValue());
            const fill = await scrub.evaluate(el => Number.parseFloat(el.style.getPropertyValue('--p')));
            assert.ok(Math.abs(fill - (seconds + 30) / 30 * 100) < .01, 'the fill must match the selected time');
            assert.equal(await page.locator('#ago').textContent(), 'Replay  −' + (-seconds).toFixed(1) + 's');
          }
        }
        assert.deepEqual(errors, []); await page.close(); });
    }
  } finally { await browser?.close(); await server.stop(); await rm(directory, {recursive: true}); }
});
