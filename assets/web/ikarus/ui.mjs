// Ikarus page, part 4: boot, camera, input, labels and the HUD. All page text goes in through textContent.
import {TAU, sin, cos, abs, min, max, exp, PI, hypot, clamp, lerp, easeIO, mulberry, hex, createRenderer, createCamera, Cloud} from './gl.mjs';
import {addDrawing} from './draw.mjs';
import {addIcons} from './icons.mjs';
import {addBoard} from './board.mjs';
import {addLabels} from './labels.mjs';
import {makeCardFiller} from './card.mjs';
import {attachSheet} from './sheets.mjs';
import {pickAt} from './pick.mjs';
import {createUiState} from './ui-state.mjs';

const KINDS = [['files', 'files'], ['run', 'commands'], ['model', 'model'], ['talk', 'messages'], ['world', 'web · GitHub'], ['you', 'you']];
// `makeWorld` gets the world options and returns the world. `tag` gives the line under the title.
export function boot(THEME, makeWorld, tag) {
  const $ = id => document.getElementById(id), round = Math.round;
  const el = (tag, cls, txt) => { const e = document.createElement(tag); if (cls) e.className = cls; if (txt !== undefined) e.textContent = txt; return e; };
  const glc = $('gl'), ov = $('ov'), g2 = ov.getContext('2d'), card = $('card'), board = $('board'), dz = $('dz');
  let R = null; try { R = createRenderer(glc); } catch (err) { console.error(String(err)); }
  if (!R) { $('nogl').hidden = false; return null; }
  const reduce = matchMedia('(prefers-reduced-motion: reduce)').matches, HQ = /hq/.test(location.hash), isPhone = () => innerWidth < 720, isPhoneScene = () => min(innerWidth, innerHeight) < 720;
  document.body.classList.toggle('touch', matchMedia('(pointer:coarse)').matches);
  const cam = createCamera(), W = makeWorld({seed: THEME.seed, maxHero: isPhone() ? 2 : 3});
  if (THEME.path) W.path = THEME.path;
  // a low camera squeezes the depth axis, so the layout stretches it to fill the screen
  W.vs = clamp(.7 / sin(THEME.cam.pitch), 1, 1.45);
  const C = {}, rs = document.documentElement.style;
  for (const k in THEME.colors) { C[k] = hex(THEME.colors[k]); rs.setProperty('--c-' + k, THEME.colors[k]); }
  for (const s in THEME.state) rs.setProperty('--s-' + s, THEME.colors[THEME.state[s]]);
  for (const k in THEME.css || {}) rs.setProperty('--' + k, THEME.css[k]);
  const uiState = createUiState(), saved = uiState.get();
  const E = {W, R, cam, C, THEME, reduce, t: 0, ta: 0, dt: 0, now: 0, phone: isPhone(), dens: 1, bossK: 0, tmp: [0, 0, 0], frames: 0, uiState};
  const ui = {labels: saved.view.labels}, cs = {auto: saved.view.auto, userUntil: 0, home: false, free: false, flyDist: 0, vy: 0, vp: 0, drag: false, m: {l: 12, r: 12, t: 84, b: 110}};
  E.ui = ui; E.cs = cs; window.__ikarus = E;
  let pendingCard = saved.card.id, glideUntil = 0, lastTree = '';

  addDrawing(E); const icons = addIcons(E, g2);
  // ---- camera: it frames the fleet itself until the operator touches it. cs.home flies back to the full default view, also with Auto off.
  const TV = Math.tan(cam.fov / 2), G = {yaw: 0, pitch: 0, dist: 0, tx: 0, ty: 0, tz: 0}; cs.goal = G;
  function fit(yaw, pitch) { const cp = cos(pitch), sp = sin(pitch), sy = sin(yaw), cy = cos(yaw), S = W.fitSpheres(), w = cam.w, h = cam.h, m = cs.m;
    let x0 = 1e9, x1 = -1e9, y0 = 1e9, y1 = -1e9, zs = 0;
    for (const s of S) { s.xr = s.x * cy - s.z * sy; s.yu = -s.x * sy * sp + s.y * cp - s.z * cy * sp; s.zb = s.x * cp * sy + s.y * sp + s.z * cp * cy; x0 = min(x0, s.xr - s.r); x1 = max(x1, s.xr + s.r); y0 = min(y0, s.yu - s.r); y1 = max(y1, s.yu + s.r); zs += s.zb; }
    const cz = zs / S.length, th = TV * w / h, fx = max(.25, (w - m.l - m.r) / w), fy = max(.25, (h - m.t - m.b) / h), cxn = (m.l - m.r) / w, cyn = (m.b - m.t) / h; let ax = (x0 + x1) / 2, ay = (y0 + y1) / 2, d = 70;
    for (let it = 0; it < 5; it++) { let nx0 = 1e9, nx1 = -1e9, ny0 = 1e9, ny1 = -1e9;
      for (const s of S) { const dep = max(4, d - (s.zb - cz)), kx = 1 / (dep * th), ky = 1 / (dep * TV); nx0 = min(nx0, (s.xr - ax - s.r) * kx); nx1 = max(nx1, (s.xr - ax + s.r) * kx); ny0 = min(ny0, (s.yu - ay - s.r) * ky); ny1 = max(ny1, (s.yu - ay + s.r) * ky); }
      ax += ((nx0 + nx1) / 2 - cxn) * d * th; ay += ((ny0 + ny1) / 2 - cyn) * d * TV; d = max(12, d * max((nx1 - nx0) / (2 * fx), (ny1 - ny0) / (2 * fy))); }
    G.yaw = yaw; G.pitch = pitch; G.dist = d; G.tx = cy * ax - sy * sp * ay + cp * sy * cz; G.ty = cp * ay + sp * cz; G.tz = -sy * ax - cy * sp * ay + cp * cy * cz; return G; }
  const basePitch = () => W.portrait ? THEME.cam.pitchP : THEME.cam.pitch;
  const baseYaw = () => W.mode === 'boss' ? 0 : THEME.cam.yaw || 0;
  let zmax = 340, zmaxAt = -9; const zoomMax = E.zoomMax = () => { if (E.now - zmaxAt > .5) { zmaxAt = E.now; zmax = max(fit(baseYaw(), basePitch()).dist * 1.5, 40); } return zmax; };
  function camStep(dt) { const sel = W.sel, home = cs.home && (!sel || cs.free) && !cs.drag, autoOn = cs.auto && !sel && !cs.drag && E.now >= cs.userUntil;
    if (autoOn || home) { fit(baseYaw(), basePitch()); const k = 1 - exp(-dt * (home || E.now < glideUntil ? 3.4 : 1.5));
      let dy = (cam.yaw - G.yaw) % TAU; if (dy > PI) dy -= TAU; if (dy < -PI) dy += TAU;
      const off = max(abs(dy) / .03, abs(cam.pitch - G.pitch) / .03, abs(cam.dist - G.dist) / (G.dist * .05), hypot(cam.tx - G.tx, cam.ty - G.ty, cam.tz - G.tz) / (G.dist * .05));
      if (home || E.now < glideUntil || off > 1) cs.rest = false; else if (off < .3) cs.rest = true;
      if (cs.rest && !home) { cs.vy = cs.vp = 0; } else {
        cam.yaw = G.yaw + dy * (1 - k); cam.pitch += (G.pitch - cam.pitch) * k; cam.dist += (G.dist - cam.dist) * k;
        cam.tx += (G.tx - cam.tx) * k; cam.ty += (G.ty - cam.ty) * k; cam.tz += (G.tz - cam.tz) * k; cs.vy = cs.vp = 0; }
      if (home && abs(dy) < .01 && abs(cam.pitch - G.pitch) < .01 && abs(cam.dist - G.dist) < 2 && hypot(cam.tx - G.tx, cam.ty - G.ty, cam.tz - G.tz) < 2) cs.home = false; }
    else { cam.yaw += cs.vy * dt; cam.pitch += cs.vp * dt; const d = exp(-dt * 4.5); cs.vy *= d; cs.vp *= d;
      if (sel && !cs.free) { const th = TV * cam.w / cam.h, m = cs.m, ox = (m.l - m.r) / cam.w * cam.dist * th, oy = (m.t - m.b) / cam.h * cam.dist * TV, r = cam.right, u = cam.up, k = 1 - exp(-dt * 4.5);
        cam.tx += (sel.x - r[0] * ox + u[0] * oy - cam.tx) * k; cam.ty += (sel.y - r[1] * ox + u[1] * oy - cam.ty) * k; cam.tz += (sel.z - r[2] * ox + u[2] * oy - cam.tz) * k;
        if (cs.flyDist) { cam.dist += (cs.flyDist - cam.dist) * (1 - exp(-dt * 3.2)); if (abs(cam.dist - cs.flyDist) < .3) cs.flyDist = 0; } } }
    cam.pitch = clamp(cam.pitch, .06, 1.5); cam.dist = clamp(cam.dist, 9, zoomMax()); }
  const takeover = () => { cs.userUntil = E.now + 10; cs.home = false; };
  const goHome = () => { cs.home = true; cs.userUntil = 0; cs.vy = cs.vp = 0; };
  const fitAll = () => { select(null); goHome(); };
  function pan(dx, dy) { const u = cam.dist * TV * 2 / innerHeight, r = cam.right, up = cam.up; cs.free = true; cs.flyDist = 0;
    cam.tx += up[0] * dy * u - r[0] * dx * u; cam.ty += up[1] * dy * u; cam.tz += up[2] * dy * u - r[2] * dx * u;
    const l = hypot(cam.tx, cam.ty, cam.tz); if (l > 120) { cam.tx *= 120 / l; cam.ty *= 120 / l; cam.tz *= 120 / l; } }
  const treeKey = () => W.mode === 'boss' ? 'boss;' + W.agents.map(a => [a.id, a.boss?.id, a.tx, a.ty, a.tz].join(',')).join(';') : '';
  function syncLayout() {
    const m = cs.m, freeW = max(1, innerWidth - m.l - m.r), freeH = max(1, innerHeight - m.t - m.b);
    const dzHalfDesk = !E.phone && !dz.hidden && dz.dataset.full !== '1';
    const pt = dzHalfDesk ? freeH > freeW * 0.9 : innerHeight > innerWidth * 1.05, ph = isPhoneScene();
    if (pt !== W.portrait || ph !== W.phone) { W.portrait = pt; W.phone = ph; W.layout(W.mode); glideUntil = E.now + 3; if (W.mode === 'boss' || (!W.sel && !cs.drag)) goHome(); lastTree = treeKey(); zmaxAt = -9; }
  }

  // ---- input: drag turns, right/middle/Shift-drag pans; on touch one finger turns and pinch/two-finger pan measure from gesture start so zoom limits keep spread and pivot; tap picks or closes half-open Decisions.
  const ptrs = new Map(); let tap = null, pinch = null, lastEmpty = -9, lastMoveT = 0;
  const pair = () => { const [a, b] = [...ptrs.values()]; return {d: hypot(a.x - b.x, a.y - b.y), x: (a.x + b.x) / 2, y: (a.y + b.y) / 2}; };
  const pick = E.pick = (x, y) => pickAt(W.objs, cam.project, x, y, E.phone);
  ov.addEventListener('pointerdown', e => { ov.setPointerCapture(e.pointerId); ptrs.set(e.pointerId, {x: e.clientX, y: e.clientY, pan: e.button === 1 || e.button === 2 || e.shiftKey}); takeover(); cs.vy = cs.vp = 0; pinch = null;
    tap = ptrs.size === 1 ? {x: e.clientX, y: e.clientY, t: performance.now()} : null; ov.style.cursor = e.button === 1 || e.button === 2 || e.shiftKey ? 'move' : 'grabbing'; });
  ov.addEventListener('contextmenu', e => e.preventDefault()); ov.addEventListener('mousedown', e => { if (e.button === 1) e.preventDefault(); });
  ov.addEventListener('pointermove', e => { const p = ptrs.get(e.pointerId); if (!p) return; const dx = e.clientX - p.x, dy = e.clientY - p.y, now = performance.now(), dtm = max(.008, (now - lastMoveT) / 1000); lastMoveT = now; takeover();
    if (ptrs.size === 1) { if (tap && hypot(e.clientX - tap.x, e.clientY - tap.y) > 8) tap = null; if (!tap && p.pan) { cs.drag = true; pan(dx, dy); } else if (!tap) { cs.drag = true; if (W.sel && card.hidden) { cs.free = true; cs.flyDist = 0; } const ry = -dx * .0055, rp = dy * .0045; cam.yaw += ry; cam.pitch = clamp(cam.pitch + rp, .06, 1.5); cs.vy = lerp(cs.vy, ry / dtm, .5); cs.vp = lerp(cs.vp, rp / dtm, .5); } p.x = e.clientX; p.y = e.clientY; }
    else if (ptrs.size === 2) { const a = pair(); p.x = e.clientX; p.y = e.clientY; const b = pair(); pinch ??= {dist: cam.dist, d: a.d, x: a.x, y: a.y, t: [cam.tx, cam.ty, cam.tz]};
      if (pinch.d > 0 && b.d > 0) { cam.dist = clamp(pinch.dist * pinch.d / b.d, 9, zoomMax()); cs.flyDist = 0; } [cam.tx, cam.ty, cam.tz] = pinch.t; pan(b.x - pinch.x, b.y - pinch.y); cs.drag = true; } });
  const up = e => { if (!ptrs.delete(e.pointerId)) return; pinch = null; if (ptrs.size) return; ov.style.cursor = 'grab'; if (performance.now() - lastMoveT > 90) cs.vy = cs.vp = 0; if (reduce) cs.vy = cs.vp = 0; cs.drag = false;
    if (tap && e.type === 'pointerup' && e.button === 0 && performance.now() - tap.t < 350) {
      if (!dz.hidden && dz.dataset.full !== '1' && E.closeDecisions) { E.closeDecisions(); }
      else { const o = pick(e.clientX, e.clientY); if (o) select(o); else { if (E.now - lastEmpty < .4) fitAll(); else closeCard(); lastEmpty = E.now; } }
    } tap = null; };
  ov.addEventListener('pointerup', up); ov.addEventListener('pointercancel', up); ov.addEventListener('lostpointercapture', up);
  addEventListener('blur', () => { ptrs.clear(); pinch = null; tap = null; cs.drag = false; ov.style.cursor = 'grab'; });
  ov.addEventListener('wheel', e => { e.preventDefault(); takeover(); if (W.sel && card.hidden) cs.free = true; cam.dist = clamp(cam.dist * exp(e.deltaY * (e.ctrlKey ? .01 : .0012)), 9, zoomMax()); cs.flyDist = 0; }, {passive: false});
  ov.addEventListener('keydown', e => { const k = e.key; let used = true;
    if (e.shiftKey && k.startsWith('Arrow')) pan(k === 'ArrowLeft' ? 48 : k === 'ArrowRight' ? -48 : 0, k === 'ArrowUp' ? 48 : k === 'ArrowDown' ? -48 : 0);
    else if (k === 'ArrowLeft') cam.yaw -= .12; else if (k === 'ArrowRight') cam.yaw += .12; else if (k === 'ArrowUp') cam.pitch += .08; else if (k === 'ArrowDown') cam.pitch -= .08;
    else if (k === '+' || k === '=') { cam.dist *= .88; cs.flyDist = 0; } else if (k === '-' || k === '_') { cam.dist *= 1.14; cs.flyDist = 0; } else if (k === 'Home') { fitAll(); e.preventDefault(); return; } else used = false;
    if (used) { e.preventDefault(); takeover(); } });
  addEventListener('keydown', e => { if (e.key === 'Escape') { if (!card.hidden) closeCard(); else if (!board.hidden) bd.toggle(false); } });

  // ---- labels & HUD
  const lb = addLabels(E, g2, {cs, ui, icons});
  const setTxt = (n, v) => { v = String(v); if (n.textContent !== v) n.textContent = v; }, pct = p => p === null ? 'unknown' : round(p * 100) + ' %';
  const fill = (b, p, quiet = false) => { const unknown = typeof p !== 'number'; b.dataset.unknown = unknown ? '1' : ''; b.title = unknown && !quiet ? 'progress unknown' : ''; b.firstElementChild.style.width = unknown ? '' : round(p * 100) + '%'; };
  const shimmer = btn => { if (reduce) return; btn.classList.remove('shimmer'); void btn.offsetWidth; btn.classList.add('shimmer'); };
  const gNeed = $('g-need'), gDone = $('g-done'), gWork = $('g-work'), glance = $('glance'), worldBadge = $('world');
  const bAuto = $('b-auto'), bBoard = $('b-board'), bLabels = $('b-labels');
  for (const [k, word] of KINDS.concat(THEME.colors.over ? [['ok', 'task done'], ['over', 'overage']] : [])) { const s = el('span'), i = el('i'); i.style.setProperty('--k', THEME.colors[k]); s.append(i, document.createTextNode(word)); $('legend').append(s); }
  function margins() {
    const m = cs.m, tb = $('top').getBoundingClientRect().bottom, bt = $('bottom').getBoundingClientRect().top;
    const sheetOpen = E.phone && (!board.hidden || !card.hidden || !dz.hidden);
    document.body.classList.toggle('sheet-open', sheetOpen);
    m.t = tb + 10; m.b = sheetOpen ? 16 : innerHeight - bt + 10; m.l = m.r = 12;
    rs.setProperty('--th', round(tb + 10) + 'px'); rs.setProperty('--bh', round(innerHeight - bt + 8) + 'px');
    if (!card.hidden && card.dataset.full !== '1') { if (E.phone) m.b = max(m.b, innerHeight - card.getBoundingClientRect().top + 6); else m.r = card.offsetWidth + 28; }
    if (!board.hidden && board.dataset.full !== '1') { if (E.phone) m.b = max(m.b, innerHeight - board.getBoundingClientRect().top + 6); else m.l = board.offsetWidth + 28; }
    if (!dz.hidden && dz.dataset.full !== '1') { if (E.phone) m.b = max(m.b, innerHeight - dz.getBoundingClientRect().top + 6); else m.l = min(dz.offsetWidth + 28, round(innerWidth * .72)); }
    zmaxAt = -9; syncLayout();
  }
  E.margins = margins;
  const bd = addBoard(E, {$, el, setTxt, pct, fill, margins, select: o => select(o)});
  const fillCard = makeCardFiller(E, {$, el, setTxt, pct, fill, KINDS});
  const cardSheet = attachSheet({
    panel: card, grip: $('card-grip'), fullBtn: $('card-full'), defaultFrac: 0.46,
    initialHeight: saved.card.height, initialFull: saved.card.full,
    onChange: ({height, full}) => uiState.update(s => { s.card.height = height; s.card.full = full; }),
    onLayout: margins,
  });
  function select(o, {openCard = true, quiet = false} = {}) { if (o && o.phase === 'gone') return; bd.ret = false; const had = Boolean(W.sel || !card.hidden); W.sel = o;
    if (!quiet) { pendingCard = null; uiState.update(s => { s.card.id = o && openCard ? o.id : null; }); }
    if (!o) { cs.flyDist = 0; cs.free = false; if (!card.hidden) card.hidden = true; if (had) { margins(); goHome(); } return; }
    if (openCard) { if (E.phone && !board.hidden) bd.toggle(false); card.hidden = false; cardSheet.apply(); fillCard(); } else if (!card.hidden) card.hidden = true;
    margins(); cs.home = false; cs.free = false;
    cs.flyDist = (o.type === 'project' || o.type === 'machine' ? 58 : o.type === 'core' ? 50 : 42) * (W.portrait ? 1.3 : 1); }
  E.select = select;
  function closeCard() { const back = bd.ret; select(null); if (back) bd.toggle(true); }
  function setMode(mode) { W.layout(mode); uiState.update(s => { s.view.mode = mode; }); glideUntil = E.now + 3.2;
    if (mode === 'boss' || (!E.phone && !dz.hidden && dz.dataset.full !== '1' && card.hidden)) { cs.free = true; cs.flyDist = 0; goHome(); }
    lastTree = treeKey();
    for (const b of document.querySelectorAll('.seg button[data-mode]')) b.setAttribute('aria-pressed', String(b.dataset.mode === mode));
    if (!board.hidden) bd.build(); }
  E.setMode = setMode;
  for (const b of document.querySelectorAll('.seg button[data-mode]')) b.addEventListener('click', () => setMode(b.dataset.mode));
  bAuto.addEventListener('click', () => { cs.auto = !cs.auto; cs.userUntil = 0; bAuto.setAttribute('aria-pressed', String(cs.auto)); shimmer(bAuto); uiState.update(s => { s.view.auto = cs.auto; }); hud(); });
  bBoard.addEventListener('click', () => { shimmer(bBoard); bd.toggle(); }); $('board-close').addEventListener('click', () => bd.toggle(false)); $('card-close').addEventListener('click', closeCard);
  $('b-home').addEventListener('click', fitAll);
  bLabels.addEventListener('click', () => { ui.labels = !ui.labels; bLabels.setAttribute('aria-pressed', String(ui.labels)); shimmer(bLabels); uiState.update(s => { s.view.labels = ui.labels; }); });
  let needIdx = 0; gNeed.addEventListener('click', () => { const n = W.needs(); if (n.length) select(n[needIdx++ % n.length]); else bd.toggle(true); });
  gDone.addEventListener('click', () => bd.toggle(true)); gWork.addEventListener('click', () => bd.toggle(true, 'state'));
  function hud() {
    const n = W.needs().length, known = W.fleetProgress(), p = round(known * 100), busy = W.busy(), left = cs.userUntil - E.now;
    const words = [W.countText?.(W.agents), W.lastFinish?.()].filter(Boolean).join(', ');
    setTxt(gNeed.firstElementChild, n); gNeed.classList.toggle('hot', n > 0); gNeed.classList.toggle('zero', n === 0);
    setTxt(gDone.firstElementChild, known === null ? '–' : p + '%'); setTxt(gDone.children[1], known === null ? 'untracked' : 'done');
    gDone.classList.toggle('zero', known === null); gDone.dataset.unknown = known === null ? '1' : '';
    gDone.style.setProperty('--fp', known === null ? '0%' : p + '%');
    gDone.title = 'How far the open work is' + (words ? ', ' + words : '') + '. Press for Agents.';
    setTxt(gWork.firstElementChild, busy); gWork.classList.toggle('zero', busy === 0);
    const isDemo = document.body.classList.contains('demo'), offline = !isDemo && W.link === false;
    if (!isDemo) { setTxt(worldBadge, offline ? 'Reconnecting' : 'Live'); document.body.dataset.link = offline ? 'offline' : 'live'; }
    const allStale = !isDemo && (offline || (W.machines.length > 0 && W.machines.every(m => m.feed?.status === 'unavailable')));
    glance.dataset.stale = allStale ? '1' : '';
    setTxt($('tag'), tag(W));
    const sep = E.phone ? ' ' : ': ';
    setTxt(bAuto, 'Auto' + sep + (!cs.auto ? 'off' : W.sel ? 'paused' : left > 0 ? (E.phone ? '' : 'in ') + Math.ceil(left) + ' s' : 'on'));
    if (!card.hidden) fillCard(); if (!board.hidden) bd.refresh();
  }

  // ---- loop
  let scale = 1, last = performance.now(), acc = 0, nfr = 0, lastHud = 0;
  function resize() { E.phone = isPhone(); W.maxHero = E.phone ? 2 : 3;
    const dpr = min(devicePixelRatio || 1, 2); lb.scale(dpr); R.resize(max(2, round(innerWidth * dpr * scale)), max(2, round(innerHeight * dpr * scale))); ov.width = round(innerWidth * dpr); ov.height = round(innerHeight * dpr); cam.update(innerWidth, innerHeight); margins(); }
  const N = THEME.cloudN[E.phone ? 1 : 0], crnd = mulberry(THEME.seed + 99);
  const dress = o => { if (E.phone) o.r *= 1.2; if (o.type === 'agent') o.cloud = new Cloud(N, crnd, false); o.fresh = true; };
  let dirty = false; W.objs.forEach(dress); W.onAdd = o => { if (o) { dress(o); o.vis = 0; } dirty = true; };
  W.core.cloud = new Cloud(THEME.coreN[E.phone ? 1 : 0], crnd, true);
  W.portrait = innerHeight > innerWidth * 1.05; W.phone = isPhoneScene(); W.layout(saved.view.mode);
  bAuto.setAttribute('aria-pressed', String(cs.auto)); bLabels.setAttribute('aria-pressed', String(ui.labels));
  for (const b of document.querySelectorAll('.seg button[data-mode]')) b.setAttribute('aria-pressed', String(b.dataset.mode === saved.view.mode));
  const OK = THEME.orbit === undefined ? 1 : THEME.orbit;
  const restoreCard = () => { if (!pendingCard) return; const o = W.objs.find(x => x.id === pendingCard && x.phase !== 'gone');
    if (o) { pendingCard = null; select(o, {quiet: true}); }
    else if (W.hasState === true) { pendingCard = null; uiState.update(s => { if (s.card.id) s.card.id = null; }); } };
  const settle = () => { const put = agent => { for (const o of W.objs) if (o.fresh && (o.type === 'agent') === agent) { o.x = o.tx; o.y = o.ty; o.z = o.tz; if (agent) o.fresh = false; } };
    W.layout(W.mode); put(false); W.place(OK, reduce); put(true); for (const o of W.objs) o.fresh = false; dirty = false; restoreCard(); if (!board.hidden) bd.build();
    const tree = treeKey(); if (tree && tree !== lastTree) goHome(); lastTree = tree; hud(); };
  settle(); for (const o of W.objs) o.vis = o.tvis;
  if (THEME.init) THEME.init(E);
  resize(); if (saved.panel === 'board' && !(E.phone && !card.hidden)) bd.toggle(true); fit(baseYaw(), basePitch()); Object.assign(cam, G); cam.update(innerWidth, innerHeight); addEventListener('resize', resize);
  if (typeof ResizeObserver === 'function') { const ro = new ResizeObserver(margins); ro.observe($('top')); ro.observe($('bottom')); }
  hud();
  function tick(nowMs) { requestAnimationFrame(tick); if (document.hidden) return;
    const gap = (nowMs - last) / 1000, real = clamp(gap, .001, 1), dt = min(real, .1); last = nowMs; if (gap > 1) W.epoch += gap - 1; E.now = nowMs / 1000; E.dt = dt; E.frames++;
    if (!HQ && E.frames > 20) { acc += dt; if (++nfr >= 20) { const avg = acc / nfr; acc = nfr = 0; if (avg > .028) { if (scale > .56) { scale = max(.55, scale - .15); resize(); } else E.dens = .5; } else if (avg < .017) { if (E.dens < 1) E.dens = 1; else if (scale < .99) { scale = min(1, scale + .1); resize(); } } } }
    for (let rest = real; rest > 1e-6; rest -= .1) W.step(min(rest, .1));
    E.t = W.t; E.ta = reduce ? 40 : W.t; if (dirty) settle(); W.place(OK, reduce);
    const kg = 1 - exp(-dt * 2.4), ka = 1 - exp(-dt * (E.now < glideUntil ? 2.4 : 9)), kd = exp(-dt * 3);
    for (const o of W.objs) { const k = o.type === 'agent' && o.anchor ? ka : kg; o.x += (o.tx - o.x) * k; o.y += (o.ty - o.y) * k; o.z += (o.tz - o.z) * k; o.vis += (o.tvis - o.vis) * kg; o.kick *= kd; }
    E.bossK += ((W.mode === 'boss' ? 1 : 0) - E.bossK) * kg;
    if (!reduce || E.frames < 90) { for (const a of W.agents) a.cloud.step(E.t, dt, a.state === 'work' ? 2 : a.state === 'think' || a.state === 'done' || a.state === 'harvest' || (a.state === 'gone' && a.end === 'harvest') ? 1 : 0); const b = W.busy(); W.core.cloud.step(E.t, dt, b >= 8 ? 2 : b >= 4 ? 1 : 0); }
    camStep(dt); cam.update(innerWidth, innerHeight);
    R.begin(); THEME.background(E);
    if (E.bossK > .02) for (const a of W.agents) { const b = a.boss || W.hubs.you; R.seg(a.x, a.y, a.z, b.x, b.y, b.z, -1.2, .62, .72, 1, .1 * E.bossK, .42 * E.bossK); }
    for (const o of W.objs) if (o.vis > .02) THEME.draw[o.type](E, o);
    for (const f of W.flights) { const k = easeIO(clamp((W.t - f.t0) / f.dur, 0, 1));
      if (reduce) { const c = C[f.kc], a = (1 - k) * .7; R.seg(f.from.x, f.from.y, f.from.z, f.to.x, f.to.y, f.to.z, f.hero ? -1.6 : -.9, c[0], c[1], c[2], a * .3, a); } else THEME.flight(E, f, k); }
    if (THEME.wake && !reduce) for (const x of W.wakes) THEME.wake(E, x.f, clamp((W.t - x.t0) / .7, 0, 1));
    for (const x of W.fx) { if (x.type === 'note') continue; const k = clamp((W.t - x.t0) / x.life, 0, 1); if (!(THEME.fx && THEME.fx(E, x, k))) E.fxDefault(x, k); }
    if (W.sel && W.sel.state === 'gone' && W.t - W.sel.phaseT > 3.4) select(null);
    if (W.sel && W.sel.vis > .3 && !W.sel.drawn) { const o = W.sel, s = max(o.r * 2.3, 16 * E.px(o)); E.bbArc(o.x, o.y, o.z, s, E.now * .6, E.now * .6 + TAU * .22, -1.4, [1, 1, 1], .8, 40); E.bbArc(o.x, o.y, o.z, s, E.now * .6 + PI, E.now * .6 + PI + TAU * .22, -1.4, [1, 1, 1], .8, 40); }
    if (cs.drag) { const u = cam.dist * TV * 2 / innerHeight; R.sp(cam.tx, cam.ty, cam.tz, 9 * u, 1, 1, 1, .7, 3); R.sp(cam.tx, cam.ty, cam.tz, 2.5 * u, 1, 1, 1, .9, 1); }
    R.end(cam, THEME.look, E.ta); lb.draw();
    if (nowMs - lastHud > 250) { lastHud = nowMs; hud(); } }
  requestAnimationFrame(tick);
  return E;
}
