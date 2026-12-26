// Ikarus page, part 3: the drawing helpers that the theme uses.
import {TAU, sin, cos, abs, min, max, hypot, clamp} from './gl.mjs';
import {stateKey, shownName} from './sim.mjs';

const ringCache = new Map();
const unitRing = n => { let u = ringCache.get(n); if (!u) { u = new Float32Array((n + 1) * 2); for (let i = 0; i <= n; i++) { const a = TAU * i / n; u[i * 2] = cos(a); u[i * 2 + 1] = sin(a); } ringCache.set(n, u); } return u; };

export function addDrawing(E) {
  const {R, cam, C, reduce} = E;
  E.sp = (x, y, z, s, c, a, shape) => R.sp(x, y, z, s, c[0], c[1], c[2], a, shape);
  E.seg = (ax, ay, az, bx, by, bz, w, c, a0, a1) => R.seg(ax, ay, az, bx, by, bz, w, c[0], c[1], c[2], a0, a1);
  E.pos = (f, k, out) => E.W.path(f, clamp(k, 0, 1), out || E.tmp);
  E.px = o => { const p = cam.project(o.x, o.y, o.z); return p ? 1 / p.s : 1; };
  E.bbArc = (x, y, z, rad, a0, a1, w, c, al, n) => { const r = cam.right, u = cam.up; n = max(2, Math.ceil((n || 32) * abs(a1 - a0) / TAU)); let px = 0, py = 0, pz = 0;
    const full = a0 === 0 && a1 === TAU ? unitRing(n) : null;
    for (let i = 0; i <= n; i++) { const k = (full ? full[i * 2] : cos(a0 + (a1 - a0) * i / n)) * rad, s = (full ? full[i * 2 + 1] : sin(a0 + (a1 - a0) * i / n)) * rad, nx = x + r[0] * s + u[0] * k, ny = y + r[1] * s + u[1] * k, nz = z + r[2] * s + u[2] * k;
      if (i) R.seg(px, py, pz, nx, ny, nz, w, c[0], c[1], c[2], al, al); px = nx; py = ny; pz = nz; } };
  E.flatRing = (x, y, z, rad, w, c, al, n, tilt, a0, frac, node = 0) => { const sn = sin(node), cn = cos(node), st = sin(tilt || 0), ct = cos(tilt || 0); a0 = a0 || 0; frac = frac === undefined ? 1 : frac; n = max(2, Math.ceil((n || 40) * frac)); let px = 0, py = 0, pz = 0;
    const full = a0 === 0 && frac === 1 ? unitRing(n) : null;
    for (let i = 0; i <= n; i++) { const dx = (full ? full[i * 2] : cos(a0 + frac * TAU * i / n)) * rad, dz = (full ? full[i * 2 + 1] : sin(a0 + frac * TAU * i / n)) * rad, nx = x + dx * cn + dz * ct * sn, ny = y + dz * st, nz = z - dx * sn + dz * ct * cn;
      if (i) R.seg(px, py, pz, nx, ny, nz, w, c[0], c[1], c[2], al, al); px = nx; py = ny; pz = nz; } };
  // the ring of our own things, very faint. The outside services stand without a line.
  // A ring that is taken lights up and moves with everything on it.
  const rings = () => (E.W.rings || []).forEach(([a, b, z], k) => { const g = E.fling?.rings[k], [x, y, dz] = g?.add || [0, 0, 0], al = .2 + .5 * min(1, g?.kick || 0);
    for (let i = 0; i < 96; i++) { const p = i / 96 * TAU, q = (i + 1) / 96 * TAU; E.seg(x + a * sin(p), y, z + dz + b * cos(p), x + a * sin(q), y, z + dz + b * cos(q), -1.1, C.gone, al, al); } });
  E.orbits = () => {
    rings(); let count = 0;
    for (const a of E.W.agents) {
      const o = a.anchor;
      if (!E.inFocus(a) || !o || a.route || a.vis < .95 || (!o.mid && o.vis < .95)) continue;
      if (++count > 24) break;
      // strong enough to stay visible beside the line of the ring
      E.flatRing(o.x, o.y, o.z, a.orad, -1.15, C.files, E.phone ? .22 : .17, E.phone ? 28 : 40, a.otilt, 0, 1, a.onode);
    }
  };
  // Machine: the piece of the round under each agent has the colour of its planet, so the agents of one planet share one coloured arc.
  E.rounds = () => { for (const a of E.W.agents) { const m = a.anchor; if (!m?.span || !E.inFocus(a) || a.route || m.route || a.vis < .2) continue;
    E.flatRing(m.x, m.y, m.z, a.orad, -2.4, E.THEME.planet(a.project), .75 * a.vis, 48, 0, Math.atan2(a.z - m.z, a.x - m.x) - a.slot / 2, a.slot / TAU); } };
  E.beacon = (o, rad) => { const c = ['failed', 'approval'].includes(o.why) ? C.fail : C.need, t = reduce ? .4 : E.t;
    for (let i = 0; i < 2; i++) { const k = (t * .55 + i / 2) % 1; E.bbArc(o.x, o.y, o.z, rad * (1 + k * .9), 0, TAU, -1.5, c, (1 - k) * .95 * o.vis, 30); }
    E.sp(o.x, o.y, o.z, rad * 2.2, c, (.2 + .14 * sin(t * 5)) * o.vis, 0); };
  // The one place where the size of a flying light becomes pixels of the page. `size` is [in the scene, least pixels], so no distance of the camera and no screen makes a light thin.
  const wide = (q, size) => max(size[0] * q.s, size[1]);
  E.reach = (p, size) => { const q = cam.project(p[0], p[1], p[2]); return q ? wide(q, size) / q.s : 0; };
  E.light = (p, size, c, a, shape, k = 1) => R.light(p[0], p[1], p[2], E.reach(p, size) * k, c[0], c[1], c[2], a, shape);
  // A tail along the path, wide at the head and thin at the end. The span is the share of the way and its least pixels. It gives back the share that it covers.
  const line = [];
  E.trail = (f, k, look, c, a, rest = 1) => {
    const from = cam.project(f.from.x, f.from.y, f.from.z), to = cam.project(f.to.x, f.to.y, f.to.z), n = look.parts;
    const span = min(k, from && to ? max(look.span[0], look.span[1] / max(1, hypot(to.x - from.x, to.y - from.y))) : look.span[0]) * rest; let m = 0;
    for (let i = 0; i <= n; i++) { const u = i / n, p = E.pos(f, k - span * u), q = cam.project(p[0], p[1], p[2]); if (!q) break; line[m] = q.x; line[m + 1] = q.y; line[m + 2] = wide(q, look.tail) * (1 - .85 * u); line[m + 3] = a * (1 - u); m += 4; }
    if (m > 4) R.band(line, m / 4, c[0], c[1], c[2]);
    return span; };
  const lk = {c: C.computer, gain: 1, mode: 0};
  E.agentLook = a => { const pulse = reduce ? 1 : .78 + .22 * sin(E.t * 5 + a.seed * 9);
    // one table gives the colour of a state here, on the labels and on the Board
    lk.c = C[E.THEME.state[stateKey(a)]];
    if (a.state === 'wait') { lk.gain = pulse * 1.1; lk.mode = 0; }
    else if (a.state === 'done' || a.state === 'harvest') { lk.gain = a.state === 'done' ? 1.15 : 1.15 * pulse; lk.mode = 1; }
    else if (a.state === 'gone') { lk.gain = 1; lk.mode = 0; }
    else { lk.gain = a.state === 'work' ? 1 : a.state === 'think' ? .82 : .42; lk.mode = a.state === 'work' ? 2 : a.state === 'think' ? 1 : 0; }
    return lk; };
  E.fxDefault = (x, k) => { const o = x.o, c = C[x.kc] || C.you, A = o.vis;
    if (x.type === 'impact') {
      const fade = max(0, 1 - k * 2);
      if (fade) E.bbArc(o.x, o.y, o.z, o.r * (reduce ? 1.45 : 1.95 - 1.2 * fade * fade), 0, TAU, -1.7, c, fade * A, 28);
    }
    else if (x.type === 'spawn') E.sp(o.x, o.y, o.z, o.r * 1.3, c, (1 - k) * .45 * A, 0);
    else if (x.type === 'fail') { E.sp(o.x, o.y, o.z, o.r * 3 * (1 + k), C.fail, (1 - k) * .8, 0); E.bbArc(o.x, o.y, o.z, o.r * (1 + 3 * k), 0, TAU, -1.6, C.fail, (1 - k) * .9, 30); } };
}

