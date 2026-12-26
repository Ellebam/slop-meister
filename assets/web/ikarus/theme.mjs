// Ikarus page, the theme: agents are particle clouds with swimming lights, and every other object has its own crystal form.
// An agent that needs the operator trembles and lights up. Every agent has a progress bar and every project a ticket bar.
import {TAU, sin, cos, min, max, sqrt, floor, exp, PI, hypot, clamp, lerp, easeIO, mulberry, hex} from './gl.mjs';

// The flying lights. Each size is [in the scene, least pixels of the page]. The way out is stronger than the way back, and a big one carries its label.
export const LIGHT = {
  big: {gain: 1, glow: [2.2, 20], head: [.6, 10], tail: [.6, 12], span: [.36, 90], parts: 16, spark: [.5, 6], sparks: 9},
  out: {gain: .92, glow: [1.5, 14], head: [.45, 7.5], tail: [.44, 8.5], span: [.28, 60], parts: 12, spark: [.4, 4.5], sparks: 6},
  back: {gain: .78, glow: [1, 10], head: [.32, 5.5], tail: [.3, 6], span: [.22, 40], parts: 10, spark: [.3, 3.5], sparks: 3},
};

export function makeMix() {
  const stars = [], motes = [], haze = [], puffs = [], WHITE = [1, 1, 1], TINT = ['#2fe0cf', '#ff7fc0', '#9d8bff', '#ffb45e', '#5fa8ff'].map(hex);
  const VB = new Float32Array(36), VT = new Float32Array(36), ICO = [], IE = [];
  const LIT = {}, DC = [0, 0, 0], Q = [0, 0, 0], KEYS = ['files', 'run', 'model', 'talk', 'world', 'you'];
  // a point on a circle that faces the viewer, `h` higher on the screen
  const bb = (E, X, Y, Z, an, d, h) => { const R = E.cam.right, U = E.cam.up, s = sin(an) * d, c = cos(an) * d + (h || 0); Q[0] = X + R[0] * s + U[0] * c; Q[1] = Y + R[1] * s + U[1] * c; Q[2] = Z + R[2] * s + U[2] * c; return Q; };
  // The light curve of the picture pales a strong colour. This light lies halfway to the one that leaves the curve as the colour of the legend, so a tail is neither pale nor too deep.
  const lit = (E, kc) => LIT[kc] ||= E.C[kc].map(v => (v - Math.log(1 - .93 * v) / E.THEME.look.expo) / 2);
  const hash = (i, s) => { const v = sin(i * 127.1 + s * 311.7) * 43758.5453; return v - floor(v); };
  // The face bisector points out from the ring centre. In additive light the far side must contribute less.
  function facet(cam, a, b, x, y, z, rad) {
    const u = cam.up, r = cam.right, dx = (VT[a] + VT[b] - 2 * x) / rad, dy = (VT[a + 1] + VT[b + 1] - 2 * y) / rad, dz = (VT[a + 2] + VT[b + 2] - 2 * z) / rad;
    const front = (dz * r[0] - dx * r[2]) * u[1] + dy * (r[2] * u[0] - r[0] * u[2]);
    const key = .55 * front - .7 * (dx * r[0] + dz * r[2]) + .46 * (dx * u[0] + dy * u[1] + dz * u[2]);
    return (.18 + .82 * clamp(front + .6, 0, 1)) * (.42 + .65 * max(0, key));
  }
  // a prism with a pointed tip, from a base point along a direction
  function shard(E, bx, by, bz, dx, dy, dz, len, rad, c, aE, aF, spin, n) {
    let ux = dy, uy = -dx, l = hypot(ux, uy); if (l < .01) { ux = 1; uy = 0; l = 1; } ux /= l; uy /= l;
    const vx = -dz * uy, vy = dz * ux, vz = dx * uy - dy * ux, h1 = len * .74, R = E.R, tx = bx + dx * len, ty = by + dy * len, tz = bz + dz * len;
    for (let i = 0; i < n; i++) { const a = spin + i / n * TAU, ca = cos(a), sa = sin(a), ox = ux * ca + vx * sa, oy = uy * ca + vy * sa, oz = vz * sa, j = i * 3;
      VB[j] = bx + ox * rad * .7; VB[j + 1] = by + oy * rad * .7; VB[j + 2] = bz + oz * rad * .7; VT[j] = bx + dx * h1 + ox * rad; VT[j + 1] = by + dy * h1 + oy * rad; VT[j + 2] = bz + dz * h1 + oz * rad; }
    for (let i = 0; i < n; i++) { const a = i * 3, b = ((i + 1) % n) * 3;
      const light = facet(E.cam, a, b, bx + dx * h1, by + dy * h1, bz + dz * h1, rad), edge = aE * (.32 + .65 * light);
      E.seg(VB[a], VB[a + 1], VB[a + 2], VT[a], VT[a + 1], VT[a + 2], -1, c, edge * .6, edge); E.seg(VT[a], VT[a + 1], VT[a + 2], VT[b], VT[b + 1], VT[b + 2], -1, c, edge, edge); E.seg(VT[a], VT[a + 1], VT[a + 2], tx, ty, tz, -1, c, edge, edge);
      if (aF > 0) { const f = aF * light, r = c[0], g = c[1], q = c[2];
        R.tri(VB[a], VB[a + 1], VB[a + 2], r, g, q, f * .5); R.tri(VB[b], VB[b + 1], VB[b + 2], r, g, q, f * .5); R.tri(VT[b], VT[b + 1], VT[b + 2], r, g, q, f);
        R.tri(VB[a], VB[a + 1], VB[a + 2], r, g, q, f * .5); R.tri(VT[b], VT[b + 1], VT[b + 2], r, g, q, f); R.tri(VT[a], VT[a + 1], VT[a + 2], r, g, q, f);
        R.tri(VT[a], VT[a + 1], VT[a + 2], r, g, q, f); R.tri(VT[b], VT[b + 1], VT[b + 2], r, g, q, f); R.tri(tx, ty, tz, r, g, q, f * 1.6); } } }
  // a gem: a ring of corners with a tip above and below
  function gem(E, x, y, z, hUp, hDn, rad, c, aE, aF, spin, n) { const R = E.R, r = c[0], g = c[1], q = c[2];
    for (let i = 0; i < n; i++) { const a = spin + i / n * TAU, j = i * 3; VT[j] = x + cos(a) * rad; VT[j + 1] = y; VT[j + 2] = z + sin(a) * rad; }
    for (let i = 0; i < n; i++) { const a = i * 3, b = ((i + 1) % n) * 3, light = facet(E.cam, a, b, x, y, z, rad), edge = aE * (.32 + .65 * light), f = aF * light;
      E.seg(VT[a], VT[a + 1], VT[a + 2], VT[b], VT[b + 1], VT[b + 2], -1, c, edge, edge); E.seg(VT[a], VT[a + 1], VT[a + 2], x, y + hUp, z, -1, c, edge, edge); E.seg(VT[a], VT[a + 1], VT[a + 2], x, y - hDn, z, -1, c, edge * .8, edge * .5);
      if (aF > 0) { R.tri(VT[a], VT[a + 1], VT[a + 2], r, g, q, f); R.tri(VT[b], VT[b + 1], VT[b + 2], r, g, q, f); R.tri(x, y + hUp, z, r, g, q, f * 1.6);
        R.tri(VT[a], VT[a + 1], VT[a + 2], r, g, q, f * .6); R.tri(VT[b], VT[b + 1], VT[b + 2], r, g, q, f * .6); R.tri(x, y - hDn, z, r, g, q, f * .3); } } }
  // a quartz cluster with one shard per ticket. A finished ticket is a lit shard.
  function cluster(E, o, c, n, doneF, len, rad, A) { const sp = E.ta * .09 + o.seed * 6;
    for (let i = 0; i < n; i++) { const a = i * 2.39996 + sp, tilt = .12 + (.74 + .22 * (o.idx % 3)) * sqrt(i / n), up = i % 3 === 2 ? -1 : 1, st = sin(tilt), f = clamp(doneF - i, 0, 1), L = len * (1 - .5 * i / n) * (up < 0 ? .62 : 1) * (.85 + .3 * sin(i * 5.3 + o.seed * 9));
      shard(E, o.x, o.y, o.z, st * cos(a), cos(tilt) * up, st * sin(a), L, rad, c, (.22 + .58 * f) * A, f * .05 * A, a, 6);
      if (f >= 1) E.sp(o.x + st * cos(a) * L, o.y + cos(tilt) * up * L, o.z + st * sin(a) * L, rad * 1.1, c, (.3 + .25 * sin(E.ta * 2 + i * 2)) * A, 2); } }
  // a bar that always faces the viewer: n cells, `fill` of them lit. One cell is a plain progress bar.
  function bar(E, x, y, z, half, n, fill, c, cOpen, px, A) { const R = E.cam.right, gap = n > 1 ? .16 : 0, w = 2 * half / n;
    for (let i = 0; i < n; i++) { const u0 = -half + (i + gap / 2) * w, u1 = u0 + w * (1 - gap), f = clamp(fill - i, 0, 1), ax = x + R[0] * u0, az = z + R[2] * u0;
      E.seg(ax, y, az, x + R[0] * u1, y, z + R[2] * u1, -px, cOpen, .2 * A, .2 * A);
      if (f > 0) { const u = u0 + (u1 - u0) * f; E.seg(ax, y, az, x + R[0] * u, y, z + R[2] * u, -px, c, .95 * A, .95 * A); } } }
  // every computer and every service is the same upright block
  const block = (E, o, c, A) => shard(E, o.x, o.y - o.r * 1.35, o.z, 0, 1, 0, o.r * 2.9, o.r * .92, c, .9 * A, .13 * A, E.ta * .1 + .5, 4);
  // Without fresh data only a dashed outline stays, in the plain grey, without light and without a face.
  const PENT = [[-.64, -1.2, 4], [.64, -1.2, 5], [.8, .7, 3], [0, 1.45, 3], [-.8, .7, 5]];
  function unknown(E, o, A) { if (E.W.health?.(o) !== 'unknown') return false; const R = E.cam.right, U = E.cam.up, at = ([x, h]) => [o.x + (R[0] * x + U[0] * h) * o.r, o.y + (R[1] * x + U[1] * h) * o.r, o.z + (R[2] * x + U[2] * h) * o.r];
    PENT.forEach((from, i) => { const a = at(from), b = at(PENT[(i + 1) % 5]), n = from[2], p = (k, d) => lerp(a[d], b[d], k / n);
      for (let k = 0; k < n; k++) E.seg(p(k, 0), p(k, 1), p(k, 2), p(k + .55, 0), p(k + .55, 1), p(k + .55, 2), -1.4, E.C.gone, .9 * A, .9 * A); }); return true; }
  const strength = (E, o) => E.follow && !E.inFocus(o) ? .16 * o.vis : o.vis;
  const gas = (E, o, c, R0, list, A) => { const t = E.ta; for (const p of list) { const a = p[4] + t * p[5] * .2, ca = cos(a), sa = sin(a); E.sp(o.x + (p[0] * ca - p[2] * sa) * R0, o.y + p[1] * R0, o.z + (p[0] * sa + p[2] * ca) * R0, R0 * p[3] * .8, c, .11 * A, 0); } };
  return {
    id: 'space', name: 'Mix A · Space', seed: 23, orbit: 3.6, strength, planet: p => TINT[p.idx % 5],
    look: {bg0: [.05, .03, .095], bg1: [.008, .004, .02], bloom: 1.04, thr: .37, expo: 1.2, grain: .03},
    colors: {computer: '#ffae80', files: '#4cc9ff', run: '#ffb833', model: '#b78bff', talk: '#2ce6b8', world: '#ff6fa8', you: '#fff2a8', need: '#ffd24a', fail: '#ff5a5a', ok: '#78ff5c', over: '#ff4d1a', gone: '#9aa7bd'},
    // one palette for an agent's state, in the scene, the labels and the Board: a state names a colour above
    state: {fail: 'fail', need: 'need', work: 'files', think: 'model', done: 'ok', harvest: 'ok', idle: 'gone', gone: 'gone'},
    css: {accent: '#8fd8ff', panel: 'rgba(12,9,26,.66)', rad: '10px'}, chipR: 6,
    cloudN: [130, 80], coreN: [806, 520],
    init(E) { const r = mulberry(8), g = 1.618;
      // a small screen gets less glow, so the forms stay firm
      if (E.phone) { this.look.bloom *= .68; this.look.thr += .1; }
      for (const s of [-1, 1]) for (const q of [-1, 1]) ICO.push([0, s, q * g], [s, q * g, 0], [q * g, 0, s]);
      for (let i = 0; i < 12; i++) for (let j = i + 1; j < 12; j++) if (hypot(ICO[i][0] - ICO[j][0], ICO[i][1] - ICO[j][1], ICO[i][2] - ICO[j][2]) < 2.1) IE.push([i, j]);
      for (let i = 0; i < 6; i++) { const l = []; for (let j = 0; j < 14; j++) { const a = r() * TAU, d = Math.pow(r(), .7); l.push([cos(a) * d, (r() - .5) * .55, sin(a) * d, .5 + r() * .7, r() * TAU, .1 + r() * .25]); } puffs.push(l); }
      for (let i = 0; i < (E.phone ? 600 : 1200); i++) { const th = r() * TAU, ph = Math.acos(r() * 2 - 1), d = 420 + r() * 500, w = r(); stars.push([d * sin(ph) * cos(th), d * cos(ph), d * sin(ph) * sin(th), w < .05 ? 2.4 : w < .25 ? 1.6 : 1, r() * TAU, .4 + r() * 2]); }
      for (let i = 0; i < 12; i++) { const th = r() * TAU; haze.push([cos(th) * 430, (r() - .5) * 320, sin(th) * 430, 170 + r() * 190, [[.1, .45, .5], [.5, .14, .4], [.28, .2, .65], [.1, .25, .65]][i % 4]]); }
      for (let i = 0; i < 200; i++) motes.push([(r() - .5) * 130, (r() - .5) * 44, (r() - .5) * 130, r() * TAU, .1 + r() * .3, TINT[i % 5]]);
      this.backdrop(E); },
    backdrop(E) { E.R.setBackground?.(stars, motes); },
    background(E) { const R = E.R, t = E.ta, dim = E.phone ? .6 : 1;
      for (const h of haze) E.sp(h[0], h[1], h[2], h[3], h[4], .13 * dim, 0);
      R.bg(t, dim); },
    draw: {
      project(E, o) { const A = strength(E, o), c = TINT[o.idx % 5], U = E.cam.up, n = o.total > 0 ? o.total : 0, done = n ? (E.W.projProgress(o) || 0) * n : 0, d = o.r * 2.05;
        gas(E, o, c, o.r * 3.4, puffs[o.idx % 6], A * (E.phone ? .35 : .6)); E.sp(o.x, o.y, o.z, o.r * (2.6 + o.kick), c, .1 * A, 0);
        if (n > 0) { E.sp(o.x, o.y, o.z, o.r * .9, c, .24 * A, 1); cluster(E, o, c, n, done, o.r * (2.4 - .18 * (o.idx % 3)), o.r * (.32 + .07 * (o.idx % 3)), A); }
        else { E.sp(o.x, o.y, o.z, o.r * 1.25, c, .34 * A, 1); gem(E, o.x, o.y, o.z, o.r * (1.55 - .24 * (o.idx % 3)), o.r * 1.05, o.r * (.76 + .13 * (o.idx % 3)), c, .55 * A, .11 * A, E.ta * .06 + o.seed * 6, 6); }
        // from Game map: the ticket bar. One cell per ticket, a finished ticket is lit. Hide hairline when Labels are off.
        if (E.ui?.labels !== false && n > 0) bar(E, o.x - U[0] * d, o.y - U[1] * d, o.z - U[2] * d, o.r * 1.9, n, done, E.C.ok, c, E.phone ? 4.5 : 4, A); },
      agent(E, a) { const L = E.agentLook(a), rb = a.r, C = E.C, t = E.ta, ph = E.phone, U = E.cam.up, R = E.cam.right, mo = !E.reduce, y0 = a.y;
        // life cycle. Harvest: the cloud falls into its core before the burst. Deletion: the colour drains and the cloud unravels. Birth: the cloud grows.
        const q = E.t - a.phaseT, dy = a.state === 'gone', hv = a.end === 'harvest'; let A = strength(E, a), sc = 1, puff = 1, gn = 1, lc = L.c;
        if (dy && hv) { const c = clamp(q / .9, 0, 1); if (mo) sc = 1 - .8 * c * c; gn = 1 + 1.4 * c; A *= clamp(1 - (q - .9) / .25, 0, 1); }
        else if (dy) { const c = clamp(q / 2.6, 0, 1), m = min(1, q / 1.2), mc = C.computer; for (let i = 0; i < 3; i++) DC[i] = lerp(mc[i], C.gone[i], m); lc = DC; if (mo) puff = 1 + 1.2 * c; gn = 1 - .6 * c; A *= 1 - c * c; }
        else if (a.phase === 'born' && mo) sc = .25 + .75 * easeIO(clamp(q / 1.5, 0, 1));
        if (A < .01) return;
        // an extra round swells the cloud. `live` hides the instruments of an agent that ends.
        const ov = dy ? 0 : min(a.over, 3), rad = rb * sc, cr = rad * 1.4 * (1 + .13 * ov) * puff, live = dy ? clamp(1 - q / .4, 0, 1) * A : A, co = dy && !hv ? live : A;
        // from Chemistry: an agent that needs you trembles and takes the need colour
        const sh = a.state === 'wait' && mo ? .1 * rad : 0, x = a.x + sin(E.t * 47 + a.seed * 9) * sh, y = y0 + cos(E.t * 53) * sh, z = a.z + sin(E.t * 41 + 2) * sh;
        // from Nebula: the old particle cloud. A firm core keeps the agent visible on a small screen.
        // nd: a close view adds no light, or a selected agent burns out to white
        const nd = clamp(30 * E.px(a) / rb, .36, 1), g = L.gain * gn, skipCloud = Boolean(a.drawn) && !dy && a.phase !== 'born';
        if (!skipCloud) {
          E.sp(x, y, z, rad * 2.6, lc, (ph ? .05 : .09) * A * g * nd, 0); a.cloud.draw(E.R, x, y, z, cr, t, lc, dy && !hv ? .92 : .55, g * A * (ph ? .85 : 1.1) * nd, E.dens);
          E.sp(x, y, z, rad * .82, lc, .23 * co * g * nd, 1); E.bbArc(x, y, z, rad * .52, 0, TAU, -1.3, lc, .9 * co, 12);
        }
        E.sp(x, y, z, max(rad * .26, 6 * E.px(a)) * 2.3, WHITE, .16 * co, 2);
        // overage: more work came after the task was done. Ember flames stand on the cloud, more of them with every extra round.
        if (ov) { E.sp(x, y, z, cr * 2.1, C.over, .06 * ov * A * nd, 0); const n = 6 + 4 * ov;
          for (let i = 0; i < n; i++) { const an = i / n * TAU + a.seed * 9 + t * .22, fl = .5 + .5 * sin(t * (4.5 + i % 3) + i * 2.4 + a.seed * 20), s = sin(an), c = cos(an), r0 = cr * 1.08, r1 = cr * (1.3 + .5 * fl), dx = R[0] * s + U[0] * c, dv = R[1] * s + U[1] * c, dz = R[2] * s + U[2] * c;
            E.seg(x + dx * r0, y + dv * r0, z + dz * r0, x + dx * r1, y + dv * r1, z + dz * r1, rb * .13, C.over, .6 * A, 0); E.sp(x + dx * r1, y + dv * r1, z + dz * r1, rb * .17, C.over, .8 * fl * A, 0); } }
        // task done: a steady green ring with four gems stays until the harvest or until more work comes
        if (a.state === 'done' || a.state === 'harvest') { const lr = rad * 2.15; E.bbArc(x, y, z, lr, 0, TAU, -1.6, C.ok, .8 * live, 44);
          for (let i = 0; i < 4; i++) { const p = bb(E, x, y, z, t * .5 + i * PI / 2, lr, 0); E.sp(p[0], p[1], p[2], rad * .24, C.ok, 1.2 * live, 4); } }
        // orbit lights: one per recent action, in the colour of its kind. A light fades in about 25 seconds, so a busy agent carries more of them.
        const tilt = .45 + .3 * sin(a.seed * 31);
        if (!skipCloud) for (let j = 0; j < 2; j++) E.flatRing(x, y, z, rad * (1.55 + .4 * j), -.7, lc, .12 * live, 12, j ? -tilt : tilt);
        for (const r of a.recent) { if (!r.o) continue; const age = E.t - r.o, al = min(1, age * 4) * clamp(1 - age / 25, 0, 1) * live, dock = .12 + .88 * easeIO(min(1, age / .8)); if (al < .01) continue;
          const h = r.t * 7.31 % 1, j = h < .5 ? 0 : 1, rr = rad * (1.55 + .4 * j) * dock, st = sin(j ? -tilt : tilt), ct = cos(tilt), sp = j ? -1.1 : 1.5, c = C[r.kc] || C.you;
          for (let i = 0; i < 4; i++) { const an = h * 50 + t * sp - i * (j ? -.14 : .14), s = sin(an) * rr, px = x + cos(an) * rr, py = y + s * st, pz = z + s * ct;
            E.sp(px, py, pz, rad * (i ? .3 - .05 * i : .56), c, al * (i ? .6 - .13 * i : 1.3), 0); if (!i) E.sp(px, py, pz, -3.2, c, al * 1.3, 1); } }
        // from Game map: the progress bar and manager chevron above the agent (hidden when Labels are off or for drawn Orca bots whose avatar rings already mark their role).
        if (E.ui?.labels !== false && !(a.bot && a.drawn)) {
          const bh = rb * 2.55, bx = a.x + U[0] * bh, by = y0 + U[1] * bh, bz = a.z + U[2] * bh, bp = ph ? 3.4 : 3;
          // Machine shows many agents close together, so an agent without a tracked task has no empty bar there. A task at the start keeps its bar.
          if (E.W.mode !== 'machine' || a.progress !== null) bar(E, bx, by, bz, rb * 1.3, 1, a.progress, a.state === 'wait' ? L.c : C.ok, WHITE, bp, live);
          // overage runs past the end of the bar: one ember cell per extra round
          for (let i = 0; i < min(a.over, 4) && !dy; i++) { const w = rb * .44, u0 = rb * 1.3 + rb * .14 + i * (w + rb * .12), f = i < a.over - 1 ? 1 : a.overP, ax = bx + R[0] * u0, az = bz + R[2] * u0;
            E.seg(ax, by, az, bx + R[0] * (u0 + w), by, bz + R[2] * (u0 + w), -bp, C.over, .28 * live, .28 * live); if (f > 0) E.seg(ax, by, az, bx + R[0] * (u0 + w * f), by, bz + R[2] * (u0 + w * f), -bp, C.over, .95 * live, .95 * live); }
          // a manager carries a chevron above its bar
          if (a.lead) { const q2 = rb * .42, e = rb * .3, f = rb * .72; for (const s of [-1, 1]) E.seg(bx + R[0] * q2 * s + U[0] * e, by + U[1] * e, bz + R[2] * q2 * s + U[2] * e, bx + U[0] * f, by + U[1] * f, bz + U[2] * f, -1.4, L.c, .9 * live, .9 * live); }
        }
        if (a.state === 'wait') E.beacon({x, y, z, why: a.why, vis: co}, rad * 2.3); },
      // from Crystal: one clear form per target
      hub(E, o) { const A = strength(E, o); if (unknown(E, o, A)) return; const C = E.C, t = E.ta, id = o.key, k = 1 + o.kick * .4, c = id === 'you' ? C.you : id === 'vault' ? C.files : id === 'claude' || id === 'gpt' || id === 'gemini' ? C.model : C.world, y = o.y;
        E.sp(o.x, y, o.z, o.r * 2.1 * k, c, .2 * A, 0); E.sp(o.x, y, o.z, o.r * .23, WHITE, 1.15 * A, 1);
        if (id !== 'you') block(E, o, c, A);
        else { gem(E, o.x, y, o.z, o.r * .7, o.r * 1.3, o.r, c, A, .2 * A, t * .4, 8); E.sp(o.x, y, o.z, o.r * 3, c, .7 * A, 2); } },
      machine(E, o) { const A = strength(E, o), c = E.C.computer; if (unknown(E, o, A)) return;
        E.sp(o.x, o.y, o.z, o.r * 2.1, c, .2 * A, 0); E.sp(o.x, o.y, o.z, min(o.r, 2) * .23, WHITE, 1.15 * A, 1); block(E, o, c, A); },
      core(E, o) { const A = strength(E, o), t = E.ta * .12, ct = cos(t), st = sin(t), s = o.r * .86, y = o.y, c = TINT[0];
        E.sp(o.x, y, o.z, o.r * 2.6, c, .09 * A, 0); o.cloud.draw(E.R, o.x, y, o.z, o.r, E.ta, WHITE, 0, (E.phone ? 1.15 : 1.45) * A, E.dens);
        for (const e of IE) { const a = ICO[e[0]], b = ICO[e[1]]; E.seg(o.x + (a[0] * ct + a[2] * st) * s, y + a[1] * s, o.z + (a[2] * ct - a[0] * st) * s, o.x + (b[0] * ct + b[2] * st) * s, y + b[1] * s, o.z + (b[2] * ct - b[0] * st) * s, -1, c, .32 * A, .32 * A); } },
    },
    // a stream that sways: the lights swim instead of flying straight. On the map, remote work rises in an arc and local work stays low.
    path(f, k, o) { const a = f.from, b = f.to, dx = b.x - a.x, dy = b.y - a.y, dz = b.z - a.z, d = hypot(dx, dy, dz), l = hypot(dx, dz) || 1, w = sin(k * PI);
      const s = (sin(k * TAU * 1.5 + f.seed * TAU) * .055 + (f.seed - .5) * .3) * d * w, arc = .08 + .1 * f.seed2;
      o[0] = a.x + dx * k - dz / l * s; o[1] = a.y + dy * k + (w * arc + cos(k * TAU * 1.5 + f.seed2 * TAU) * .03 * w) * d; o[2] = a.z + dz * k + dx / l * s; return o; },
    fx(E, x, k) { const o = x.o, C = E.C, T = x.type, r = o.r, mo = !E.reduce, ph = E.phone, X = o.x, y = o.y, Z = o.z;
      if (T === 'impact') return false;
      // with reduced motion every life-cycle event is one still ring that fades
      if (!mo && (T === 'finish' || T === 'over' || T === 'nova' || T === 'dissolve' || T === 'born' || T === 'erase')) { const c = T === 'over' ? C.over : T === 'dissolve' || T === 'erase' ? C.gone : T === 'born' ? C.computer : C.ok, f = T === 'nova' ? clamp(k * 3, 0, 1) : k;
        E.bbArc(X, y, Z, r * (T === 'nova' ? 3.2 : 2.6), 0, TAU, -1.8, c, (1 - f) * .9, 40); if (T === 'nova') E.sp(X, y, Z, r * .4, WHITE, (1 - k) * .9, 1); return true; }
      // task done: a green ignition, two rings and a crown of sparkles that rises
      if (T === 'finish') { const c = C.ok, k1 = min(1, k * 3.2), fl = (1 - k1) * (1 - k1), e = 1 - (1 - k) * (1 - k);
        E.sp(X, y, Z, r * (2.5 + 5 * k1), c, fl * (ph ? .7 : 1.1), 0); E.sp(X, y, Z, r * (1 + 2.4 * k1), WHITE, fl * .9, 2);
        for (let i = 0; i < 2; i++) { const kk = clamp(k * 1.5 - i * .22, 0, 1), ee = 1 - (1 - kk) * (1 - kk); E.bbArc(X, y, Z, r * (1.2 + 4.2 * ee), 0, TAU, -1.8, c, (1 - kk) * .9, 44); }
        for (let i = 0; i < 16; i++) { const p = bb(E, X, y, Z, i / 16 * TAU + x.t0, r * (1.3 + 2.2 * e) * (.7 + .3 * hash(i, x.t0)), r * 3.4 * e * hash(i + 9, x.t0)); E.sp(p[0], p[1], p[2], r * .3, i % 4 ? c : WHITE, (1 - k) * 1.3, 2); }
        return true; }
      // overage: the green ring breaks into four arcs, embers fly out and an ember ring closes in with the new work
      if (T === 'over') { const c = C.over, e = 1 - (1 - k) * (1 - k);
        E.sp(X, y, Z, r * (3 + 3 * k), c, (1 - k) * (1 - k) * (ph ? .5 : .8), 0);
        for (let i = 0; i < 4; i++) { const a0 = i * PI / 2 + .2 + e * .6; E.bbArc(X, y, Z, r * (2.15 + 2.6 * e), a0, a0 + PI / 2 - .4 - e * .5, -1.6, C.ok, (1 - k) * .8, 40); }
        for (let i = 0; i < 14; i++) { const p = bb(E, X, y, Z, hash(i, x.t0) * TAU, r * (1.2 + 3.4 * e * (.5 + .5 * hash(i + 5, x.t0))), 0); E.sp(p[0], p[1], p[2], r * .26, c, (1 - k) * 1.2, 0); }
        E.bbArc(X, y, Z, r * (4.5 - 3 * e), 0, TAU, -1.5, c, k * (1 - k) * 2.4, 40); return true; }
      // harvest: the star dies. Collapse, white flash, shock rings, ejecta in the colours of the work, then a white dwarf and a shell that fade.
      if (T === 'nova') { const ta = k * x.life, c = C.ok, dim = ph ? .6 : 1;
        if (ta < .9) { const cl = ta / .9; E.bbArc(X, y, Z, r * (4.2 - 3.6 * cl * cl), 0, TAU, -1.4, c, cl * .8, 40);
          for (let i = 0; i < 10; i++) { const an = hash(i, o.seed) * TAU, d = r * (5.4 - 4.6 * cl), p = bb(E, X, y, Z, an, d, 0), ax = p[0], ay = p[1], az = p[2]; bb(E, X, y, Z, an, d + r * 1.3, 0); E.seg(ax, ay, az, Q[0], Q[1], Q[2], -1.2, c, .7 * cl, 0); }
          return true; }
        const tb = ta - .9, f = min(1, tb / .7), e = 1 - exp(-tb * 1.25), late = clamp(1 - tb / 6.5, 0, 1), rem = clamp(1 - tb / 8, 0, 1);
        if (f < 1) { E.sp(X, y, Z, r * (3 + 13 * f), WHITE, (1 - f) * (1 - f) * 1.8 * dim, 0); E.sp(X, y, Z, r * (2 + 7 * f), c, (1 - f) * 1.4 * dim, 2); }
        for (let i = 0; i < 2; i++) { const ee = 1 - exp(-max(0, tb - i * .18) * (1.5 - i * .4)); E.bbArc(X, y, Z, r * (.6 + (8.5 - 2.5 * i) * ee), 0, TAU, i ? -1.6 : -2.2, i ? c : WHITE, (1 - ee) * .95, 56); }
        E.flatRing(X, y, Z, r * (.6 + 10.5 * e), -1.3, c, (1 - e) * .8, 56, .5 + o.seed, o.seed * 6);
        for (let i = 0, n = ph ? 26 : 40; i < n; i++) { const th = hash(i, o.seed) * TAU, cz = hash(i + 50, o.seed) * 2 - 1, sz = sqrt(1 - cz * cz), v = .45 + .55 * hash(i + 99, o.seed), d = r * (.5 + 9.5 * v * e), dx = sz * cos(th), dz = sz * sin(th), cc = C[KEYS[i % 6]], al = late * late * 1.25, tl = r * (.3 + 1.6 * v * (1 - e));
          E.seg(X + dx * d, y + cz * d, Z + dz * d, X + dx * (d - tl), y + cz * (d - tl), Z + dz * (d - tl), -1.2, cc, al * .7, 0); E.sp(X + dx * d, y + cz * d, Z + dz * d, r * .3, cc, al, i % 5 ? 0 : 2); }
        E.sp(X, y, Z, r * .3, WHITE, rem * 1.3 * (.8 + .2 * sin(E.t * 6)), 1); E.sp(X, y, Z, r * 1.6, c, rem * .25, 0); E.bbArc(X, y, Z, r * (2 + tb * .55), 0, TAU, -1, c, rem * .22, 48); return true; }
      // deletion: no flash. An iris ring closes on the grey cloud and shards drift down.
      if (T === 'dissolve') { const c = C.gone, ta = k * x.life, ir = clamp(ta / 2.6, 0, 1);
        if (ir < 1) { const rr = r * (3.2 * (1 - ir * ir) + .15); E.bbArc(X, y, Z, rr, 0, TAU, -1.6, c, .25 + .6 * ir, 44); E.bbArc(X, y, Z, rr * 1.18, ta * .8, ta * .8 + TAU * .6, -1, c, .3, 40); }
        for (let i = 0; i < 16; i++) { const tt = ta - hash(i, o.seed) * 1.4; if (tt < 0) continue; const al = clamp(1 - tt / 2.4, 0, 1), p = bb(E, X, y, Z, hash(i + 20, o.seed) * TAU, r * (.5 + 1.1 * hash(i + 40, o.seed) + .25 * tt), 0), py = p[1] - r * (.5 * tt + .45 * tt * tt);
          E.sp(p[0], py, p[2], r * .24, c, al * .9, 4); E.seg(p[0], py, p[2], p[0], py + r * .5 * al, p[2], -.8, c, al * .4, 0); }
        if (ta > 2.6 && ta < 3.1) E.sp(X, y, Z, r * .5, c, (1 - (ta - 2.6) / .5) * .9, 1); return true; }
      // something is removed at a target (worktree, branch): grey shards break off and a ring closes
      if (T === 'erase') { const c = C.gone; E.bbArc(X, y, Z, r * (2.4 * (1 - k) + .4), 0, TAU, -1.4, c, k * (1 - k) * 3 * o.vis, 36);
        for (let i = 0; i < 7; i++) { const p = bb(E, X, y, Z, hash(i, x.seed) * TAU, r * (.8 + 1.6 * k * (.5 + .5 * hash(i + 7, x.seed))), 0); E.sp(p[0], p[1] - r * 1.6 * k * k, p[2], r * .2, c, (1 - k) * .95 * o.vis, 4); }
        return true; }
      // birth: lights spiral in, a ring contracts and the cloud grows
      if (T === 'born') { const c = C.computer, e = easeIO(k);
        for (let i = 0; i < 22; i++) { const kk = clamp((k - hash(i, x.t0) * .35) / .65, 0, 1), ee = kk * kk; if (kk >= 1) continue; const p = bb(E, X, y, Z, hash(i + 30, x.t0) * TAU + ee * 2.2, r * (6.5 * (1 - ee) + .3), 0); E.sp(p[0], p[1], p[2], r * .26, i % 3 ? c : WHITE, min(1, kk * 5) * (1 - ee * .5), 0); }
        E.bbArc(X, y, Z, r * (1.4 + 4 * (1 - e)), 0, TAU, -1.5, c, k * (1 - k) * 2.6, 40); if (k > .55) { const f = (k - .55) / .45; E.sp(X, y, Z, r * (1.5 + 3 * f), c, (1 - f) * (1 - f) * .9, 0); }
        return true; }
      return false; },
    wake(E, f, k) { if (k < .6 && (!E.follow || E.inFocus(f.from))) { const look = LIGHT[f.back ? 'back' : f.hero ? 'big' : 'out'], rest = 1 - k / .6; E.trail(f, 1, look, lit(E, f.kc), .85 * look.gain * rest, rest); } },
    flight(E, f, k) {
      const c = lit(E, f.kc), look = LIGHT[f.back ? 'back' : f.hero || E.follow?.flight === f ? 'big' : 'out'], a = min(1, k * 12) * (E.follow && E.follow.flight !== f ? .12 : look.gain);
      const span = E.trail(f, k, look, c, a), R = E.cam.right, U = E.cam.up;
      // Sparks swing round the tail. They follow the way and not the clock, so a paused Replay stands still.
      for (let i = 0; i < look.sparks; i++) { const u = (i + .8) / look.sparks, kk = k - span * u; if (kk <= 0) break;
        const p = E.pos(f, kk), swing = E.reach(p, look.tail) * (.5 + .5 * u) * sin(kk * 40 + i * 2.4 + f.seed * 20), up = cos(i * 1.7 + f.seed2 * 9);
        for (let j = 0; j < 3; j++) p[j] += (R[j] * (1 - up) + U[j] * up) * swing;
        E.light(p, look.spark, c, 1.5 * a * (1 - .6 * u), 0, 1 - .5 * u); }
      const p = E.pos(f, k); E.light(p, look.glow, c, .9 * a, 0); E.light(p, look.head, c, 1.3 * a, 1); E.light(p, look.head, WHITE, 1.4 * a, 0, .8);
    },
  };
}
