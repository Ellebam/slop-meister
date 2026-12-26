// Ikarus page: things that can be pulled out of their orbit and thrown. Each is caught by its own centre, an agent by its planet and all others by the heart. It swings round that centre in smaller and smaller ellipses and slips into its orbit again, which went on meanwhile.
// Nothing here changes the layout: `tx`, `ty`, `tz` stay the place in the orbit, and the flight is an offset on top of it. `off` takes the offsets away before the page moves its things, `step` moves the flight on and puts them back.
import {distances} from './rings.mjs';

const {min, max, hypot, exp, sin, cos, abs, ceil, atan2, tanh, PI} = Math, TAU = 2 * PI;
// time: seconds from the hand back to the orbit. turns: how often a thing goes round at least, a hard throw adds up to two. weight: how much the others feel it.
export const FLIGHT = {ring: {time: 7, turns: 1, weight: 1.5}, project: {time: 9, turns: 1, weight: 1}, machine: {time: 8, turns: 1, weight: .8}, hub: {time: 9, turns: 1, weight: .8}, agent: {time: 7, turns: 2, weight: .1}};
// OUT, DEEP, BACK: how far a throw leads outward, inward or up, and against the turn, in parts of the orbit. FAR: how much nearer to the centre than its orbit a thing comes on the other side, however far it was pulled out. So it goes round the centre and not into it. WIDE: from a pull of this part of the orbit on a thing goes all the way round its centre. A smaller one makes the same round smaller, so it is a loop beside its place. DIP: how much farther in a thing runs while it catches up. PULL, NEAR, MOST: how strongly the others bend, from which distance on it gets no stronger, and the largest bend. ROOM: the part of the free space to the next thing that a bend may use, so two things that bend toward each other never touch.
const WIDE = .6, DIP = .15, OUT = .6, DEEP = .4, BACK = 1.2, FAR = .35, FLAT = .18, PULL = 1700, NEAR = 9, MOST = 5, ROOM = .45, TICK = 1 / 120, QUIET = .02, SOFT = 18, FASTEST = 3600, GLIDE = 3.4, STEEP = .45, SWAY = 7;
const dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];

// The place on an orbit: angle, distance (1 is the own ellipse) and height above its plane. `F` holds the centre c, the two half axes u and v and the normal n.
const polar = (F, x) => { const d = x.map((v, i) => v - F.c[i]), a = dot(d, F.u) / dot(F.u, F.u), b = dot(d, F.v) / dot(F.v, F.v); return {a: atan2(b, a), r: hypot(a, b), h: dot(d, F.n)}; };
const place = (F, a, r, h) => F.c.map((c, i) => c + r * (cos(a) * F.u[i] + sin(a) * F.v[i]) + h * F.n[i]);
// The curves over the time of the flight, from 0 to 1. `rest` leads a distance from 1 to 0 and falls at once, like something heavy that was let go. `calm` does the same but sets off softly, for a thing that was thrown and has its speed already. `go` starts with speed 1. All end without speed and without a push, so the flight passes into the orbit without a jump.
const rest = t => (1 - t) ** 3 * (1 + 3 * t), calm = t => 1 - t * t * t * (10 - 15 * t + 6 * t * t), go = t => t * (1 - t) ** 3 * (1 + 3 * t);
// The push of a throw starts with its full speed v and is braked, so that it leads at most as far as `most`.
const push = (v, most, t) => v < 0 ? -push(-v, most, t) : most * (1 - exp(-v * t / most)) * rest(t);

