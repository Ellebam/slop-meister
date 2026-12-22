// Ikarus layout routes: queue short glides and bend only to clear obstacles.
import {min, max, clamp, dist3, segDist, perpDirs} from './gl.mjs';

const MOVE_MIN = .5, LOCAL_MAX = 28, AGENT_PAD = .05, OBJ_PAD = .05, MAX_BEND = .22, DT = .05, TICKS = 76;
export const smoother = u => { const x = clamp(u, 0, 1); return x * x * x * (x * (x * 6 - 15) + 10); };
const goalOf = o => { const an = o.type === 'agent' && o.anchor; return an ? [o.tx + an.tx - an.x, o.ty + an.ty - an.y, o.tz + an.tz - an.z] : [o.tx, o.ty, o.tz]; };

function orderMoving(moving) {
  const n = moving.length;
  moving.sort((a, b) => (a.o.type !== 'agent' ? 0 : 1) - (b.o.type !== 'agent' ? 0 : 1) || a.m - b.m || (a.o.id < b.o.id ? -1 : 1));
  if (n > 80) return moving;
  const adj = Array.from({length: n}, () => []), indeg = new Int32Array(n);
  for (let i = 0; i < n; i++) for (let j = 0; j < n; j++) {
    if (i === j) continue;
    const a = moving[i], b = moving[j], sep = a.r + b.r + .2;
    if (segDist(a.p0, a.p1, b.p0) < sep && dist3(a.p0[0], a.p0[1], a.p0[2], b.p0[0], b.p0[1], b.p0[2]) >= sep * .7) { adj[j].push(i); indeg[i]++; }
    else if (segDist(a.p0, a.p1, b.p1) < sep && dist3(a.p1[0], a.p1[1], a.p1[2], b.p1[0], b.p1[1], b.p1[2]) >= sep * .7) { adj[i].push(j); indeg[j]++; }
  }
  const done = new Uint8Array(n), out = [];
  for (let step = 0; step < n; step++) {
    let pick = -1;
    for (let i = 0; i < n; i++) if (!done[i] && indeg[i] === 0) { pick = i; break; }
    if (pick < 0) for (let i = 0; i < n; i++) if (!done[i] && (pick < 0 || indeg[i] < indeg[pick])) pick = i;
    done[pick] = 1; out.push(moving[pick]);
    for (const nxt of adj[pick]) indeg[nxt]--;
  }
  return out;
}

function setBox(e, ax, ay, az) {
  const mx = (e.p0[0] + e.p1[0]) * .5 + ax * 2, my = (e.p0[1] + e.p1[1]) * .5 + ay * 2, mz = (e.p0[2] + e.p1[2]) * .5 + az * 2;
  e.bx0 = min(e.p0[0], e.p1[0], mx); e.bx1 = max(e.p0[0], e.p1[0], mx);
  e.by0 = min(e.p0[1], e.p1[1], my); e.by1 = max(e.p0[1], e.p1[1], my);
  e.bz0 = min(e.p0[2], e.p1[2], mz); e.bz1 = max(e.p0[2], e.p1[2], mz);
}

function bakeObstacle(e, idx, ox, oy, oz, ok) {
  const base = idx * TICKS;
  for (let s = 0; s < TICKS; s++) {
    const t = s * DT;
    if (e.swapAt !== undefined) {
      const p = t < e.swapAt ? e.p0 : e.p1;
      ox[base + s] = p[0]; oy[base + s] = p[1]; oz[base + s] = p[2]; ok[base + s] = t < e.swapAt ? 0 : 1;
    } else if (!e.mv || t >= e.dl + e.du) { ox[base + s] = e.p1[0]; oy[base + s] = e.p1[1]; oz[base + s] = e.p1[2]; ok[base + s] = 1; }
    else if (t <= e.dl) { ox[base + s] = e.p0[0]; oy[base + s] = e.p0[1]; oz[base + s] = e.p0[2]; ok[base + s] = 0; }
    else {
      const k = smoother((t - e.dl) / e.du), b = 4 * k * (1 - k);
      ox[base + s] = e.p0[0] + (e.p1[0] - e.p0[0]) * k + e.a[0] * b;
      oy[base + s] = e.p0[1] + (e.p1[1] - e.p0[1]) * k + e.a[1] * b;
      oz[base + s] = e.p0[2] + (e.p1[2] - e.p0[2]) * k + e.a[2] * b;
      ok[base + s] = k;
    }
  }
}

