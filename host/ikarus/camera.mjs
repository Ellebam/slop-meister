// Ikarus camera and layout transitions. Opening a side panel moves only the camera.
import {TAU, sin, cos, abs, min, max, exp, PI, hypot, clamp} from './gl.mjs';
import {planRoutes, stepRoute, smoother} from './routes.mjs';
import {shapeOf, pitchOf, spring} from './rings.mjs';

const PANEL_RATE = 10, CAM_GLIDE = .9;

export function createCameraRig({E, W, cam, cs, ptrs, isPhoneScene, dz, board, OK}) {
  const TV = Math.tan(cam.fov / 2), G = {yaw: 0, pitch: 0, dist: 0, tx: 0, ty: 0, tz: 0};
  cs.goal = G;
  let zmax = 340, zmaxAt = -9, glideUntil = 0, panelEaseUntil = 0, lastTree = '';
  let wasSide = false, panelSaved = null, panelGoal = null, camGlide = null;
  let lastM = '', lastMargins = {...cs.m};
  // While the window glides, `shown` holds the size and the margins that the picture still stands for.
  let shown = null, shaping = false; const shownSpeed = {}, shapeSpeed = {};
  const windowNow = () => { const v = shown || cs.m, {w, h} = shown || cam; return {w, h, l: v.l, r: v.r, t: v.t, b: v.b}; };
  const shiftOf = () => { const v = windowNow(); return [(v.l - v.r) / max(1, v.w), (v.b - v.t) / max(1, v.h)]; };
  const sideOpen = () => (!dz.hidden && dz.dataset.full !== '1') || (!board.hidden && board.dataset.full !== '1');
  const snapCam = () => ({yaw: cam.yaw, pitch: cam.pitch, dist: cam.dist, tx: cam.tx, ty: cam.ty, tz: cam.tz});
  const basePitch = () => pitchOf(W.mode, W.shape.wide), baseYaw = () => 0;
  const treeKey = () => W.mode === 'boss' ? 'boss;' + W.agents.map(a => [a.id, a.boss?.id, a.tx, a.ty, a.tz].join(',')).join(';') : '';

  function fit(yaw, pitch) {
    const cp = cos(pitch), sp = sin(pitch), sy = sin(yaw), cy = cos(yaw), S = W.fitSpheres(), m = windowNow(), {w, h} = m;
    let x0 = 1e9, x1 = -1e9, y0 = 1e9, y1 = -1e9, zs = 0;
    for (const s of S) {
      s.xr = s.x * cy - s.z * sy; s.yu = -s.x * sy * sp + s.y * cp - s.z * cy * sp; s.zb = s.x * cp * sy + s.y * sp + s.z * cp * cy;
      x0 = min(x0, s.xr - s.r); x1 = max(x1, s.xr + s.r); y0 = min(y0, s.yu - s.r); y1 = max(y1, s.yu + s.r); zs += s.zb;
    }
    const cz = zs / S.length, th = TV * w / h, fx = max(.25, (w - m.l - m.r) / w), fy = max(.25, (h - m.t - m.b) / h);
    let ax = (x0 + x1) / 2, ay = (y0 + y1) / 2, d = 70;
    for (let it = 0; it < 5; it++) {
      let nx0 = 1e9, nx1 = -1e9, ny0 = 1e9, ny1 = -1e9;
      for (const s of S) {
        const dep = max(4, d - (s.zb - cz)), kx = 1 / (dep * th), ky = 1 / (dep * TV);
        nx0 = min(nx0, (s.xr - ax - s.r) * kx); nx1 = max(nx1, (s.xr - ax + s.r) * kx);
        ny0 = min(ny0, (s.yu - ay - s.r) * ky); ny1 = max(ny1, (s.yu - ay + s.r) * ky);
      }
      ax += (nx0 + nx1) / 2 * d * th; ay += (ny0 + ny1) / 2 * d * TV;
      d = max(12, d * max((nx1 - nx0) / (2 * fx), (ny1 - ny0) / (2 * fy)));
    }
    G.yaw = yaw; G.pitch = pitch; G.dist = d;
    G.tx = cy * ax - sy * sp * ay + cp * sy * cz; G.ty = cp * ay + sp * cz; G.tz = -sy * ax - cy * sp * ay + cp * cy * cz;
    return G;
  }

  const zoomMax = E.zoomMax = () => {
    if (E.now - zmaxAt > .5) { zmaxAt = E.now; zmax = max(fit(baseYaw(), basePitch()).dist * 1.5, 40); }
    return zmax;
  };

  function clearPanelSaved() { panelSaved = null; panelGoal = null; }
  const takeover = () => { if (E.follow) E.exitPlayback(); cs.rest = false; cs.userUntil = E.now + 10; cs.home = false; camGlide = null; };
  const goHome = (travel = 0) => { cs.rest = false; cs.home = true; cs.userUntil = 0; cs.manual = false; cs.vy = cs.vp = 0; clearPanelSaved(); camGlide = E.reduce ? null : {t: 0, dur: travel || CAM_GLIDE, arc: travel > 0, from: snapCam()}; };
  function pan(dx, dy) {
    const u = cam.dist * TV * 2 / innerHeight, r = cam.right, up = cam.up;
    cs.free = true; cs.manual = true; cs.flyDist = 0; clearPanelSaved(); camGlide = null;
    cam.tx += up[0] * dy * u - r[0] * dx * u; cam.ty += up[1] * dy * u; cam.tz += up[2] * dy * u - r[2] * dx * u;
    const l = hypot(cam.tx, cam.ty, cam.tz); if (l > 120) { cam.tx *= 120 / l; cam.ty *= 120 / l; cam.tz *= 120 / l; }
  }

  function relayout(mode) {
    const instant = E.reduce || E.drawnFrames === 0;
    const modeChanged = mode !== W.mode, before = new Map(), snapNow = new Set();
    for (const o of W.objs) {
      if (o.fresh || o.vis <= .02) snapNow.add(o);
      else before.set(o, {x: o.x, y: o.y, z: o.z});
    }
    W.layout(mode);
    for (const o of W.objs) if ((instant || snapNow.has(o)) && o.type !== 'agent') { o.x = o.tx; o.y = o.ty; o.z = o.tz; if (instant) { o.vis = o.tvis; o.route = null; } }
    W.place(OK, E.reduce);
    for (const o of W.objs) if (instant || snapNow.has(o)) { o.x = o.tx; o.y = o.ty; o.z = o.tz; o.fresh = false; if (instant) { o.vis = o.tvis; o.route = null; } }
    if (instant) { zmaxAt = -9; return; }
    let travel = modeChanged ? 1 : 0;
    const routes = planRoutes(before, W.objs, modeChanged);
    for (const o of W.objs) {
      const r = routes.get(o) || null;
      if (modeChanged && r) travel = max(travel, r.delay + r.dur);
      o.route = r;
    }
    if (modeChanged) glideUntil = E.now + travel;
    zmaxAt = -9;
    return travel;
  }

  function stepObjects(vdt) {
    const kg = 1 - exp(-vdt * 2.4), ka = 1 - exp(-vdt * (E.now < glideUntil ? 2.4 : 9)), kd = exp(-vdt * 3);
    let moving = abs((W.mode === 'boss' ? 1 : 0) - E.bossK) > .01;
    for (const o of W.objs) {
      if (o.route) {
        if (o.route.alpha === undefined) o.vis += (o.tvis - o.vis) * kg;
        if (stepRoute(o, vdt, W.core)) moving = true;
        o.kick *= kd;
        if (abs(o.tvis - o.vis) > .01) moving = true;
        continue;
      }
      const k = o.type === 'agent' && o.anchor ? ka : kg;
      if (o.tvis > .02) { o.x += (o.tx - o.x) * k; o.y += (o.ty - o.y) * k; o.z += (o.tz - o.z) * k; }
      o.vis += (o.tvis - o.vis) * kg; o.kick *= kd;
      if (!moving && ((o.tvis > .02 && abs(o.tx - o.x) + abs(o.ty - o.y) + abs(o.tz - o.z) > .6) || abs(o.tvis - o.vis) > .01)) moving = true;
    }
    E.bossK += ((W.mode === 'boss' ? 1 : 0) - E.bossK) * kg;
    return moving;
  }

  function onMargins() {
    const key = `${cs.m.l},${cs.m.r},${cs.m.t},${cs.m.b}`;
    const changed = key !== lastM; lastM = key; lastMargins = {...cs.m};
    const open = sideOpen(), cardActive = Boolean(W.sel && !cs.free);
    if (open && !wasSide) {
      wasSide = true; panelEaseUntil = E.now + .55;
      if (!cardActive) {
        // A camera on its way home has no place of its own to come back to, so it goes home after the panel closes.
        panelSaved = panelGoal ? {...panelGoal} : !cs.manual && (cs.auto || cs.home) ? 'home' : snapCam();
        const yaw = cs.auto && !cs.manual ? baseYaw() : cam.yaw, pitch = cs.auto && !cs.manual ? basePitch() : cam.pitch;
        panelGoal = {...fit(yaw, pitch)};
      }
    } else if (!open && wasSide) {
      wasSide = false; panelEaseUntil = E.now + .55;
      const back = !cardActive && !cs.drag && panelSaved; panelSaved = null;
      if (back === 'home') goHome(); else panelGoal = back || null;
    } else if (changed) {
      panelEaseUntil = E.now + .55;
      if (open && !cardActive && panelGoal) {
        const yaw = cs.auto && !cs.manual ? baseYaw() : cam.yaw, pitch = cs.auto && !cs.manual ? basePitch() : cam.pitch;
        panelGoal = {...fit(yaw, pitch)};
      }
    }
    zmaxAt = -9;
  }

  // The shape of the window has a goal, and the rings glide to it. With reduced motion, and before the first picture, the new places are taken at once.
  function syncLayout() {
    const upright = innerHeight > innerWidth * 1.05, ph = isPhoneScene(), turned = upright !== W.portrait || ph !== W.phone; W.portrait = upright; W.phone = ph;
    const goal = shapeOf(innerWidth, innerHeight); if (goal.wide === W.shape.wide && goal.small === W.shape.small) return;
    if (!E.reduce && E.drawnFrames) { shaping = true; if (turned && W.mode === 'boss') goHome(); return; } // a turned phone shows the whole tree again, also after a drag
    W.reshape(goal.wide, goal.small, OK, E.reduce); for (const o of W.objs) if (!o.route) { o.x = o.tx; o.y = o.ty; o.z = o.tz; }
    lastTree = treeKey(); zmaxAt = -9; if (turned && W.mode === 'boss' || !cs.manual && !W.sel) goHome();
  }
  const gliding = () => { panelEaseUntil = max(panelEaseUntil, E.now + .55); zmaxAt = -9; };
  // The window itself changed. The lens takes the change, so the first picture is the same as the last one. Then the window, the margins and the lens glide to their new values.
  function onWindow(w0, h0) {
    if (E.reduce || !E.drawnFrames || (w0 === innerWidth && h0 === innerHeight)) return;
    shown ||= {w: w0, h: h0, ...lastMargins, lens: 0}; shown.lens += Math.log(innerHeight / h0); cam.fov = 2 * Math.atan(TV * exp(shown.lens));
    cam.ox *= w0 / innerWidth; cam.oy *= h0 / innerHeight; cs.rest = false; gliding();
  }
  function stepShape(dt) {
    if (shown) { const rest = spring(shown, shownSpeed, {w: cam.w, h: cam.h, ...cs.m, lens: 0}, dt); cam.fov = 2 * Math.atan(TV * exp(shown.lens)); if (rest) shown = null; cs.rest = false; gliding(); }
    if (shaping) { const next = {...W.shape}; shaping = !spring(next, shapeSpeed, shapeOf(innerWidth, innerHeight), dt); W.reshape(next.wide, next.small, OK, E.reduce); lastTree = treeKey(); gliding(); }
  }

  function easeTo(target, rate, snap) {
    let dy = (cam.yaw - target.yaw) % TAU; if (dy > PI) dy -= TAU; if (dy < -PI) dy += TAU;
    if (snap) { Object.assign(cam, target); cs.vy = cs.vp = 0; return true; }
    const k = 1 - exp(-rate);
    cam.yaw = target.yaw + dy * (1 - k); cam.pitch += (target.pitch - cam.pitch) * k; cam.dist += (target.dist - cam.dist) * k;
    cam.tx += (target.tx - cam.tx) * k; cam.ty += (target.ty - cam.ty) * k; cam.tz += (target.tz - cam.tz) * k;
    cs.vy = cs.vp = 0;
    return abs(dy) < .004 && abs(cam.pitch - target.pitch) < .004 && abs(cam.dist - target.dist) < max(.15, target.dist * .003) && hypot(cam.tx - target.tx, cam.ty - target.ty, cam.tz - target.tz) < max(.08, target.dist * .002);
  }

  function camStep(dt) {
    const sel = W.sel, home = cs.home && (!sel || cs.free) && !cs.drag, autoOn = cs.auto && !sel && !cs.drag && E.now >= cs.userUntil;
    const [tox, toy] = shiftOf();
    if (!cs.drag && !ptrs.size) {
      if (E.reduce) { cam.ox = tox; cam.oy = toy; } else {
        const ks = 1 - exp(-dt * PANEL_RATE);
        cam.ox = abs(tox - cam.ox) < 1e-4 ? tox : cam.ox + (tox - cam.ox) * ks;
        cam.oy = abs(toy - cam.oy) < 1e-4 ? toy : cam.oy + (toy - cam.oy) * ks;
      }
    }
    const shiftOff = max(abs(tox - cam.ox), abs(toy - cam.oy)) > 1e-4, panelFast = shiftOff || E.now < panelEaseUntil;
    if (panelGoal && !cs.drag && !ptrs.size && (!sel || cs.free) && !home) {
      const done = easeTo(panelGoal, dt * PANEL_RATE, E.reduce);
      if (done && !shiftOff) { Object.assign(cam, panelGoal); panelGoal = null; if (autoOn) cs.rest = true; }
      else cs.rest = false;
    } else if (autoOn || home) {
      if (autoOn && cs.manual && !panelFast) goHome();
      if (autoOn) cs.manual = false;
      panelGoal = null; fit(baseYaw(), basePitch());
      if (E.reduce || E.drawnFrames === 0) {
        Object.assign(cam, G); cs.home = false; cs.rest = true;
      } else if (camGlide && (!panelFast || camGlide.arc)) {
        camGlide.t += dt;
        const u = clamp(camGlide.t / camGlide.dur, 0, 1), k = smoother(u), f = camGlide.from;
        let dy = (G.yaw - f.yaw) % TAU; if (dy > PI) dy -= TAU; if (dy < -PI) dy += TAU;
        cam.yaw = f.yaw + dy * k; cam.pitch = f.pitch + (G.pitch - f.pitch) * k; cam.dist = f.dist + (G.dist - f.dist) * k;
        if (camGlide.arc) {
          const lift = 4 * k * (1 - k);
          cam.yaw += .2 * lift;
          cam.dist += .14 * max(G.dist, f.dist) * lift;
        }
        cam.tx = f.tx + (G.tx - f.tx) * k; cam.ty = f.ty + (G.ty - f.ty) * k; cam.tz = f.tz + (G.tz - f.tz) * k;
        cs.vy = cs.vp = 0; cs.rest = u >= 1 && !shiftOff;
        if (u >= 1) { Object.assign(cam, G); camGlide = null; cs.home = false; }
      } else {
        camGlide = null;
        const rate = panelFast ? PANEL_RATE : (home || E.now < glideUntil ? 3.4 : 1.5);
        let dy = (cam.yaw - G.yaw) % TAU; if (dy > PI) dy -= TAU; if (dy < -PI) dy += TAU;
        const off = max(abs(dy) / .03, abs(cam.pitch - G.pitch) / .03, abs(cam.dist - G.dist) / (G.dist * .05), hypot(cam.tx - G.tx, cam.ty - G.ty, cam.tz - G.tz) / (G.dist * .05));
        if (home || E.now < glideUntil || off > 1 || shiftOff || (panelFast && off > .02)) cs.rest = false;
        else if (off < (panelFast ? .02 : .3)) cs.rest = true;
        if (cs.rest && !home) { cs.vy = cs.vp = 0; } else {
          const k = 1 - exp(-dt * rate);
          cam.yaw = G.yaw + dy * (1 - k); cam.pitch += (G.pitch - cam.pitch) * k; cam.dist += (G.dist - cam.dist) * k;
          cam.tx += (G.tx - cam.tx) * k; cam.ty += (G.ty - cam.ty) * k; cam.tz += (G.tz - cam.tz) * k; cs.vy = cs.vp = 0;
          if (panelFast && !shiftOff && off < .02) { Object.assign(cam, G); cs.rest = true; }
        }
        if (home && !shiftOff && abs(dy) < .01 && abs(cam.pitch - G.pitch) < .01 && abs(cam.dist - G.dist) < 2 && hypot(cam.tx - G.tx, cam.ty - G.ty, cam.tz - G.tz) < 2) cs.home = false;
      }
    } else {
      cam.yaw += cs.vy * dt; cam.pitch += cs.vp * dt; const d = exp(-dt * 4.5); cs.vy *= d; cs.vp *= d;
      if (sel && E.follow) {
        const f = E.follow.flight, other = f?.from === sel ? f.to : f?.from, b = other?.vis > .02 ? other : sel;
        const x = sel.x - b.x, y = sel.y - b.y, z = sel.z - b.z;
        const extent = axis => abs(x * axis[0] + y * axis[1] + z * axis[2]) * .65 + 6;
        const width = cam.w - cs.m.l - cs.m.r, height = cam.h - cs.m.t - cs.m.b;
        const dist = min(zoomMax(), max(34, hypot(x, y, z) / 2 + cam.h / TV * max(extent(cam.right) / max(1, width), extent(cam.up) / max(1, height))));
        const k = E.reduce ? 1 : 1 - exp(-dt * 6);
        cam.tx += ((sel.x + b.x) / 2 - cam.tx) * k; cam.ty += ((sel.y + b.y) / 2 - cam.ty) * k; cam.tz += ((sel.z + b.z) / 2 - cam.tz) * k;
        cam.dist += (dist - cam.dist) * k; cs.flyDist = 0;
      } else if (sel && !cs.free) {
        const k = 1 - exp(-dt * 4.5);
        cam.tx += (sel.x - cam.tx) * k; cam.ty += (sel.y - cam.ty) * k; cam.tz += (sel.z - cam.tz) * k;
        if (cs.flyDist) { cam.dist += (cs.flyDist - cam.dist) * (1 - exp(-dt * 3.2)); if (abs(cam.dist - cs.flyDist) < .3) cs.flyDist = 0; }
      }
    }
    cam.pitch = clamp(cam.pitch, .06, 1.5);
    cam.dist = cs.manual || panelGoal ? max(9, cam.dist) : clamp(cam.dist, 9, zoomMax());
  }

  return {
    TV, G, shiftOf, fit, basePitch, baseYaw, zoomMax, camStep, takeover, goHome, pan, syncLayout, stepShape, onWindow, onMargins, relayout, stepObjects, clearPanelSaved, treeKey,
    isGliding: () => shaping || Boolean(shown) || E.now < glideUntil || E.now < panelEaseUntil || Boolean(panelGoal),
    checkTree: () => { const tree = treeKey(); if (tree && tree !== lastTree) goHome(); lastTree = tree; },
    syncTree: () => { lastTree = treeKey(); },
  };
}
