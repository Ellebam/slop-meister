// The flying lights on the real page: each one is drawn alone and its pixels are read, so the test sees what a person sees. All sizes are pixels of the page, not of the screen.
import test from 'node:test';
import assert from 'node:assert/strict';
import {clearSoftware3d, launchBrowser, startIkarus} from './decisions-board.fixture.mjs';

// The visible width that no light may fall under: the head with its glow, and the tail `behind` pixels after the head, where the glow has ended.
const LEAST = {big: {head: 20, tail: 7, behind: 24}, out: {head: 15, tail: 5, behind: 17}, back: {head: 10, tail: 3, behind: 12}};
const PLOTS = ['atlas', 'harbor', 'lumen', 'quill', 'tundra', 'meadow', 'basil', 'cedar', 'delta'];
const sessions = Array.from({length: 36}, (_, i) => ({id: 'mac:term-' + i, host: 'mac', name: `${PLOTS[i % 9]}-${i}`, tool: 'Codex', status: 'connected', plot: PLOTS[i % 9], turn: 'open'}));

const lights = page => page.evaluate(LEAST => {
  const E = window.__ikarus, {R, C, cam, THEME} = E, gl = R.gl, rows = [];
  // Planets circle, so the two ends stand still before the camera instead: 40 units apart, which is a usual way on a phone.
  const end = (x, y) => ({x: cam.tx + cam.right[0] * x + cam.up[0] * y, y: cam.ty + cam.right[1] * x + cam.up[1] * y, z: cam.tz + cam.right[2] * x + cam.up[2] * y}), a = end(-18, -8), b = end(18, 9);
  const hue = ([r, g, b]) => { const top = Math.max(r, g, b), d = top - Math.min(r, g, b) || 1e-6; return {hue: ((top === r ? (g - b) / d : top === g ? 2 + (b - r) / d : 4 + (r - g) / d) * 60 + 360) % 360, full: d / top}; };
  THEME.look.grain = 0;
  for (const far of [1, 2.5]) {
    cam.dist *= far; cam.update(innerWidth, innerHeight);
    const w = gl.canvas.width, h = gl.canvas.height, d = w / innerWidth, dark = new Uint8Array(w * h * 4), now = new Uint8Array(w * h * 4);
    const draw = (into, fn) => { R.begin(); fn(); E.drawLights(cam, THEME.look, 0); gl.readPixels(0, 0, w, h, gl.RGBA, gl.UNSIGNED_BYTE, into); };
    draw(dark, () => {});
    const spot = (x, y) => ((h - 1 - Math.round(y * d)) * w + Math.round(x * d)) * 4;
    for (const [kind, kc] of [['big', 'model'], ['out', 'model'], ['out', 'files'], ['out', 'run'], ['out', 'world'], ['out', 'talk'], ['back', 'model']]) {
      const f = {from: kind === 'back' ? b : a, to: kind === 'back' ? a : b, kc, seed: .5, seed2: .2, hero: kind === 'big', back: kind === 'back'}, k = .75;
      const at = share => { const p = E.pos(f, share), q = cam.project(p[0], p[1], p[2]); return [q.x, q.y]; };
      const head = at(k); let tail = k; while (tail > 0 && Math.hypot(at(tail)[0] - head[0], at(tail)[1] - head[1]) < LEAST[kind].behind) tail -= .002;
      const wide = share => { const p = at(share), u = at(share - .02), v = at(share + .02), l = Math.hypot(v[0] - u[0], v[1] - u[1]), nx = -(v[1] - u[1]) / l, ny = (v[0] - u[0]) / l; let n = 0;
        for (let s = -50; s <= 50; s += .25) { const i = spot(p[0] + nx * s, p[1] + ny * s); if (Math.max(now[i] - dark[i], now[i + 1] - dark[i + 1], now[i + 2] - dark[i + 2]) > 40) n += .25; } return n; };
      // three other lights first on the same way: where lights meet the last one keeps its colour
      const others = ['world', 'run', 'talk'].filter(x => x !== kc).map(x => ({...f, kc: x}));
      draw(now, () => { for (const o of others) THEME.flight(E, o, k); THEME.flight(E, f, k); });
      const q = at(tail), i = spot(q[0], q[1]), seen = hue([now[i], now[i + 1], now[i + 2]]), legend = hue(C[kc]), off = Math.abs(seen.hue - legend.hue);
      draw(now, () => THEME.flight(E, f, k));
      rows.push({name: `${kind} ${kc}, distance ${far}`, kind, head: wide(k), tail: wide(tail), off: Math.min(off, 360 - off), full: seen.full / legend.full});
    }
    // Two lights on ways that cross, with their heads past the crossing: the colour there is still one of the two.
    for (const [under, over] of [['files', 'run'], ['run', 'files'], ['world', 'talk'], ['talk', 'model']]) for (const past of [.07, .13, .18]) {
      const F = {from: a, to: b, kc: under, seed: .5, seed2: .2}, G = {from: end(-18, 9), to: end(18, -8), kc: over, seed: .5, seed2: .2}; let best = {far: 1e9};
      for (let i = 5; i < 80; i++) for (let j = 5; j < 80; j++) { const v = E.pos(F, i / 100), p = cam.project(v[0], v[1], v[2]), x = p.x, y = p.y, u = E.pos(G, j / 100), q = cam.project(u[0], u[1], u[2]), far = Math.hypot(x - q.x, y - q.y); if (far < best.far) best = {far, i: i / 100, j: j / 100, x, y}; }
      draw(now, () => { THEME.flight(E, F, best.i + past); THEME.flight(E, G, best.j + past); });
      const o = spot(best.x, best.y), seen = hue([now[o], now[o + 1], now[o + 2]]), [near] = [under, over].map(k => { const l = hue(C[k]), off = Math.abs(seen.hue - l.hue); return {off: Math.min(off, 360 - off), full: seen.full / l.full}; }).sort((x, y) => x.off - y.off);
      rows.push({name: `${under} under ${over}, ${past} past the crossing, distance ${far}`, kind: 'out', head: LEAST.out.head, tail: LEAST.out.tail, ...near});
    }
  }
  return rows;
}, LEAST);

