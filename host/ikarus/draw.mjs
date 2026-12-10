// Ikarus page, part 3: the drawing helpers that the theme uses.
import {TAU, sin, cos, abs, max, PI, clamp} from './gl.mjs';
import {stateKey} from './sim.mjs';

export function addDrawing(E) {
  const {R, cam, C, reduce} = E;
  E.sp = (x, y, z, s, c, a, shape) => R.sp(x, y, z, s, c[0], c[1], c[2], a, shape);
  E.seg = (ax, ay, az, bx, by, bz, w, c, a0, a1) => R.seg(ax, ay, az, bx, by, bz, w, c[0], c[1], c[2], a0, a1);
  E.pos = (f, k, out) => E.W.path(f, clamp(k, 0, 1), out || E.tmp);
  E.px = o => { const p = cam.project(o.x, o.y, o.z); return p ? 1 / p.s : 1; };
  E.bbArc = (x, y, z, rad, a0, a1, w, c, al, n) => { const r = cam.right, u = cam.up; n = max(2, Math.ceil((n || 32) * abs(a1 - a0) / TAU)); let px = 0, py = 0, pz = 0;
    for (let i = 0; i <= n; i++) { const a = a0 + (a1 - a0) * i / n, s = sin(a) * rad, k = cos(a) * rad, nx = x + r[0] * s + u[0] * k, ny = y + r[1] * s + u[1] * k, nz = z + r[2] * s + u[2] * k;
      if (i) R.seg(px, py, pz, nx, ny, nz, w, c[0], c[1], c[2], al, al); px = nx; py = ny; pz = nz; } };
  E.flatRing = (x, y, z, rad, w, c, al, n, tilt, a0, frac) => { const st = sin(tilt || 0), ct = cos(tilt || 0); a0 = a0 || 0; frac = frac === undefined ? 1 : frac; n = max(2, Math.ceil((n || 40) * frac)); let px = 0, py = 0, pz = 0;
    for (let i = 0; i <= n; i++) { const a = a0 + frac * TAU * i / n, dx = cos(a) * rad, dz = sin(a) * rad, nx = x + dx, ny = y + dz * st, nz = z + dz * ct;
      if (i) R.seg(px, py, pz, nx, ny, nz, w, c[0], c[1], c[2], al, al); px = nx; py = ny; pz = nz; } };
  E.progressRing = (o, rad, p, c, al, w) => { w = w || -1; E.bbArc(o.x, o.y, o.z, rad, 0, TAU, w, c, al * .16, 28); if (p > .01) E.bbArc(o.x, o.y, o.z, rad, 0, TAU * p, w * 1.7, c, al, 28); };
  E.tickRing = (o, rad, total, doneF, c, al) => { const g = .1; for (let i = 0; i < total; i++) { const a0 = i / total * TAU + g / 2, a1 = (i + 1) / total * TAU - g / 2, f = clamp(doneF - i, 0, 1);
      E.bbArc(o.x, o.y, o.z, rad, a0, a1, -1.1, c, al * .2, 44); if (f > 0) E.bbArc(o.x, o.y, o.z, rad, a0, a0 + (a1 - a0) * f, -2, c, al * (f >= 1 ? .95 : .6), 44); } };
  E.beacon = (o, rad) => { const c = ['failed', 'approval'].includes(o.why) ? C.fail : C.need, t = reduce ? .4 : E.t;
    for (let i = 0; i < 2; i++) { const k = (t * .55 + i / 2) % 1; E.bbArc(o.x, o.y, o.z, rad * (1 + k * .9), 0, TAU, -1.5, c, (1 - k) * .95 * o.vis, 30); }
    E.sp(o.x, o.y, o.z, rad * 2.2, c, (.2 + .14 * sin(t * 5)) * o.vis, 0); };
  E.trail = (f, k, span, n, w, c, a) => { let p = E.pos(f, k), px = p[0], py = p[1], pz = p[2];
    for (let i = 1; i <= n; i++) { const kk = k - span * i / n; if (kk < 0) break; p = E.pos(f, kk); R.seg(px, py, pz, p[0], p[1], p[2], w * (1 - .55 * i / n), c[0], c[1], c[2], a * (1 - (i - 1) / n), a * (1 - i / n)); px = p[0]; py = p[1]; pz = p[2]; } };
  // tool mark: Claude is a starburst, Antigravity is a diamond, Codex is a hexagon. Never smaller than 5 px, so the mark stays readable from far away.
  E.glyph = (o, size, c, al) => { const r = cam.right, u = cam.up, x = o.x, y = o.y, z = o.z; size = max(size, 5 * E.px(o));
    if (o.tool === 'claude') for (let i = 0; i < 4; i++) { const a = i * PI / 4, s = sin(a) * size, k = cos(a) * size, dx = r[0] * s + u[0] * k, dy = r[1] * s + u[1] * k, dz = r[2] * s + u[2] * k; R.seg(x - dx, y - dy, z - dz, x + dx, y + dy, z + dz, -1.1, c[0], c[1], c[2], al, al); }
    else if (o.tool === 'antigravity') { E.bbArc(x, y, z, size * 1.05, 0, TAU, -1.2, c, al, 4); R.sp(x, y, z, size * .35, c[0], c[1], c[2], al, 4); }
    else { E.bbArc(x, y, z, size * .95, 0, TAU, -1.2, c, al, 6); R.sp(x, y, z, size * .32, c[0], c[1], c[2], al, 1); } };
  const lk = {c: C.sender, gain: 1, mode: 0};
  E.agentLook = a => { const pulse = reduce ? 1 : .78 + .22 * sin(E.t * 5 + a.seed * 9);
    // one table gives the colour of a state here, on the labels and on the Board
    lk.c = C[E.THEME.state[stateKey(a)]];
    if (a.state === 'wait') { lk.gain = pulse * 1.1; lk.mode = 0; }
    else if (a.state === 'done' || a.state === 'harvest') { lk.gain = a.state === 'done' ? 1.15 : 1.15 * pulse; lk.mode = 1; }
    else if (a.state === 'gone') { lk.gain = 1; lk.mode = 0; }
    else { lk.gain = a.state === 'work' ? 1 : a.state === 'think' ? .82 : .42; lk.mode = a.state === 'work' ? 2 : a.state === 'think' ? 1 : 0; }
    return lk; };
  E.fxDefault = (x, k) => { const o = x.o, c = C[x.kc] || C.you, A = o.vis, r = cam.right, u = cam.up;
    if (x.type === 'impact') { E.bbArc(o.x, o.y, o.z, o.r * (.7 + 1.5 * k), 0, TAU, -1.3, c, (1 - k) * .7 * A, 28); E.sp(o.x, o.y, o.z, o.r * 1.7, c, (1 - k) * (1 - k) * .7 * A, 0); }
    else if (x.type === 'spawn') E.sp(o.x, o.y, o.z, o.r * 1.3, c, (1 - k) * .45 * A, 0);
    else if (x.type === 'done') { for (let i = 0; i < 2; i++) { const kk = clamp(k * 1.3 - i * .25, 0, 1); E.bbArc(o.x, o.y, o.z, o.r * (1 + 4 * kk), 0, TAU, -1.7, C.ok, (1 - kk) * .9, 40); }
      for (let i = 0; i < 12; i++) { const a = i / 12 * TAU + o.seed * 7, d = o.r * (1 + 4.5 * k), s = sin(a) * d, q = cos(a) * d; E.sp(o.x + r[0] * s + u[0] * q, o.y + r[1] * s + u[1] * q, o.z + r[2] * s + u[2] * q, o.r * .4, C.ok, (1 - k) * 1.2, 2); } }
    else if (x.type === 'fail') { E.sp(o.x, o.y, o.z, o.r * 3 * (1 + k), C.fail, (1 - k) * .8, 0); E.bbArc(o.x, o.y, o.z, o.r * (1 + 3 * k), 0, TAU, -1.6, C.fail, (1 - k) * .9, 30); } };
}
