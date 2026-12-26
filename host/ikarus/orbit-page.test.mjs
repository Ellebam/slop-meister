import test from 'node:test';
import assert from 'node:assert/strict';
import {mkdtemp, rm, realpath} from 'node:fs/promises';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {chromium} from '../node_modules/@playwright/test/index.mjs';
import {viewer} from '../../fixtures/ikarus/viewer.mjs';
import {LiveState} from './live-state.mjs';
import {publishSnapshot, SNAPSHOT_VERSION} from './snapshot.mjs';

// Below the 360 s of the runner, so a hang ends here with the name of its step.
const LIMIT_MS = 240000;

// A one-pixel PNG for the icon of a bot with crew.
const PIXEL = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==';

test('agents circle their plot slowly and stay tappable, a bot with crew sits with it, and reduced motion holds every agent at its start, on a desktop and on a phone', async () => {
  const directory = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-orbit-'))), live = new LiveState({host: 'spruce', senders: ['mac'], labels: {mac: 'Mac'}}), config = {host: '', origin: ''}, now = Date.now();
  const worker = (name, extra) => ({id: 'mac:term-' + name, host: 'mac', name, tool: 'Claude Code', status: 'connected', plot: 'fixture', ...extra});
  const bot = (name, extra) => ({id: 'mac:bot:' + name, host: 'mac', name, tool: 'Codex', role: 'bot', status: 'connected', plot: 'bots', ...extra});
  const crew = {manager: 'Arlo', managerHost: 'mac'}, boss = {manager: 'Bobbin', managerHost: 'mac'};
  let browser, server, step = 'start the viewer', limit;
  const run = async () => { try {
    server = await viewer(directory, live, config);
    await publishSnapshot(directory, {version: SNAPSHOT_VERSION, epoch: 'orbit', sequence: 0, aliases: {}, contexts: [], events: [],
      sessions: [bot('Bobbin', {role: 'dispatcher'}), bot('Arlo', {...boss, icon: PIXEL}), bot('Idle', boss), worker('w1', crew), worker('w2', crew), worker('w3', crew),
        worker('lead', {role: 'manager', plot: 'other'}), worker('lw', {plot: 'other', manager: 'lead', managerHost: 'mac'})],
      host: {id: 'mac', status: 'live', sampledAt: new Date(now).toISOString(), sources: {terminals: true, runs: true, inbox: true}}});
    await new Promise(resolve => setTimeout(resolve, 2)); await server.sync();
    step = 'start the browser'; browser = await chromium.launch({headless: true});
    const open = async (layout, viewport, hasTouch, reducedMotion) => {
      step = `${layout}, motion ${reducedMotion}: load the page`;
      const page = await browser.newPage({viewport, hasTouch, reducedMotion}), errors = []; page.setDefaultTimeout(120000);
      page.on('pageerror', error => errors.push(error.message)); page.on('console', message => { if (message.type() === 'error') errors.push(message.text()); });
      await page.goto(config.origin + '/');
      // Clear the slow software-WebGL 3D layer as soon as the first frame renders, before waiting for orbit settle.
      step = `${layout}, motion ${reducedMotion}: draw the first frame`;
      await page.waitForFunction(() => window.__ikarus?.frames > 0 && window.__ikarus?.R?.gl);
      await page.evaluate(() => { const {R} = window.__ikarus, {gl} = R; R.end = () => { gl.bindFramebuffer(gl.FRAMEBUFFER, null); gl.clear(gl.COLOR_BUFFER_BIT); }; });
      // The fixture is settled when every agent and plot has reached its place and frames advance.
      step = `${layout}, motion ${reducedMotion}: every agent reaches its place`;
      await page.waitForFunction(() => { const E = window.__ikarus; return E && E.W.agents.length === 8 && E.frames > 60 && E.W.objs.every(o => Math.hypot(o.x - o.tx, o.y - o.ty, o.z - o.tz) < .3); });
      return {page, errors};
    };
    // Each agent's place around its plot core, which a glide of the plot cannot fake.
    const around = page => page.evaluate(() => Object.fromEntries(window.__ikarus.W.agents.map(a => [a.name, [a.tx - a.anchor.x, a.ty - a.anchor.y, a.tz - a.anchor.z]])));
    const gap = (a, b) => Object.keys(a).map(name => Math.hypot(...a[name].map((v, i) => v - b[name][i])));
    const SEATS = {Bobbin: 'bots', Arlo: 'fixture', Idle: 'bots', w1: 'fixture', w2: 'fixture', w3: 'fixture', lead: 'other', lw: 'other'};
    for (const [layout, viewport] of [['desktop', {width: 1280, height: 800}], ['phone', {width: 390, height: 844}]]) {
      // Reduced motion: frames advance, and no agent leaves its start.
      const still = await open(layout, viewport, layout === 'phone', 'reduce');
      step = `${layout}: reduced motion holds still`;
      assert.equal(await still.page.evaluate(() => window.__ikarus.reduce), true);
      const held = await around(still.page), frames = await still.page.evaluate(() => window.__ikarus.frames);
      await still.page.waitForFunction(count => window.__ikarus.frames > count + 30, frames);
      assert.ok(Math.max(...gap(held, await around(still.page))) < 1e-6, `${layout} reduced motion holds still`);
      assert.deepEqual(still.errors, []); await still.page.close();

      const {page, errors} = await open(layout, viewport, layout === 'phone', 'no-preference');
      step = `${layout}: the agents circle for 3 s`;
      assert.deepEqual(await page.evaluate(() => Object.fromEntries(window.__ikarus.W.agents.map(a => [a.name, a.anchor.name]))), SEATS);
      // The bot with crew leads its group, and the bot without crew stays in the bot corner.
      assert.equal(await page.evaluate(() => window.__ikarus.W.projects.every(p => p.name !== 'bots' || p.tvis === 1)), true);
      // The agents move, slowly: at most 1.1 units a second, and some distance in three seconds.
      const first = await around(page); await page.waitForTimeout(3000); const second = await around(page);
      for (const [index, moved] of gap(first, second).entries()) assert.ok(moved > .05 && moved < 3.3, `${layout} ${Object.keys(first)[index]} moved ${moved} in 3 s`);
      // The orbit planes of the crew span a volume. A plane does not depend on the clock, but the places on it do, so the check reads each plane's normal.
      const normals = await page.evaluate(() => ['w1', 'w2', 'w3'].map(name => { const a = window.__ikarus.W.agents.find(x => x.name === name), s = Math.sin(a.otilt);
        return [s * Math.sin(a.onode), -Math.cos(a.otilt), s * Math.cos(a.onode)]; })), [a, b, c] = normals;
      assert.ok(Math.abs(a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0])) > .1, `${layout} the crew lies on one plane`);
      // Tap moving agents at two orbit phases. The camera stops and looks at the crew's plot from close. An object that is nearer than the target, or smaller at the same depth, may take the tap by the tap rule, and so may an object within 12 px. Before each tap the orbit clock moves on, a whole step at a time, to a moment where no such object covers the target.
      const crew = ['Arlo', 'w1', 'w2', 'w3'];
      step = `${layout}: turn the camera to the crew`;
      await page.evaluate(() => { const E = window.__ikarus, c = E.W.objs.find(x => x.type === 'project' && x.name === 'fixture'); E.cs.auto = false; E.cs.rest = false; E.cam.tx = c.x; E.cam.ty = c.y; E.cam.tz = c.z; E.cam.dist = 40;
        const taken = (o, p) => E.W.objs.some(x => { if (x === o || x.vis < .5) return false; const q = E.cam.project(x.x, x.y, x.z); if (!q) return false; const d = Math.hypot(q.x - p.x, q.y - p.y);
          return d < 12 || (d < x.r * q.s * 1.2 && (q.w * 1.01 < p.w || (q.w <= p.w * 1.01 && (x.r < o.r || (x.r === o.r && q.w < p.w))))); });
        const read = name => { const o = E.W.agents.find(x => x.name === name), p = E.cam.project(o.x, o.y, o.z); if (!p) return {free: false}; /* behind the camera */ return {x: p.x, y: p.y, free: !taken(o, p) && p.x > 20 && p.x < innerWidth - 20 && p.y > 90 && p.y < innerHeight - 120}; };
        // A step moves the clock and places every agent on its orbit at once, so the search needs no frames.
        window.__seek = name => { for (let step = 0; step < 80; step++) { const at = read(name); if (at.free) return at;
          E.W.epoch += 37; E.W.place(E.THEME.orbit === undefined ? 1 : E.THEME.orbit, false); for (const a of E.W.agents) { a.x = a.tx; a.y = a.ty; a.z = a.tz; } } return null; }; });
      const cdp = layout === 'phone' ? await page.context().newCDPSession(page) : null;
      // Closing a card lets the camera glide back, so each try waits until the view stands still.
      const settle = async () => { const core = () => page.evaluate(() => { const E = window.__ikarus, o = E.W.core; return E.cam.project(o.x, o.y, o.z); });
        let point = await core(); for (let last = null; !last || Math.hypot(point.x - last.x, point.y - last.y) > .5; ) { last = point; await page.waitForTimeout(250); point = await core(); } };
      // The agent keeps orbiting and the page loads slowly, so each try reads the target again. A miss in every try fails the check.
      const tap = async (name, phase) => {
        for (let attempt = 0; attempt < 3; attempt++) {
          const mark = doing => { step = `${layout}, phase ${phase}, try ${attempt + 1} on ${name}: ${doing}`; };
          mark('wait until the camera stands still'); await settle();
          mark('find a free place');
          const at = await page.evaluate(name => window.__seek(name), name);
          if (!at) return name;
          mark('tap and wait for its card');
          if (cdp) { await cdp.send('Input.dispatchTouchEvent', {type: 'touchStart', touchPoints: [{x: at.x, y: at.y, id: 0}]}); await cdp.send('Input.dispatchTouchEvent', {type: 'touchEnd', touchPoints: []}); } else await page.mouse.click(at.x, at.y);
          const opened = await page.waitForFunction(name => document.getElementById('card-title').textContent === name, name, {timeout: 15000}).then(() => true, () => false);
          // A tap that hit another agent left that card open, and the camera follows its moving agent without end. So a miss closes the card too.
          mark('close the card'); if (await page.locator('#card').isVisible()) await page.locator('#card-close').click();
          if (opened) return '';
        }
        throw new Error(`a tap on ${name} did not open its card in three tries`); };
      for (const phase of [0, 1]) {
        let tapped = 0; const left = [];
        for (const name of crew) { const why = await tap(name, phase); if (why) left.push(why); else tapped++; }
        assert.ok(tapped >= 3, `${layout} phase ${phase}: only ${tapped} agents could be tapped, never free of other objects: ${left.join(' ')}`);
        await page.evaluate(() => { window.__ikarus.W.epoch += 211; });
      }
      assert.deepEqual(errors, []); step = `${layout}: close the page`; await page.close();
    }
  } finally { step += ', then close the browser and the viewer'; await browser?.close(); await server?.stop(); await rm(directory, {recursive: true}); } };
  // The limit names the step first. Closing the browser then ends whatever still waits for a page.
  const late = new Promise((_, reject) => { limit = setTimeout(() => { reject(new Error(`no end within ${LIMIT_MS / 1000} s, last step: ${step}`)); browser?.close().catch(() => {}); }, LIMIT_MS); });
  try { await Promise.race([run(), late]); } finally { clearTimeout(limit); }
});