export function planRoutes(before, objects, modeChanged = false, plot = false) {
  const still = [], moving = [], swaps = [], routes = new Map();
  for (const o of objects) {
    if (plot && (o.type === 'project' || o.type === 'machine') && before.has(o) !== (o.tvis > .02)) {
      // The old ring recedes as the new one arrives from above its final plane.
      const enter = o.tvis > .02, x = o.x, y = o.y, z = o.z;
      const beyond = [x * 1.2, y + (enter ? 9 : -9), z * 1.2];
      routes.set(o, {t: 0, delay: enter ? .16 : 0, dur: .84, alpha: o.vis, a: [0, 0, 0],
        p0: enter ? beyond : [x, y, z], p1: enter ? [o.tx, o.ty, o.tz] : beyond});
      continue;
    }
    if (o.tvis <= .02) continue;
    const p = before.get(o), p1 = goalOf(o), p0 = p && !o.fresh ? [p.x, p.y, p.z] : p1;
    const m = p && !o.fresh ? dist3(p0[0], p0[1], p0[2], p1[0], p1[1], p1[2]) : 0, mv = m > MOVE_MIN;
    // Only Machine ↔ Boss keeps its fade for landmarks and distant agents.
    if (mv && modeChanged && !plot && (o.type !== 'agent' || m > LOCAL_MAX)) {
      swaps.push({o, p0, p1, m});
      if (o.type === 'core') { const c = {o, p0, p1, r: o.r, m, mv: false, dl: 0, du: 0, a: [0, 0, 0], endTick: 0, swapAt: .36, bx0: 0, bx1: 0, by0: 0, by1: 0, bz0: 0, bz1: 0}; setBox(c, 0, 0, 0); still.push(c); }
      continue;
    }
    const e = {o, p0, p1, r: o.r, m, mv, dl: 0, du: mv ? clamp(.74 + m * .008, .76, .96) : 0, a: [0, 0, 0], endTick: 0, bx0: 0, bx1: 0, by0: 0, by1: 0, bz0: 0, bz1: 0};
    setBox(e, 0, 0, 0);
    if (mv) moving.push(e); else still.push(e);
  }
  // Short trips have less room to bend. Reserve their paths before the long flights.
  const ordered = plot ? moving.sort((a, b) => a.m - b.m) : orderMoving(moving), fast = ordered.length > 80, total = still.length + ordered.length;
  const ox = new Float32Array(total * TICKS), oy = new Float32Array(total * TICKS), oz = new Float32Array(total * TICKS), ok = new Float32Array(total * TICKS);
  const obstacles = [];
  for (const e of still) { bakeObstacle(e, obstacles.length, ox, oy, oz, ok); obstacles.push(e); }
  const coreE = still.find(e => e.o.type === 'core') || ordered.find(e => e.o.type === 'core');
  const cx = new Float32Array(32), cy = new Float32Array(32), cz = new Float32Array(32), ck = new Float32Array(32), near = [];

  function testShape(e, ax, ay, az, ticks, stopOnHit, mode) {
    setBox(e, ax, ay, az);
    const durT = max(1, Math.ceil(e.du / DT));
    for (let j = 0; j <= durT; j++) {
      const k = smoother(min(1, j * DT / e.du)), b = 4 * k * (1 - k);
      cx[j] = e.p0[0] + (e.p1[0] - e.p0[0]) * k + ax * b; cy[j] = e.p0[1] + (e.p1[1] - e.p0[1]) * k + ay * b;
      cz[j] = e.p0[2] + (e.p1[2] - e.p0[2]) * k + az * b; ck[j] = k;
    }
    near.length = 0;
    for (let i = 0; i < obstacles.length; i++) {
      const q = obstacles[i], agPair = e.o.type === 'agent' && q.o.type === 'agent', hasCore = q.o.type === 'core' || e.o.type === 'core';
      if (mode === 2 && !agPair && !hasCore) continue;
      const qr = mode === 1 && !agPair && !hasCore ? q.r * .7 : q.r;
      const pad = e.r + qr + (agPair ? AGENT_PAD : OBJ_PAD);
      if (e.bx1 + pad < q.bx0 || q.bx1 + pad < e.bx0 || e.by1 + pad < q.by0 || q.by1 + pad < e.by0 || e.bz1 + pad < q.bz0 || q.bz1 + pad < e.bz0) continue;
      near.push({idx: i, q, pad, d0: dist3(e.p0[0], e.p0[1], e.p0[2], q.p0[0], q.p0[1], q.p0[2]), d1: dist3(e.p1[0], e.p1[1], e.p1[2], q.p1[0], q.p1[1], q.p1[2]),
        tightHub: (e.o.type === 'hub' && q.o.type === 'core') || (q.o.type === 'hub' && e.o.type === 'core')});
    }
    let bestDl = 0, bestGap = -1e9, bestBlocker = null;
    for (let dIdx = 0; dIdx < ticks.length; dIdx++) {
      const dlT = ticks[dIdx], endE = min(TICKS - 1, dlT + durT);
      let worst = 1e9, hit = false, blocker = null;
      for (let nIdx = 0; nIdx < near.length; nIdx++) {
        const it = near[nIdx], q = it.q, base = it.idx * TICKS, pad = it.pad, d0 = it.d0, d1 = it.d1;
        const s0 = q.mv ? min(dlT, Math.floor(q.dl / DT)) : dlT, s1 = min(TICKS - 1, max(endE, q.endTick));
        let pDx = 0, pDy = 0, pDz = 0, hasPrev = false;
        for (let s = s0; s <= s1; s++) {
          let ex, ey, ez, ke;
          if (s <= dlT) { ex = e.p0[0]; ey = e.p0[1]; ez = e.p0[2]; ke = 0; }
          else if (s >= dlT + durT) { ex = e.p1[0]; ey = e.p1[1]; ez = e.p1[2]; ke = 1; }
          else { const j = s - dlT; ex = cx[j]; ey = cy[j]; ez = cz[j]; ke = ck[j]; }
          const qi = base + s, dx = ex - ox[qi], dy = ey - oy[qi], dz = ez - oz[qi], kq = ok[qi];
          let req = pad;
          if (it.tightHub && min(d0, d1) < e.r + q.r) req = max(0, min(d0, d1) - .02);
          else {
            const kMax = ke > kq ? ke : kq, kMin = ke < kq ? ke : kq;
            if (d0 < pad) req = min(req, d0 + (pad - d0) * kMax - .02);
            if (d1 < pad) req = min(req, d1 + (pad - d1) * (1 - kMin) - .02);
          }
          let d2 = dx * dx + dy * dy + dz * dz;
          if (!fast && hasPrev) {
            const vx = dx - pDx, vy = dy - pDy, vz = dz - pDz, v2 = vx * vx + vy * vy + vz * vz;
            if (v2 > 1e-9) { const u = clamp(-(pDx * vx + pDy * vy + pDz * vz) / v2, 0, 1); const mx = pDx + vx * u, my = pDy + vy * u, mz = pDz + vz * u, sd2 = mx * mx + my * my + mz * mz; if (sd2 < d2) d2 = sd2; }
          }
          pDx = dx; pDy = dy; pDz = dz; hasPrev = true;
          if (d2 < req * req) {
            const gap = Math.sqrt(d2) - req;
            if (gap < worst) { worst = gap; blocker = q; }
            if (stopOnHit) { hit = true; break; }
          }
        }
        if (hit) break;
      }
      if (!hit && worst >= 0) return {dl: dlT * DT, gap: worst, blocker: null};
      if (worst > bestGap) { bestGap = worst; bestDl = dlT * DT; bestBlocker = blocker; }
    }
    return {dl: bestDl, gap: bestGap, blocker: bestBlocker};
  }

  const dlTicks = [], bendTicks = [], dirsCache = new Map();
  const lastDelay = plot ? 8 : fast ? 30 : 54;
  for (let s = 0; s <= lastDelay; s += fast ? 5 : 1) dlTicks.push(s);
  for (let s = 0; s <= lastDelay; s += fast ? 6 : 2) bendTicks.push(s);
  const getDirs = e => { let d = dirsCache.get(e); if (!d) { d = fast ? perpDirs(e.p0, e.p1).slice(0, 2) : perpDirs(e.p0, e.p1); dirsCache.set(e, d); } return d; };

  function solveOne(e, mode, minTick) {
    const dts = minTick ? dlTicks.filter(s => s >= minTick) : dlTicks;
    const bts = minTick ? bendTicks.filter(s => s >= minTick) : bendTicks;
    const r0 = testShape(e, 0, 0, 0, dts.length ? dts : dlTicks, true, mode);
    if (r0.gap >= 0) return {res: r0, a: [0, 0, 0]};
    for (const frac of fast ? [MAX_BEND] : [.08, .15, MAX_BEND]) for (const u of getDirs(e)) {
      const a = [u[0] * e.m * frac, u[1] * e.m * frac, u[2] * e.m * frac], r = testShape(e, a[0], a[1], a[2], bts.length ? bts : bendTicks, true, mode);
      if (r.gap >= 0) return {res: r, a};
    }
    return null;
  }

  let curOrder = ordered, bestPlan = null, bestWorst = -1e9;
  for (let attempt = 0; attempt < (fast ? 1 : 4); attempt++) {
    obstacles.length = still.length;
    const planned = [], trapped = [];
    let attemptWorst = 1e9;
    for (let idx = 0; idx < curOrder.length; idx++) {
      const e = curOrder[idx], minTick = modeChanged && !fast ? min(4, idx >> 1) : 0;
      // Let a blocked object depart ahead of its group before relaxing clearance.
      let pick = solveOne(e, 0, minTick) || (plot && minTick && solveOne(e, 0, 0));
      if (!pick && !fast) pick = solveOne(e, 1, minTick) || solveOne(e, 2, minTick);
      if (!pick) {
        let res = testShape(e, 0, 0, 0, bendTicks, false, 2), a = [0, 0, 0];
        if (!fast) for (const u of getDirs(e)) {
          const ca = [u[0] * e.m * MAX_BEND, u[1] * e.m * MAX_BEND, u[2] * e.m * MAX_BEND], r = testShape(e, ca[0], ca[1], ca[2], bendTicks, false, 2);
          if (r.gap > res.gap) { res = r; a = ca; }
        }
        pick = {res, a};
        trapped.push({e, blocker: res.blocker});
      }
      if (pick.res.gap < attemptWorst) attemptWorst = pick.res.gap;
      e.dl = pick.res.dl; e.a = pick.a; e.endTick = min(TICKS - 1, Math.ceil((e.dl + e.du) / DT));
      setBox(e, e.a[0], e.a[1], e.a[2]);
      bakeObstacle(e, obstacles.length, ox, oy, oz, ok);
      obstacles.push(e); planned.push({e, dl: e.dl, a: [...e.a]});
    }
    if (attemptWorst > bestWorst) { bestWorst = attemptWorst; bestPlan = planned; }
    if (!trapped.length) break;
    const next = [...curOrder];
    for (const {e, blocker} of trapped) {
      const ei = next.indexOf(e), bi = blocker ? next.indexOf(blocker) : 0;
      if (ei > 0) { next.splice(ei, 1); next.splice(bi >= 0 && bi < ei ? bi : 0, 0, e); }
    }
    curOrder = next;
  }
  for (const {e, dl, a} of bestPlan) {
    let floor = e.r + (coreE ? coreE.r : 0) + .2;
    if (coreE && e !== coreE) floor = min(floor, dist3(e.p0[0], e.p0[1], e.p0[2], coreE.p0[0], coreE.p0[1], coreE.p0[2]), dist3(e.p1[0], e.p1[1], e.p1[2], coreE.p1[0], coreE.p1[1], coreE.p1[2]));
    routes.set(e.o, {t: 0, delay: dl, dur: e.du, p0: e.p0, p1: e.p1, a, floor});
  }
  swaps.sort((a, b) => (a.o.type === 'core' ? 0 : a.o.type !== 'agent' ? 1 : 2) - (b.o.type === 'core' ? 0 : b.o.type !== 'agent' ? 1 : 2) || a.m - b.m);
  for (let i = 0; i < swaps.length; i++) {
    const s = swaps[i], delay = s.o.type === 'core' ? 0 : s.o.type === 'agent' ? min(.18, .04 + i * .02) : min(.08, i * .01);
    routes.set(s.o, {swap: true, t: 0, delay, half: .36, dur: .84, p0: s.p0, p1: s.p1, flipped: false});
  }
  return routes;
}