// The start of a flight from the offset p with the speed v. `home` is the place in the orbit. `size` says how large the round is: 1 leads round the centre, less is the same picture made smaller towards the place in the orbit. It grows evenly with the pull and the throw.
export function launch(F, home, p, v, {time, turns}) {
  const H = polar(F, home), len = d => hypot(dot(d, F.u) / dot(F.u, F.u), dot(d, F.v) / dot(F.v, F.v), dot(d, F.n) / hypot(...F.u)), pull = H.r > .1 ? (len(p) + len(v) * .4) / H.r : 1, size = min(1, 1.2 * pull + min(1, pull / WIDE) ** 3);
  const X = polar(F, home.map((q, i) => q + p[i] / size)), V = v.map(x => x / size), du = dot(V, F.u) / dot(F.u, F.u), dv = dot(V, F.v) / dot(F.v, F.v), c = cos(X.a), s = sin(X.a), out = du * c + dv * s, spin = (dv * c - du * s) / max(.3, X.r);
  // Always forward, the way the planets turn, and at least most of one round. The faster the throw along the orbit, the more rounds.
  let a = X.a - H.a; a -= TAU * Math.round(a / TAU); let way = TAU * turns - a; for (let i = 0; i < 2 && way < .45 * spin * time; i++) way += TAU;
  const r = X.r - H.r, h = X.h - H.h, deep = FAR * H.r, side = deep * hypot(...F.u), flat = max(-FLAT, min(FLAT, r / 2)), on = min(way / .45, spin * time / (1 - 2 * flat));
  return {t: 0, time, size, way, r, flat, h, r2: H.r > .1 ? min(r, deep) : -r, h2: H.r > .1 ? max(-side, min(side, h)) : -h, up: dot(V, F.n) * time, out: out * time, long: hypot(...F.u), spin: on, soft: max(0, min(1, on / way)), dip: H.r > .1 ? DIP : 0};
}
// Where the thing is after f.t seconds. The ellipse gets rounder on the way. Near the centre the thing is fast, far out it is slow, as Kepler says. A path across the centre leads over it.
export function flight(f, F, home) {
  const H = polar(F, home), t = min(1, f.t / f.time), k = rest(t) + f.soft * (calm(t) - rest(t)), left = -f.way * k + (f.spin < 0 ? push(f.spin, BACK, t) : f.spin * go(t)), w = f.way + left;
  // Never nearer to the centre than a small rest of the orbit. Both this and the way over the centre are nothing at the start and at home, so nothing jumps there.
  const c = cos(w), swing = (near, far) => k * (near - far + (near + far) * c) / 2, r = H.r + swing(f.r, f.r2) + push(f.out, f.out < 0 ? DEEP : OUT, t) - f.dip * 16 * (t * (1 - t)) ** 2, low = r - .3 * H.r, soft = (hypot(low, .1) - low) / 2 * min(H.r, 40 * (t * (1 - t)) ** 2);
  const x = place(F, H.a + left - 2 * f.flat * k * sin(w), r + soft, H.h + swing(f.h, f.h2) + push(f.up, f.long * DEEP, t)).map((v, i) => home[i] + (v - home[i]) * f.size);
  if (!F.clear) return x; const near = q => exp(-((hypot(...q.map((v, i) => v - F.c[i])) / F.clear) ** 2)), up = (1 - rest(min(1, t * 8))) * F.clear * (near(x) - near(home)); return x.map((v, i) => v + F.n[i] * up);
}

// The speed of the finger over its last 90 ms. A finger that rested before it let go throws nothing.
export function throwSpeed(trail, t) {
  const l = trail.filter(p => t - p.t <= 90); if (l.length < 2 || t - l.at(-1).t > 60) return [0, 0, 0];
  const a = l[0], b = l.at(-1), s = (b.t - a.t) / 1000; return s > .004 ? b.q.map((v, i) => (v - a.q[i]) / s) : [0, 0, 0];
}

// Something heavy follows the point g, w says how closely. `calmed` says that it has arrived at nothing.
const follow = (L, g, w, brake, dt) => { const n = max(1, ceil(dt / TICK)), h = dt / n; for (let i = 0; i < n; i++) for (let k = 0; k < 3; k++) { L.v[k] += (w * w * (g[k] - L.p[k]) - brake * w * L.v[k]) * h; L.p[k] += L.v[k] * h; } };
const calmed = L => hypot(...L.p) < QUIET && hypot(...L.v) < QUIET;

