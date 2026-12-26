// Ikarus camera and layout transitions. Opening a side panel moves only the camera.
import {TAU, sin, cos, abs, min, max, exp, PI, hypot, clamp, lerp} from './gl.mjs';
import {planRoutes, stepRoute, smoother} from './routes.mjs';
import {shapeOf, pitchOf, spring} from './rings.mjs';

const PANEL_RATE = 10, CAM_GLIDE = .9, CARD_GLIDE = .45; // the way home from a card ends together with the shift of the picture

export function createCameraRig({E, W, cam, cs, ptrs, isPhoneScene, dz, board, OK}) {
  const TV = Math.tan(cam.fov / 2), G = {yaw: 0, pitch: 0, dist: 0, tx: 0, ty: 0, tz: 0};
  cs.goal = G;
  let zmax = 340, zmaxAt = -9, glideUntil = 0, panelEaseUntil = 0, lastTree = '';
  let wasSide = false, panelSaved = null, panelGoal = null, camGlide = null, aim = null, savedWhole = false;
  let lastM = '', lastMargins = {...cs.m};
  // While the window glides, `shown` holds the size and the margins that the picture still stands for.
  let shown = null, shaping = false; const shownSpeed = {}, shapeSpeed = {};
  const windowNow = () => { const v = shown || cs.m, {w, h} = shown || cam; return {w, h, l: v.l, r: v.r, t: v.t, b: v.b}; };
  const shiftOf = () => { const v = windowNow(); return [(v.l - v.r) / max(1, v.w), (v.b - v.t) / max(1, v.h)]; };
  const sideOpen = () => (!dz.hidden && dz.dataset.full !== '1') || (!board.hidden && board.dataset.full !== '1');
  const snapCam = () => ({yaw: cam.yaw, pitch: cam.pitch, dist: cam.dist, tx: cam.tx, ty: cam.ty, tz: cam.tz});
  const basePitch = () => pitchOf(W.mode, W.shape.wide), baseYaw = () => 0;
  const treeKey = () => W.mode === 'boss' ? 'boss;' + W.agents.map(a => [a.id, a.boss?.id, a.tx, a.ty, a.tz].join(',')).join(';') : W.mode === 'machine' ? 'machine;' + W.machines.map(m => [m.id, m.tx, m.tz, m.span].join(',')).join(';') : '';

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

  // The heart is the centre. This is the camera that shows the whole picture from any side with the heart where it stands in the straight view. `fit` alone would move it.
  function around(yaw, pitch) {
    const g = {...G}, f = {...fit(baseYaw(), basePitch())}, S = W.fitSpheres(), {w, h, l, r, t, b} = windowNow(), th = TV * w / h, fx = max(.25, (w - l - r) / w), fy = max(.25, (h - t - b) / h); Object.assign(G, g);
    const home = seen(f, core()), hx = home[0] / (home[2] * th), hy = home[1] / (home[2] * TV), H = seen({yaw, pitch, tx: 0, ty: 0, tz: 0, dist: 0}, core());
    let d = f.dist; const P = S.map(s => { const p = seen({yaw, pitch, tx: 0, ty: 0, tz: 0, dist: 0}, s); return [p[0] - H[0], p[1] - H[1], H[2] - p[2], s.r]; });
    for (let i = 0; i < 8; i++) { let q = 0; for (const [x, y, z, r] of P) { const dep = max(4, d - z), kx = 1 / (dep * th), ky = 1 / (dep * TV), X = hx * d * th, Y = hy * d * TV;
      q = max(q, (X + x + r) * kx / fx, (r - X - x) * kx / fx, (Y + y + r) * ky / fy, (r - Y - y) * ky / fy); } d = max(12, d * q); }
    return hold({yaw, pitch, dist: d}, [hx * d * th, hy * d * TV, d]); }
  const core = () => ({x: W.core.tx, y: W.core.ty, z: W.core.tz});
  // Where a point stands for a camera: to the right, up and how deep. `hold` is the way back: the camera that has the heart there.
  const seen = (c, o) => { const cp = cos(c.pitch), sp = sin(c.pitch), sy = sin(c.yaw), cy = cos(c.yaw), x = o.x - c.tx, y = o.y - c.ty, z = o.z - c.tz; return [x * cy - z * sy, -x * sy * sp + y * cp - z * cy * sp, c.dist - (x * cp * sy + y * sp + z * cp * cy)]; };
  const hold = (c, [x, y, deep]) => { const cp = cos(c.pitch), sp = sin(c.pitch), sy = sin(c.yaw), cy = cos(c.yaw), b = c.dist - deep, o = core(); c.tx = o.x - (x * cy - y * sy * sp + b * cp * sy); c.ty = o.y - (y * cp + b * sp); c.tz = o.z - (-x * sy - y * cy * sp + b * cp * cy); return c; };
  // The picture turns round the heart as long as one sees it. Further in, it turns round the middle of the window.
  const overview = () => W.mode === 'project' && !E.follow && (!W.sel || cs.free);
  const inWindow = p => p[2] > 1 && abs(p[0]) < p[2] * TV * cam.w / cam.h && abs(p[1]) < p[2] * TV;
  function turn(dy, dp) { const p = overview() && seen(cam, core()), near = p && inWindow(p); cam.yaw += dy; cam.pitch = W.mode !== 'project' ? clamp(cam.pitch + dp, min(.06, cam.pitch), max(1.5, cam.pitch)) : cam.pitch + dp; if (dy || dp) zmaxAt = -9; if (near) hold(cam, p); }
  // The camera f from another distance, with the heart on the same place in the window.
  const heartAt = (f, dist) => { const b = seen(f, core()), deep = max(1, b[2] + dist - f.dist); return hold({yaw: f.yaw, pitch: f.pitch, dist, tx: 0, ty: 0, tz: 0}, [b[0] / b[2] * deep, b[1] / b[2] * deep, deep]); };
  // A new arrangement, or the end of a visit to one thing, brings the heart back to its place, also with Auto off or right after a move by hand. The angle stays, and the zoom too within its limit. Whoever turns or zooms meanwhile keeps that, because every picture asks for the goal again.
  const recentre = (travel = 0, keep = false) => { cs.rest = false; clearPanelSaved(); if (wasSide) panelSaved = 'heart'; zmaxAt = -9; aim = {t: 0, dur: travel || CAM_GLIDE, keep}; };
  const aimGoal = () => { const f = around(cam.yaw, cam.pitch); return cs.whole ? f : heartAt(f, aim.keep ? cam.dist : min(cam.dist, zoomMax())); };
  // The way back after a zoom ends as soon as something else moves the heart in the window: a move by hand counts.
  const spot = () => { const p = seen(cam, core()), deep = p[2] || 1e-9; return [p[0] / deep, p[1] / deep]; };
  const letGo = () => { if (!aim?.spot) return; const s = spot(); if (!(hypot(s[0] - aim.spot[0], s[1] - aim.spot[1]) < 1e-6)) aim = null; };
  function aimStep(dt) { letGo(); if (!aim) return; const g = aimGoal(), a = smoother(aim.t / aim.dur); aim.t = min(aim.dur, aim.t + dt); const k = E.reduce || aim.t >= aim.dur ? 1 : (smoother(aim.t / aim.dur) - a) / (1 - a); if (k === 1) aim = null; for (const i of ['dist', 'tx', 'ty', 'tz']) cam[i] = lerp(cam[i], g[i], k); if (aim?.spot) aim.spot = spot(); }
  // Two fingers that show the whole picture again bring the heart back to its place: fully from the whole picture on, not at all at half of it.
  function centre() { if (!overview()) return; const f = around(cam.yaw, cam.pitch), k = clamp((cam.dist / f.dist - .5) * 2, 0, 1); if (!k) return; const g = heartAt(f, cam.dist); for (const i of ['tx', 'ty', 'tz']) cam[i] = lerp(cam[i], g[i], k); }

  // One step of the wheel or of a key. The way in goes to the middle of the window. On the way out the heart keeps its place, and one that stands beside it comes softly back as soon as more than half of the whole picture shows.
  function zoom(k) {
    const dist = clamp(cam.dist * k, 9, max(zoomMax(), cam.dist)), out = k > 1 && overview() && dist > around(cam.yaw, cam.pitch).dist / 2; cs.whole = false; cs.flyDist = 0; letGo();
    if (out && inWindow(seen(cam, core()))) Object.assign(cam, heartAt(cam, dist)); else cam.dist = dist;
    if (!out) return;
    if (!aim) { recentre(0, true); aim.spot = spot(); } else { if (aim.spot) aim.spot = spot(); if (wasSide) panelSaved = 'heart'; }
  }

  // The limit follows the side from which one looks: seen from the short side of a phone the whole picture needs more distance than in the straight view.
  const zoomMax = E.zoomMax = () => {
    if (E.now - zmaxAt > .5) { zmaxAt = E.now; zmax = max(fit(baseYaw(), basePitch()).dist, cs.manual && overview() ? around(cam.yaw, cam.pitch).dist : 0, 40 / 1.5) * 1.5; }
    return zmax;
  };

  // The point under a point of the window, on the plane through q with the normal n. Null when the plane lies along the line of sight or behind the eye.
  const planeAt = (c, px, py, q, n) => { const a = (px / c.w * 2 - 1 - c.ox) / c.F[0], b = (1 - py / c.h * 2 - c.oy) / c.F[1], cp = cos(c.pitch), back = [cp * sin(c.yaw), sin(c.pitch), cp * cos(c.yaw)];
    const d = [0, 1, 2].map(i => c.right[i] * a + c.up[i] * b - back[i]), dn = d[0] * n[0] + d[1] * n[1] + d[2] * n[2]; if (abs(dn) < .05) return null;
    const t = ((q[0] - c.eye[0]) * n[0] + (q[1] - c.eye[1]) * n[1] + (q[2] - c.eye[2]) * n[2]) / dn; return t > 0 ? c.eye.map((v, i) => v + d[i] * t) : null; };
  function clearPanelSaved() { panelSaved = null; panelGoal = null; }
  const takeover = () => { if (E.follow) E.exitPlayback(); cs.rest = false; cs.userUntil = E.now + 10; cs.home = false; camGlide = null; };
  // `byHand` says that somebody asked for the whole view: then a hand that still pulls a thing or turns the view lets go, and its next moves count for nothing. A way home that starts on its own waits for the hand.
  const goHome = (travel = 0, calm = false, byHand = false) => { if (byHand) { E.fling?.letGo(); ptrs.clear(); cs.drag = false; } aim = null; cs.rest = false; cs.home = true; cs.userUntil = 0; cs.manual = false; cs.vy = cs.vp = 0; cs.whole = false; cam.pitch += TAU * Math.round((basePitch() - cam.pitch) / TAU); clearPanelSaved(); camGlide = E.reduce ? null : {t: 0, dur: travel || (calm ? CARD_GLIDE : CAM_GLIDE), arc: travel > 0, calm, from: snapCam()}; };
  function pan(dx, dy) { cs.whole = false;
    const u = cam.dist * TV * 2 / innerHeight, r = cam.right, up = cam.up;
    cs.free = true; cs.manual = true; cs.flyDist = 0; clearPanelSaved(); camGlide = null;
    cam.tx += up[0] * dy * u - r[0] * dx * u; cam.ty += up[1] * dy * u; cam.tz += up[2] * dy * u - r[2] * dx * u;
    const l = hypot(cam.tx, cam.ty, cam.tz); if (l > 120) { cam.tx *= 120 / l; cam.ty *= 120 / l; cam.tz *= 120 / l; }
  }

  function relayout(mode) {
    if (mode === W.mode) E.fling?.off(); else E.fling?.drop(); // a new layout starts from the ring places, another view from what one sees
    const instant = E.reduce || E.drawnFrames === 0;
    const modeChanged = mode !== W.mode, before = new Map(), snapNow = new Set();
    for (const o of W.objs) {
      if (o.fresh || o.vis <= .02) snapNow.add(o);
      else before.set(o, {x: o.x, y: o.y, z: o.z, r: o.r});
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
      if (r && o.type === 'machine' && before.has(o)) r.size = o.r = before.get(o).r; // a computer grows or shrinks on its way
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
      wasSide = true; panelEaseUntil = E.now + .55; letGo();
      if (!cardActive) {
        // A camera on its way home has no place of its own to come back to, so it goes home after the panel closes.
        panelSaved = panelGoal ? {...panelGoal} : !cs.manual && (cs.auto || cs.home) ? 'home' : aim ? {...snapCam(), dist: aimGoal().dist, heart: true} : snapCam(); aim = null;
        savedWhole = cs.whole; if (cs.manual && overview()) cs.whole = true; // beside an open panel one sees the whole picture
        const yaw = cs.auto && !cs.manual ? baseYaw() : cam.yaw, pitch = cs.auto && !cs.manual ? basePitch() : cam.pitch;
        panelGoal = {...(overview() ? around : fit)(yaw, pitch)};
      }
    } else if (!open && wasSide) {
      wasSide = false; panelEaseUntil = E.now + .55;
      const back = !cardActive && !cs.drag && panelSaved; panelSaved = null;
      if (back === 'home') goHome(); else if (back === 'heart') recentre();
      // Only turned while the panel was open: the heart comes back, the distance stays.
      else if (!back && cs.whole && cs.manual && overview()) { cs.whole = false; recentre(0, true); }
      else {
        cs.whole = Boolean(back) && savedWhole;
        // The heart was on its way when the panel opened. Its place is that of the window without the panel.
        if (back?.heart) { const f = around(back.yaw, back.pitch); panelGoal = cs.whole ? f : heartAt(f, back.dist); } else panelGoal = back || null;
      }
    } else if (changed) {
      panelEaseUntil = E.now + .55;
      if (open && !cardActive && panelGoal) {
        const yaw = cs.auto && !cs.manual ? baseYaw() : cam.yaw, pitch = cs.auto && !cs.manual ? basePitch() : cam.pitch;
        panelGoal = {...(overview() ? around : fit)(yaw, pitch)};
      }
    }
    zmaxAt = -9;
  }

  // The shape of the window has a goal, and the rings glide to it. With reduced motion, and before the first picture, the new places are taken at once.
  function syncLayout() {
    const upright = innerHeight > innerWidth * 1.05, ph = isPhoneScene(), turned = upright !== W.portrait || ph !== W.phone; W.portrait = upright; W.phone = ph;
    const goal = shapeOf(innerWidth, innerHeight); if (goal.wide === W.shape.wide && goal.small === W.shape.small && goal.low === (W.shape.low || 0)) return;
    if (!E.reduce && E.drawnFrames) { shaping = true; if (turned && W.mode !== 'project') goHome(); return; } // a turned phone shows the whole tree or all computers again, also after a drag
    E.fling?.off(); W.reshape(goal.wide, goal.small, OK, E.reduce, goal.low);
    // Agents go round the place where their planet or computer stands now, so they follow after it.
    for (const agents of [false, true]) { if (agents) W.place(OK, E.reduce); for (const o of W.objs) if (!o.route && (o.type === 'agent') === agents) { o.x = o.tx; o.y = o.ty; o.z = o.tz; } } E.fling?.step(0);
    lastTree = treeKey(); zmaxAt = -9; if (turned && W.mode !== 'project' || !cs.manual && !W.sel) goHome();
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
    if (shaping) { const next = {low: 0, ...W.shape}; shaping = !spring(next, shapeSpeed, shapeOf(innerWidth, innerHeight), dt); W.reshape(next.wide, next.small, OK, E.reduce, next.low); lastTree = treeKey(); gliding(); }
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

  // On the way home the heart stays on its place in the window, if it stood there.
  function camStep(dt) {
    const g = {...G}, a = !cs.rest && (cs.home || cs.auto && E.now >= cs.userUntil) && overview() && seen(cam, core()), f = a && a[2] > 1 && seen({...fit(baseYaw(), basePitch())}, core()), px = cam.h / 2 / TV, there = f && hypot(a[0] / a[2] - f[0] / f[2], a[1] / a[2] - f[1] / f[2]) * px < 2; Object.assign(G, g);
    moveCam(dt); if (there && !cs.manual && overview()) { const c = seen(cam, core()); hold(cam, [f[0] / f[2] * c[2], f[1] / f[2] * c[2], c[2]]); }
  }

  function moveCam(dt) {
    const was = cam.dist, sel = W.sel, held = E.fling?.held(), home = cs.home && (!sel || cs.free) && !cs.drag && !held, autoOn = cs.auto && !sel && !cs.drag && !held && E.now >= cs.userUntil;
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
      panelGoal = aim = null; cs.whole = false; fit(baseYaw(), basePitch());
      if (E.reduce || E.drawnFrames === 0) {
        Object.assign(cam, G); cs.home = false; cs.rest = true;
      } else if (camGlide && (!panelFast || camGlide.arc || camGlide.calm)) {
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
      // A turn that starts from the whole picture keeps it whole: the distance follows until somebody zooms, shifts or opens a card.
      if (sel && !cs.free) cs.whole = false;
      if (aim && !overview()) aim = null;
      if (aim) aimStep(dt); else if (cs.whole && cs.manual && !sel && overview()) { const f = around(cam.yaw, cam.pitch), k = E.reduce ? 1 : 1 - exp(-dt * 12); cam.dist += (f.dist - cam.dist) * k; cam.tx += (f.tx - cam.tx) * k; cam.ty += (f.ty - cam.ty) * k; cam.tz += (f.tz - cam.tz) * k; }
      if (W.mode !== 'project') cam.pitch += (clamp(cam.pitch, .06, 1.5) - cam.pitch) * (1 - exp(-dt * 6)); // a pitch that Planet left behind comes back into the limits
      turn(cs.vy * dt, cs.vp * dt); const d = exp(-dt * 4.5); cs.vy *= d; cs.vp *= d;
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
        const [fx, fy, fz] = sel.add || [0, 0, 0]; cam.tx += (sel.x - fx - cam.tx) * k; cam.ty += (sel.y - fy - cam.ty) * k; cam.tz += (sel.z - fz - cam.tz) * k;
        if (cs.flyDist) { cam.dist += (cs.flyDist - cam.dist) * (1 - exp(-dt * 3.2)); if (abs(cam.dist - cs.flyDist) < .3) cs.flyDist = 0; }
      }
    }
    cam.dist = cs.manual || panelGoal ? max(9, cam.dist) : clamp(cam.dist, 9, max(zoomMax(), was)); // the limit stops the way out, it never pulls the picture closer
  }

  return {
    planeAt, turn, centre, zoom, TV, G, shiftOf, fit, basePitch, baseYaw, zoomMax, camStep, takeover, goHome, recentre, pan, syncLayout, stepShape, onWindow, onMargins, relayout, stepObjects, clearPanelSaved, treeKey,
    isGliding: () => shaping || Boolean(shown) || E.now < glideUntil || E.now < panelEaseUntil || Boolean(panelGoal || aim),
    checkTree: () => { const tree = treeKey(); if (tree && tree !== lastTree && (W.mode === 'boss' || !cs.manual && !W.sel)) goHome(); lastTree = tree; }, // in the Machine view a camera that the user moved stays
    syncTree: () => { lastTree = treeKey(); },
  };
}