test('every flying light keeps a visible head and tail in its own colour, with many planets, far away and on a phone', {timeout: 240000}, async () => {
  const browser = await launchBrowser(), ikarus = await startIkarus({browser, sessions});
  try {
    for (const [width, height, deviceScaleFactor] of [[390, 844, 2], [390, 844, 1], [1440, 900, 1]]) {
      const context = await browser.newContext({viewport: {width, height}, deviceScaleFactor}), page = await context.newPage(), errors = []; page.setDefaultTimeout(60000); page.on('pageerror', error => errors.push(error.message));
      await page.goto(ikarus.origin + '/#hq'); await page.waitForFunction(() => window.__ikarus?.frames > 2); await page.evaluate(() => { window.__ikarus.drawLights = window.__ikarus.R.end; }); await clearSoftware3d(page); await page.waitForFunction(() => window.__ikarus.W.agents.length === 37 && window.__ikarus.W.objs.every(o => !o.route) && window.__ikarus.cs.rest);
      const rows = await lights(page), thin = rows.filter(r => r.head < LEAST[r.kind].head || r.tail < LEAST[r.kind].tail).map(r => `${r.name}: head ${r.head} px, tail ${r.tail} px`);
      assert.deepEqual(thin, [], `at ${width} px, density ${deviceScaleFactor}, these lights are too thin`);
      assert.deepEqual(rows.filter(r => r.off > 25 || r.full < .5).map(r => `${r.name}: ${r.off.toFixed(0)} degrees off, ${r.full.toFixed(2)} of the colour`), [], `at ${width} px, density ${deviceScaleFactor}, these tails lose their colour`);
      assert.deepEqual(errors, []); await context.close();
    }
  } finally { await browser.close(); await ikarus.stop(); }
});