// Keep action data only. Retaining a flight would keep its callback and the agent's cloud alive.
export function addPlayback(E, $, select) {
  const {W} = E, history = [], seen = new WeakSet(), scrub = $('scrub'), follow = $('b-follow'), status = $('following');
  let sample = [], end = 0, pair;
  E.inFocus = o => !E.follow || o === W.sel || o === E.follow.flight?.from || o === E.follow.flight?.to || o.state === 'wait';
  function record() {
    const cutoff = W.epoch + W.t - 30;
    for (const f of W.flights) if (!seen.has(f)) {
      seen.add(f);
      const {from, to, kc, label, t0, dur, seed, seed2, back, hero} = f;
      history.push({from: from.id, to: to.id, at: to === W.local(from) ? W.mode : null, kc, label, t0: W.epoch + t0, dur, seed, seed2, back, hero});
    }
    while (history.length > 512 || history.length && history[0].t0 + history[0].dur < cutoff) history.shift();
  }
  function seek() {
    const t = end + scrub.valueAsNumber, flights = [];
    for (const f of sample) if (f.t0 <= t && t < f.t0 + f.dur) {
      // An action at the agent's own place goes to its computer in the Machine view and to its planet elsewhere, whatever the view was when it ran.
      const from = W.objs.find(o => o.id === f.from), moved = from && f.at && (f.at === 'machine') !== (W.mode === 'machine'), to = moved ? W.local(from) : W.objs.find(o => o.id === f.to);
      if (from?.vis > .02 && to?.vis > .02) flights.push({...f, from, to});
    }
    E.historyView = {t, flights};
    scrub.style.setProperty('--p', 100 * (1 - scrub.valueAsNumber / scrub.min));
    $('ago').textContent = 'Replay  −' + (-scrub.valueAsNumber).toFixed(1) + 's';
    scrub.setAttribute('aria-valuetext', (-scrub.valueAsNumber).toFixed(1) + ' seconds before replay, ' + flights.length + ' actions');
    E.markDirty();
  }
  function clear() {
    E.follow = E.historyView = pair = null; sample = [];
    $('replay').hidden = follow.hidden = true; $('legend').hidden = false;
  }
  function exit() {
    if (E.follow) select(null);
    if (E.historyView) { clear(); E.markDirty(); $('b-replay').focus(); }
  }
  $('b-replay').onclick = () => {
    if (E.historyView) return exit();
    select(null); end = W.epoch + W.t; sample = history.slice();
    const ticks = new Set(sample.map(f => Math.floor(100 + (f.t0 - end) / .3)));
    scrub.style.backgroundImage = ticks.size ? 'linear-gradient(90deg,' + [...ticks].sort((a,b) => a-b).map(i => 'transparent ' + i + '%,var(--heart) 0 ' + (i + .45) + '%,transparent 0').join(',') + ')' : '';
    $('replay').hidden = false; $('legend').hidden = true;
    scrub.value = sample.length ? clamp(sample.at(-1).t0 - end + .55, -30, 0) : 0;
    seek(); scrub.focus();
  };
  scrub.oninput = seek; $('b-now').onclick = follow.onclick = exit;
  $('b-focus').onclick = () => {
    const a = W.sel;
    if (a?.type !== 'agent' || a.state === 'gone') return;
    select(a); E.follow = {a}; follow.hidden = false; $('legend').hidden = true; follow.focus();
  };
  function update() {
    if (E.historyView) {
      if (E.historyView.flights.some(f => !W.objs.includes(f.from) || !W.objs.includes(f.to) || f.from.vis <= .02 || f.to.vis <= .02)) seek();
      return;
    }
    if (!E.follow) return;
    const {a} = E.follow;
    if (a !== W.sel || a.state === 'gone') return exit();
    const f = E.follow.flight = W.flights.find(x => x.rec && x.rec === pair)
      || W.flights.find(x => x.from === a || x.to === a);
    if (f) pair = f.rec;
    const text = f ? (f.back ? 'Reply' : 'Request') + ' · ' + shownName(f.from) + ' → ' + shownName(f.to) : 'Focus · ' + shownName(a);
    if (status.textContent !== text) status.textContent = text;
  }
  E.exitPlayback = exit;
  return {record, update, clear, exit};
}