export function stepRoute(o, vdt, core) {
  const r = o.route;
  r.t += vdt;
  const u = r.t <= r.delay ? 0 : clamp((r.t - r.delay) / r.dur, 0, 1), k = smoother(u), b = 4 * k * (1 - k), p1 = r.p1 || goalOf(o);
  o.x = r.p0[0] + (p1[0] - r.p0[0]) * k + r.a[0] * b; o.y = r.p0[1] + (p1[1] - r.p0[1]) * k + r.a[1] * b; o.z = r.p0[2] + (p1[2] - r.p0[2]) * k + r.a[2] * b;
  if (r.alpha !== undefined) o.vis = r.alpha + (o.tvis - r.alpha) * k;
  if (core && o !== core && o.tvis > .02 && core.tvis > .02 && u < 1) {
    const vx = o.x - core.x, vy = o.y - core.y, vz = o.z - core.z, d = Math.sqrt(vx * vx + vy * vy + vz * vz);
    const minD = r.floor !== undefined ? min(o.r + core.r + .2, r.floor) : o.r + core.r + .2;
    if (d < minD) { const f = d > 1e-4 ? minD / d : 0; if (f) { o.x = core.x + vx * f; o.y = core.y + vy * f; o.z = core.z + vz * f; } else o.x = core.x + minD; }
  }
  if (u >= 1) { o.route = null; return false; }
  return true;
}

export function stepSwap(o, vdt) {
  const s = o.swap;
  s.t += vdt;
  if (s.t <= s.delay) { [o.x, o.y, o.z] = s.p0; return true; }
  const el = s.t - s.delay;
  if (el < s.half) { [o.x, o.y, o.z] = s.p0; o.vis = max(0, 1 - smoother(el / s.half)); return true; }
  if (!s.flipped) { s.flipped = true; [o.x, o.y, o.z] = s.p1; o.vis = 0; }
  const inU = clamp((el - s.half) / (s.dur - s.half), 0, 1);
  [o.x, o.y, o.z] = s.p1;
  o.vis = o.tvis * smoother(inU);
  if (inU >= 1) { o.vis = o.tvis; o.swap = null; return false; }
  return true;
}