export function createFling({E, W, cam, planeAt, tv, margins, reduce}) {
  let held = null, plane = null; const count = {taken: 0, thrown: 0, caught: 0};
  const unit = () => cam.dist * tv * 2 / innerHeight;
  // The drawn ring can be taken too, with everything on it. The heart in it stays.
  const rings = ['The inner ring'].map((name, k) => ({id: '#ring' + k, type: 'ring', name, k, x: 0, y: 0, z: 0, r: 1, vis: 1, tvis: 1, kick: 0})), ringOf = o => o.ringed === undefined ? null : rings[o.ringed];
  const all = () => [...rings, ...W.objs];
  const put = (o, x, y, z) => { o.x += x; o.y += y; o.z += z; o.add = [x, y, z]; };
  function off() { for (const o of all()) if (o.add) { o.x -= o.add[0]; o.y -= o.add[1]; o.z -= o.add[2]; o.add = null; } }

  // Another view takes over: every flight ends where one sees the thing, and the way to its new place starts there.
  function drop() { held = null; for (const o of all()) o.add = o.fling = o.lag = o.sway = null; for (const r of rings) r.kick = 0; }

  // A thing moves on the plane of the rings. Seen from the side that plane is only a line, then it moves on the plane of the picture.
  const steep = () => abs(sin(cam.pitch)) > STEEP, normal = () => steep() ? [0, 1, 0] : [cos(cam.pitch) * sin(cam.yaw), sin(cam.pitch), cos(cam.pitch) * cos(cam.yaw)];
  const under = (x, y) => planeAt(cam, x, y, plane.at, plane.n), inside = h => { const m = margins(); return under(min(max(h.x, m.l), innerWidth - m.r), min(max(h.y, m.t), innerHeight - m.b)); };
  // `x`, `y` is the point of the window under the finger. Without it the keyboard holds the thing.
  function take(o, x, y) { if (o.fling) count.caught++; count.taken++; if (o.type === 'ring' && x !== undefined && !o.fling) { off0(o); const q = planeAt(cam, x, y, [0, 0, 0], [0, 1, 0]); if (q) [o.x, o.y, o.z] = q; }
    o.fling ??= {p: [0, 0, 0], v: [0, 0, 0]}; o.fling.path = null; if (o.sway) { o.fling.p = o.fling.p.map((v, i) => v + o.sway.p[i]); o.sway = null; } plane = {at: [o.x, o.y, o.z], n: normal()}; const q = x === undefined ? null : under(x, y);
    o.fling.hold = {x, y, d: q ? [q[0] - o.x, q[1] - o.y, q[2] - o.z] : [0, 0, 0], trail: []}; o.fling.v = [0, 0, 0]; held = o; o.kick = max(o.kick, .7); return o; }
  const off0 = o => { if (o.add) o.add = null; };
  function move(x, y, t) { const h = held?.fling?.hold; if (!h) return; h.x = x; h.y = y; const q = under(x, y); if (q) { h.trail.push({t, q}); if (h.trail.length > 24) h.trail.shift(); } }
  // The keyboard pulls by pixels of the window, to the right and up.
  const nudge = (right, up) => { const f = held?.fling; if (!f?.hold) return; const u = unit(), n = plane.n, k = dot(cam.up, n), g = cam.up.map((v, i) => v - n[i] * k), l = hypot(...g) || 1; put3(held, cam.right.map((v, i) => (v * right + g[i] / l * up) * u)); };
  const put3 = (o, d) => { for (let i = 0; i < 3; i++) o.fling.p[i] += d[i]; const a = o.add || [0, 0, 0]; o.x += d[0]; o.y += d[1]; o.z += d[2]; o.add = a.map((v, i) => v + d[i]); };
  // `t` is the time of the finger. Without it nothing is thrown, the thing only falls back. The last place of the finger counts here too: a slow phone may have drawn nothing since the thing was taken.
  function letGo(t) { const o = held; held = null; const f = o?.fling; if (!f?.hold) return null; const {x, d, trail} = f.hold, q = x === undefined ? null : inside(f.hold); if (q) put3(o, [q[0] - d[0] - o.x, q[1] - d[1] - o.y, q[2] - d[2] - o.z]); f.hold = null;
    if (t !== undefined && !reduce) { const v = throwSpeed(trail, t), l = hypot(...v), k = l > 0 ? min(1, FASTEST * unit() / l) : 0; f.v = v.map(x => x * k); if (l > unit() * 60) count.thrown++; } return o; }

  // The orbit of a thing: an agent goes round its planet, everything else round the heart.
  function orbit(o, lag) {
    if (o.type === 'agent' && o.anchor) { const c = cos(o.onode), s = sin(o.onode), ct = cos(o.otilt), st = sin(o.otilt), an = o.anchor, R = o.orad; return {c: [an.x + lag[0], an.y + lag[1], an.z + lag[2]], u: [c * R, 0, -s * R], v: [s * ct * R, st * R, c * ct * R], n: [-s * st, ct, -c * st], clear: an.mid ? 0 : min((an.r + o.r) * 1.2, R * .45)}; }
    const [a, b, z] = o.turn ? [o.turn.rx, o.turn.rz, 0] : o.ringed !== undefined || o.type === 'ring' ? W.rings[0] : (d => [d.oa, d.ob, 0])(distances(W.shape.wide));
    return {c: [lag[0], lag[1], lag[2] + (o.type === 'ring' ? 0 : z)], u: [a, 0, 0], v: [0, 0, o.type === 'ring' ? a : b], n: [0, 1, 0], clear: o.type === 'ring' ? 0 : (W.core.r + o.r) * 1.2};
  }
  // The edge of the picture holds a thing back softly: outside it can go only SOFT pixels farther. When one has zoomed in and its orbit leaves the picture, the thing may go as far as its orbit. One that stands still has only its place.
  function edge(o, F, home, x, soft = SOFT) { const m = margins(), p = cam.project(...x), Q = [home, ...(o.turn || o.type === 'agent' ? [0, 1, 2, 3] : []).map(i => place(F, i * PI / 2, 1, 0))].map(q => cam.project(...q)); if (!p || Q.some(q => !q)) return x;
    const r = min(o.r * p.s, 40) + 4, X = Q.map(q => q.x), Y = Q.map(q => q.y), hold = (v, lo, hi) => v < lo ? lo - soft * tanh((lo - v) / soft) : v > hi ? hi + soft * tanh((v - hi) / soft) : v;
    const px = hold(p.x, min(m.l + r, ...X), max(innerWidth - m.r - r, ...X)), py = hold(p.y, min(m.t + r, ...Y), max(innerHeight - m.b - r, ...Y));
    return px === p.x && py === p.y ? x : planeAt(cam, px, py, x, normal()) || x; }
  // What the others feel: the pull of a thing where it is now, less the pull from its own place. So it is nothing at home, and nothing is left over after any number of throws. The heart feels nothing, and a thing in the hand neither. One that flies feels it more and more, the nearer it is to its orbit.
  const ready = f => !f ? 1 : f.path && !f.hold ? 1 - rest(min(1, f.path.t / f.path.time)) : 0;
  function bends() { const away = [], out = new Map(); for (const o of all()) if (o.fling) { const l = o.lag?.p || [0, 0, 0], h = [o.x + l[0], o.y + l[1], o.z + l[2]]; if (o.type === 'ring') h.fill(0); away.push({g: FLIGHT[o.type].weight * PULL, h, x: h.map((v, i) => v + o.fling.p[i]), o}); }
    const bodies = away.length && !reduce ? W.objs.filter(o => o.type !== 'agent' && o.tvis >= .5) : []; for (const n of bodies) { if (n === W.core) continue; const b = [0, 0, 0];
      for (const {g, x, h, o} of away) if (o !== n && (o.type !== 'ring' || !ringOf(n))) for (const [q, s] of [[x, g], [h, -g]]) { const d = [q[0] - n.x, q[1] - n.y, q[2] - n.z], k = s / (dot(d, d) + NEAR * NEAR) ** 1.5; for (let i = 0; i < 3; i++) b[i] += d[i] * k; }
      const l = hypot(...b); if (l < 1e-4) continue; const m = min(MOST, ROOM * room(n, away, bodies)), k = m / (m + l); if (m > 0) out.set(n, b.map(v => v * k)); }
    return out; }
  // The free space round a thing, to the next one in its orbit and to those that fly. It shrinks softly to nothing.
  const room = (n, away, bodies) => { let g = 1e9; const near = (x, r) => { g = min(g, hypot(x[0] - n.x, x[1] - n.y, x[2] - n.z) - n.r - r); }; for (const m of bodies) if (m !== n && !m.fling) near([m.x, m.y, m.z], m.r); for (const {o, x} of away) if (o !== n && o.type !== 'ring') near(x, o.r); return g > 0 ? g * g / (g + 3) : 0; };

  // The planet of an agent, or the two that a bot stands between. The point between two is a new object after every layout, so only the planets count.
  // A session can move to another planet while its agent flies. The agent then belongs to the new place at once, and a new flight sets off from where one sees it, as fast as it was. Until it is home its orbit goes along with the planet exactly (`bound`), also while the planet itself moves up because the old one is gone. The page works out `tx` before it moves the planets, so the way the planet went since then (`seen`) is added.
  const centre = a => a.anchor ? (a.anchor.pair || [a.anchor]).map(p => p.id).join() : '';
  // The size of its orbit, and for a bot between two planets where that point stands in the ring. A later layout can change both at once, for example when the agent gets its first worker or a planet joins. A bound flight then sets off anew as well.
  const shape = a => [a.orad, ...(a.anchor?.pair || []).flatMap(p => p.turn ? [p.turn.a, p.turn.rx, p.turn.rz] : [])].join();

  // Called with every thing at its place in the orbit. Returns true while something flies.
  function step(dt) {
    if (held && held.type !== 'ring' && !W.objs.includes(held)) held = null; // it ended in the hand
    if (W.mode !== 'project') { drop(); return false; }
    let busy = false; const A = new Map(), Z = [0, 0, 0], bend = bends();
    const own = (o, bx, by, bz, lag) => { const f = o.fling; if (!f) return Z; busy = true;
      if (o.type !== 'ring' && !W.movable(o)) { if (held === o) held = null; if (o.tvis <= .5) { o.fling = null; return Z; } f.hold = null; }
      if (f.hold) { if (f.hold.x !== undefined) { const q = inside(f.hold); if (q) f.p = [q[0] - f.hold.d[0] - bx, q[1] - f.hold.d[1] - by, q[2] - f.hold.d[2] - bz]; } else if (o.type !== 'ring') { const h = [bx, by, bz]; f.p = edge(o, orbit(o, lag), h, h.map((v, i) => v + f.p[i]), 1e-3).map((v, i) => v - h[i]); } else { const l = hypot(...f.p), most = W.rings[0][0]; if (l > most) f.p = f.p.map(v => v * most / l); } f.v = [0, 0, 0]; f.path = null; return f.p; }
      if (reduce || o.type === 'agent' && !o.anchor) { const k = exp(-GLIDE * dt); f.p = f.p.map(v => v * k); if (hypot(...f.p) < QUIET) o.fling = null; return f.p; }
      if (!f.path && hypot(...f.p) < QUIET && hypot(...f.v) < QUIET) { o.fling = null; return Z; }
      const home = o.type === 'ring' ? [0, 0, 0] : [bx, by, bz], F = orbit(o, lag); if (!f.path) f.path = launch(F, home, f.p, f.v, FLIGHT[o.type]); f.path.t += dt; if (f.path.t >= f.path.time) { o.fling = null; return Z; }
      return f.p = edge(o, F, home, flight(f.path, F, home)).map((v, i) => v - home[i]); };
    for (const r of rings) { r.kick *= exp(-3 * dt); if (r.kick > .02) busy = true; A.set(r, own(r, r.x, r.y, r.z, Z)); }
    for (const o of W.objs) { if (o.type === 'agent') continue; const g = ringOf(o), G = g ? A.get(g) : Z, p = own(o, o.x + G[0], o.y + G[1], o.z + G[2], G); let b = bend.get(o); if (b) { const k = ready(o.fling); b = b.map(v => v * k); if (k) o.sway ??= {p: [0, 0, 0], v: [0, 0, 0]}; } if (o.sway) { busy = true; follow(o.sway, b || Z, SWAY, 2, dt); if (!b && calmed(o.sway)) o.sway = null; }
      const w = o.sway?.p || Z; if (p !== Z || G !== Z || w !== Z) A.set(o, [0, 1, 2].map(i => p[i] + G[i] + w[i])); }
    // A crew goes along with its planet, each agent a little later than the others. An agent that was thrown itself falls back to its planet, wherever that is.
    const lead = o => !o ? Z : o.pair ? (([p, q]) => p.map((v, i) => (v + q[i]) / 2))(o.pair.map(p => A.get(p) || Z)) : A.get(o) || Z;
    for (const a of W.agents) { const f = a.fling, of = centre(a), form = shape(a), moved = f?.at && (f.of !== of || f.bound && f.form !== form) && a.tvis > .5; if (moved) f.bound = true; if (f?.bound) { const an = a.anchor || a, [x, y, z] = a.anchor && a.seen || [an.x, an.y, an.z]; a.route = null; a.x = a.tx + an.x - x; a.y = a.ty + an.y - y; a.z = a.tz + an.z - z; }
      const g = lead(a.anchor), L = a.lag || (g[0] || g[1] || g[2] ? a.lag = {p: [0, 0, 0], v: [0, 0, 0]} : null); if (!L && !a.fling) continue; busy = true;
      if (L) { if (reduce) L.p = [...g]; else follow(L, g, 5 + 4 * a.seed, 1.7, dt); if (!g[0] && !g[1] && !g[2] && hypot(...L.p) < QUIET && hypot(...L.v) < QUIET * 3) a.lag = null; }
      const l = a.lag?.p || Z, b = [a.x + l[0], a.y + l[1], a.z + l[2]]; if (moved) { f.p = f.at.map((v, i) => v - b[i]); f.v = f.go; f.path = null; }
      const p = own(a, ...b, l); if (a.fling) { const at = b.map((v, i) => v + p[i]); f.go = f.at && !moved ? at.map((v, i) => (v - f.at[i]) / dt) : f.v; f.at = at; f.of = of; f.form = form; } A.set(a, [p[0] + l[0], p[1] + l[1], p[2] + l[2]]); }
    for (const [o, p] of A) if (p !== Z) put(o, ...p);
    return busy;
  }
  return {off, drop, step, take, move, nudge, letGo, count, rings, held: () => held, flying: () => all().some(o => o.fling || o.lag || o.sway)};
}
