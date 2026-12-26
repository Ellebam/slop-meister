// Ikarus page, part 4: boot, camera, input, labels and the HUD. All page text goes in through textContent.
import {TAU, sin, cos, abs, min, max, exp, PI, hypot, clamp, lerp, easeIO, mulberry, hex, createRenderer, createCamera} from './gl.mjs';
import {shownName} from './sim.mjs';
import {createCameraRig} from './camera.mjs';
import {Cloud} from './cloud.mjs';
import {addDrawing, addPlayback} from './draw.mjs';
import {addIcons} from './icons.mjs';
import {addBoard} from './board.mjs';
import {addLabels} from './labels.mjs';
import {makeCardFiller} from './card.mjs';
import {attachSheet} from './sheets.mjs';
import {pickAt} from './pick.mjs';
import {createFling} from './fling.mjs';
import {createUiState} from './ui-state.mjs';
import {shapeOf, sizeOf} from './rings.mjs';

const KINDS = [['files', 'files'], ['run', 'commands'], ['model', 'model'], ['talk', 'messages'], ['world', 'web · GitHub'], ['you', 'you']];
// `makeWorld` gets the world options and returns the world. `tag` gives the line under the title.
export function boot(THEME, makeWorld, tag) {
  const $ = id => document.getElementById(id), round = Math.round;
  const el = (tag, cls, txt) => { const e = document.createElement(tag); if (cls) e.className = cls; if (txt !== undefined) e.textContent = txt; return e; };
  let glc = $('gl'); const ov = $('ov'), g2 = ov.getContext('2d'), card = $('card'), board = $('board'), dz = $('dz');
  // Set the backing size before context creation to avoid reallocating it during shader compilation.
  const initialDpr = min(devicePixelRatio || 1, 2); glc.width = round(innerWidth * initialDpr); glc.height = round(innerHeight * initialDpr);
  let R = null; try { R = createRenderer(glc); } catch (err) { console.error(String(err)); }
  $('nogl').hidden = Boolean(R); if (!R) { glc.replaceWith(glc.cloneNode(false)); return null; } // a canvas keeps its lost context, so the next start needs a new one
  let baseSp = R.sp;
  const reduce = matchMedia('(prefers-reduced-motion: reduce)').matches, HQ = /hq/.test(location.hash), isPhone = () => innerWidth < 720, isPhoneScene = () => min(innerWidth, innerHeight) < 720;
  document.body.classList.toggle('touch', matchMedia('(pointer:coarse)').matches);
  const cam = createCamera(), W = makeWorld({seed: THEME.seed, maxHero: isPhone() ? 2 : 3});
  if (THEME.path) W.path = THEME.path;
  W.shape = shapeOf(innerWidth, innerHeight); // before the first margins, so the size of a phone counts once
  const C = {}, rs = document.documentElement.style;
  for (const k in THEME.colors) { C[k] = hex(THEME.colors[k]); rs.setProperty('--c-' + k, THEME.colors[k]); }
  for (const s in THEME.state) rs.setProperty('--s-' + s, THEME.colors[THEME.state[s]]);
  for (const k in THEME.css || {}) rs.setProperty('--' + k, THEME.css[k]);
  const uiState = createUiState(), saved = uiState.get();
  const E = {W, R, cam, C, THEME, reduce, t: 0, ta: 0, dt: 0, now: 0, phone: isPhone(), dens: 1, bossK: 0, tmp: [0, 0, 0], frames: 0, drawnFrames: 0, uiState};
  const firstPaintDeadline = performance.now() + 100;
  let sceneDirty = true, woke = false, rafPending = 0, restTimer = 0, rested = 0, stopped = false;
  const schedule = () => { if (!stopped && !rafPending && !restTimer) rafPending = requestAnimationFrame(tick); };
  // After a slow frame the page rests as long as the frame took, so a tap always finds free time. The browser paints after tick, so the frame ends when a timer can run again.
  // The rest is two seconds at most, because a phone can sleep between the two.
  const restAfter = started => { const cost = min(performance.now() - started, 2000); if (cost < 50 || restTimer) return;
    cancelAnimationFrame(rafPending); rafPending = 0; rested = cost; restTimer = setTimeout(() => { restTimer = 0; schedule(); }, cost); };
  E.markDirty = () => {
    sceneDirty = true;
    if (rafPending && !E.frames && W.hasState) { cancelAnimationFrame(rafPending); tick(performance.now()); }
    else schedule();
  };
  E.wake = () => { woke = true; schedule(); };
  const ui = {labels: saved.view.labels}, cs = {auto: saved.view.auto, userUntil: 0, home: false, free: false, manual: false, flyDist: 0, vy: 0, vp: 0, drag: false, m: {l: 12, r: 12, t: 84, b: 110}};
  E.ui = ui; E.cs = cs; window.__ikarus = E;
  let pendingCard = saved.card.id;

  addDrawing(E); const icons = addIcons(E, g2);
  const OK = THEME.orbit === undefined ? 1 : THEME.orbit, ptrs = new Map();
  const rig = createCameraRig({E, W, cam, cs, ptrs, isPhoneScene, dz, board, OK});
  const {TV, G, shiftOf, fit, basePitch, baseYaw, zoomMax, camStep, takeover, goHome, pan, syncLayout} = rig;
  const playback = addPlayback(E, $, o => select(o, {openCard: false}));
  const fitAll = () => { release(); const calm = !card.hidden; select(null); clearTimeout(resting); tap = pinch = null; ov.style.cursor = 'grab'; goHome(0, calm, true); };
  E.relayout = () => { rig.relayout(W.mode); E.markDirty(); };

  // ---- input: drag turns, right/middle/Shift-drag pans; on touch one finger turns and pinch/two-finger pan measure from gesture start so zoom limits keep spread and pivot; tap picks or closes half-open Decisions.
  // A pull that starts on a thing takes it at once, a pull beside it turns the view.
  const fling = E.fling = createFling({E, W, cam, planeAt: rig.planeAt, tv: TV, margins: () => cs.m, reduce}); let keyed = null;
  const say = txt => { $('say').textContent = txt; };
  // What the keyboard holds falls back: on Enter, Space or Escape, on the way home and when the picture loses the focus.
  const release = () => { const o = keyed; keyed = null; if (!o || fling.held() !== o) return; say(shownName(o) + ' falls back.'); fling.letGo(); E.markDirty(); };
  // A thing in flight wins over one that rests below it: the eye follows the flight. Only the heart wins over what passes behind it.
  const thingAt = e => { const l = W.objs.filter(o => W.movable(o) || o === W.core && W.mode === 'project'), at = m => pickAt(m, cam.project, e.clientX, e.clientY, E.phone || e.pointerType === 'touch'); const o = at(l), f = o === W.core ? o : at(l.filter(o => o.fling)) || o; if (!f?.fling || W.mode !== 'project') return f; const c = cam.project(W.core.x, W.core.y, W.core.z), q = cam.project(f.x, f.y, f.z); return c && q && q.w >= c.w && hypot(c.x - e.clientX, c.y - e.clientY) < W.core.r * c.s * 1.2 ? W.core : f; };
  // The line of a drawn ring under the point. The mouse takes it at once, a finger has to rest on it, because on a phone a pull that turns the view often starts on one.
  const ringAt = (x, y, reach) => { if (W.mode !== 'project' || !W.rings) return null; let best = null, near = reach; W.rings.forEach(([a, b, z0 = 0], k) => { const g = fling.rings[k].add || [0, 0, 0]; let p = null; for (let i = 0; i <= 96; i++) { const t = i / 96 * TAU, q = cam.project(g[0] + a * sin(t), g[1], g[2] + z0 + b * cos(t));
    if (p && q) { const dx = q.x - p.x, dy = q.y - p.y, u = clamp(((x - p.x) * dx + (y - p.y) * dy) / (dx * dx + dy * dy || 1), 0, 1), d = hypot(p.x + dx * u - x, p.y + dy * u - y); if (d < near) { near = d; best = fling.rings[k]; } } p = q; } }); return best; }; E.ringAt = ringAt;
  const takeRing = (r, x, y, t) => { fling.take(r, x, y); fling.move(x, y, t); r.kick = 1; }; let resting = 0, over = 1;
  let tap = null, pinch = null, lastEmpty = -9, lastMoveT = 0;
  const pair = () => { const [a, b] = [...ptrs.values()]; return {d: hypot(a.x - b.x, a.y - b.y), x: (a.x + b.x) / 2, y: (a.y + b.y) / 2}; };
  const pick = E.pick = (x, y) => pickAt(W.objs, cam.project, x, y, E.phone);
  ov.addEventListener('pointerdown', e => { ov.setPointerCapture(e.pointerId); ptrs.set(e.pointerId, {x: e.clientX, y: e.clientY, pan: e.button === 1 || e.button === 2 || e.shiftKey});
    tap = ptrs.size === 1 ? {x: e.clientX, y: e.clientY, at: e.timeStamp, t: performance.now(), userUntil: cs.userUntil, home: cs.home} : null;
    // A second finger lets go, then both zoom. A thing in flight stops under the finger.
    clearTimeout(resting); keyed = null; fling.letGo(); over = cos(cam.pitch) < 0 ? -1 : 1; if (tap && e.button === 0 && !e.shiftKey) { tap.o = thingAt(e); if (tap.o?.fling) { fling.take(tap.o, e.clientX, e.clientY); fling.move(e.clientX, e.clientY, e.timeStamp); }
      else if (!tap.o) { const touch = e.pointerType === 'touch', ring = ringAt(e.clientX, e.clientY, touch ? 18 : 7); if (ring && !touch) tap.ring = ring; else if (ring) resting = setTimeout(() => { if (tap && ptrs.size === 1) { tap = null; takeRing(ring, e.clientX, e.clientY, e.timeStamp); E.markDirty(); } }, 300); } }
    takeover(); E.markDirty(); cs.vy = cs.vp = 0; pinch = null; ov.style.cursor = e.button === 1 || e.button === 2 || e.shiftKey ? 'move' : 'grabbing'; });
  ov.addEventListener('contextmenu', e => e.preventDefault()); ov.addEventListener('mousedown', e => { if (e.button === 1) e.preventDefault(); });
  ov.addEventListener('pointermove', e => { const p = ptrs.get(e.pointerId); if (!p) return; const dx = e.clientX - p.x, dy = e.clientY - p.y, now = performance.now(), dtm = max(.008, (now - lastMoveT) / 1000); lastMoveT = now; takeover();
    if (ptrs.size === 1) { if (tap && hypot(e.clientX - tap.x, e.clientY - tap.y) > 8) { if (tap.o && !fling.held() && W.movable(tap.o)) { fling.take(tap.o, tap.x, tap.y); fling.move(tap.x, tap.y, tap.at); } else if (tap.ring && !fling.held()) takeRing(tap.ring, tap.x, tap.y, tap.at); clearTimeout(resting); tap = null; }
      if (fling.held()) { for (const c of e.getCoalescedEvents?.() || []) fling.move(c.clientX, c.clientY, c.timeStamp); fling.move(e.clientX, e.clientY, e.timeStamp); E.markDirty(); }
      else if (!tap && p.pan) { cs.drag = true; pan(dx, dy); } else if (!tap) { cs.drag = true; if (!cs.manual) cs.whole = true; cs.manual = true; rig.clearPanelSaved(); if (W.sel && card.hidden) { cs.free = true; cs.flyDist = 0; } const ry = -dx * .0055 * over, rp = dy * .0045; rig.turn(ry, rp); cs.vy = lerp(cs.vy, ry / dtm, .5); cs.vp = clamp(lerp(cs.vp, rp / dtm, .5), -2, 2); } p.x = e.clientX; p.y = e.clientY; }
    else if (ptrs.size === 2) { const a = pair(); p.x = e.clientX; p.y = e.clientY; const b = pair(); pinch ??= {dist: cam.dist, d: a.d, x: a.x, y: a.y, t: [cam.tx, cam.ty, cam.tz]};
      cs.whole = false; if (pinch.d > 0 && b.d > 0) { cam.dist = clamp(pinch.dist * pinch.d / b.d, 9, max(zoomMax(), pinch.dist, cam.dist)); /* A view that already stands beyond the limit never jumps closer when the fingers ask for more. */ cs.flyDist = 0; } [cam.tx, cam.ty, cam.tz] = pinch.t; pan(b.x - pinch.x, b.y - pinch.y); rig.centre(); cs.drag = true; } });
  const up = e => { if (!ptrs.delete(e.pointerId)) return; pinch = null; clearTimeout(resting); fling.letGo(e.type === 'pointerup' && !tap ? e.timeStamp : undefined); if (ptrs.size) return; ov.style.cursor = 'grab'; if (performance.now() - lastMoveT > 90) cs.vy = cs.vp = 0; if (reduce) cs.vy = cs.vp = 0; cs.drag = false;
    if (tap && e.type === 'pointerup' && e.button === 0 && (tap.o || performance.now() - tap.t < 350)) {
      if (!dz.hidden && dz.dataset.full !== '1' && E.closeDecisions) { cs.userUntil = tap.userUntil; cs.home = tap.home; E.closeDecisions(); }
      else { const o = tap.o && W.objs.includes(tap.o) ? tap.o : pick(e.clientX, e.clientY); if (o) select(o); else { if (E.now - lastEmpty < .4) fitAll(); else closeCard(); lastEmpty = E.now; } }
    } tap = null; };
  ov.addEventListener('pointerup', up); ov.addEventListener('pointercancel', up); ov.addEventListener('lostpointercapture', up);
  // Pointerup can open a card under the finger. Don't let the same touch click its controls.
  for (const type of ['touchstart', 'touchmove', 'touchend']) ov.addEventListener(type, e => { if (type === 'touchstart' && document.activeElement?.matches?.('input,textarea')) document.activeElement.blur(); if (e.cancelable) e.preventDefault(); }, {passive: false});
  for (const type of ['selectstart', 'dragstart']) document.addEventListener(type, e => { const n = e.target.nodeType === 1 ? e.target : e.target.parentElement; if (!n?.closest('input,textarea,#card-body,#board-body,#dz')) e.preventDefault(); });
  // Keyboard, on purpose small: M takes the next thing or ring, an arrow pulls it, Enter, Space or Escape lets go.
  ov.addEventListener('keydown', e => { const k = e.key; if (e.ctrlKey || e.metaKey || e.altKey || W.mode !== 'project') return; if (fling.held() !== keyed) keyed = null; let used = true;
    if (k === 'm' || k === 'M') { const rank = o => ['machine', 'project', 'hub', 'ring', 'agent'].indexOf(o.type), l = [...W.objs.filter(W.movable), ...fling.rings].sort((a, b) => rank(a) - rank(b) || (a.name < b.name ? -1 : 1)); if (!l.length) return; fling.letGo(); keyed = l[(l.indexOf(keyed || tookLast) + 1) % l.length]; tookLast = keyed; fling.take(keyed); say(shownName(keyed) + ' taken. An arrow key pulls it, Enter lets go.'); }
    else if (keyed && k.startsWith('Arrow')) { fling.nudge(k === 'ArrowLeft' ? -60 : k === 'ArrowRight' ? 60 : 0, k === 'ArrowUp' ? 60 : k === 'ArrowDown' ? -60 : 0); }
    else if (keyed && (k === 'Enter' || k === ' ' || k === 'Escape')) release(); else used = false;
    if (used) { if (!cs.home || keyed) takeover(); E.markDirty(); e.preventDefault(); e.stopImmediatePropagation(); } }); let tookLast = null; // letting go does not cancel a way home that waited for the hand
  ov.addEventListener('blur', release);
  ov.addEventListener('pointermove', e => { const o = thingAt(e); if (e.pointerType === 'mouse' && !ptrs.size) ov.style.cursor = o && W.movable(o) || !o && ringAt(e.clientX, e.clientY, 7) ? 'grab' : 'default'; });
  addEventListener('blur', () => { fling.letGo(); keyed = null; ptrs.clear(); pinch = null; tap = null; cs.drag = false; ov.style.cursor = 'grab'; });
  ov.addEventListener('wheel', e => { e.preventDefault(); takeover(); E.markDirty(); cs.manual = true; rig.clearPanelSaved(); if (W.sel && card.hidden) cs.free = true; cs.whole = false; if (e.deltaY) rig.zoom(exp(e.deltaY * (e.ctrlKey ? .01 : .0012))); }, {passive: false});
  ov.addEventListener('keydown', e => { const k = e.key; let used = true, step = 0;
    if (e.shiftKey && k.startsWith('Arrow')) pan(k === 'ArrowLeft' ? 48 : k === 'ArrowRight' ? -48 : 0, k === 'ArrowUp' ? 48 : k === 'ArrowDown' ? -48 : 0);
    else if (k === 'ArrowLeft') rig.turn(-.12, 0); else if (k === 'ArrowRight') rig.turn(.12, 0); else if (k === 'ArrowUp') rig.turn(0, .08); else if (k === 'ArrowDown') rig.turn(0, -.08);
    else if (k === '+' || k === '=') step = .88; else if (k === '-' || k === '_') step = 1.14; else if (k === 'Home') { fitAll(); e.preventDefault(); return; } else used = false;
    if (used) { e.preventDefault(); takeover(); E.markDirty(); cs.manual = true; rig.clearPanelSaved(); if (W.sel && card.hidden) cs.free = true; if (step) rig.zoom(step); } });
  addEventListener('keydown', e => { if (e.key === 'Escape') { if (E.follow || E.historyView) playback.exit(); else if (!card.hidden) closeCard(); else if (!board.hidden) bd.toggle(false); } });

  // ---- labels & HUD
  const lb = addLabels(E, g2, {cs, ui, icons});
  const setTxt = (n, v) => { v = String(v); if (n.textContent !== v) n.textContent = v; }, pct = p => p === null ? 'unknown' : round(p * 100) + ' %';
  const fill = (b, p, quiet = false) => { const unknown = typeof p !== 'number'; b.dataset.unknown = unknown ? '1' : ''; b.title = unknown && !quiet ? 'progress unknown' : ''; b.firstElementChild.style.width = unknown ? '' : round(p * 100) + '%'; };
  const shimmer = btn => { if (reduce) return; btn.classList.remove('shimmer'); requestAnimationFrame(() => btn.classList.add('shimmer')); };
  const gNeed = $('g-need'), gDone = $('g-done'), gWork = $('g-work'), glance = $('glance'), worldBadge = $('world');
  const bAuto = $('b-auto'), bBoard = $('b-board'), bLabels = $('b-labels');
  for (const [k, word] of KINDS.concat(THEME.colors.over ? [['ok', 'task done'], ['over', 'overage']] : [])) { const s = el('span'), i = el('i'); i.style.setProperty('--k', THEME.colors[k]); s.append(i, document.createTextNode(word)); $('legend').append(s); }
  let lastTh = '', lastBh = '', lastFacts = '';
  function margins() {
    const m = cs.m, tb = $('top').getBoundingClientRect().bottom, bt = $('bottom').getBoundingClientRect().top, sheetOpen = E.phone && (!board.hidden || !card.hidden || !dz.hidden);
    document.body.classList.toggle('sheet-open', sheetOpen); m.t = tb + 10; m.b = sheetOpen ? 16 : innerHeight - bt + 10; m.l = m.r = 12;
    const th = round(tb + 10) + 'px', bh = round(innerHeight - bt + 8) + 'px';
    if (th !== lastTh) { lastTh = th; rs.setProperty('--th', th); } if (bh !== lastBh) { lastBh = bh; rs.setProperty('--bh', bh); }
    if (!card.hidden && card.dataset.full !== '1') { if (E.phone) m.b = max(m.b, innerHeight - card.getBoundingClientRect().top + 6); else m.r = card.offsetWidth + 28; }
    if (!board.hidden && board.dataset.full !== '1') { if (E.phone) m.b = max(m.b, innerHeight - board.getBoundingClientRect().top + 6); else m.l = board.offsetWidth + 28; }
    if (!dz.hidden && dz.dataset.full !== '1') { if (E.phone) m.b = max(m.b, innerHeight - dz.getBoundingClientRect().top + 6); else m.l = min(dz.offsetWidth + 28, round(innerWidth * .72)); }
    rig.onMargins(); E.markDirty(); syncLayout(); }
  E.margins = margins;
  const bd = addBoard(E, {$, el, setTxt, pct, fill, margins, select: o => select(o)}), fillCard = makeCardFiller(E, {$, el, setTxt, pct, fill, KINDS});
  const cardSheet = attachSheet({panel: card, grip: $('card-grip'), fullBtn: $('card-full'), defaultFrac: 0.46, initialHeight: saved.card.height, initialFull: saved.card.full,
    onChange: ({height, full}) => uiState.update(s => { s.card.height = height; s.card.full = full; }), onLayout: margins});
  function select(o, {openCard = true, quiet = false, fly = true} = {}) { if (o && o.phase === 'gone') return; playback.clear(); bd.ret = false; const had = Boolean(W.sel || !card.hidden), near = W.sel && !cs.free; W.sel = o;
    if (!quiet) { pendingCard = null; uiState.update(s => { s.card.id = o && openCard ? o.id : null; }); }
    if (!o) { cs.flyDist = 0; cs.free = false; if (!card.hidden) card.hidden = true; if (had) { margins(); if (!fly) { if (cs.manual) cs.userUntil = max(cs.userUntil, E.now + 10); } else if (!cs.manual) goHome(0, true); else { cs.userUntil = max(cs.userUntil, E.now + 10); if (near) rig.recentre(); } } return; }
    $('b-focus').hidden = o.type !== 'agent' || o.state === 'gone';
    if (openCard) { if (E.phone && !board.hidden) bd.toggle(false); card.hidden = false; cardSheet.apply(); fillCard(); } else if (!card.hidden) card.hidden = true;
    if (!fly) { cs.free = true; cs.flyDist = 0; margins(); return; }
    rig.clearPanelSaved(); margins(); cs.home = false; cs.free = false; cs.manual = false;
    cs.flyDist = W.mode === 'machine' && o.span ? (o.span + o.foot) / TV * 1.35 / min(1, innerWidth / innerHeight) : (o.type === 'project' ? 58 : o.type === 'core' ? 50 : 42) * (W.portrait ? 1.3 : 1); }
  E.select = select;
  function closeCard() { const back = bd.ret; select(null); if (back) bd.toggle(true); }
  function setMode(mode) { playback.exit(); clearTimeout(resting); fling.letGo(); keyed = null; rig.clearPanelSaved(); const changed = mode !== W.mode, travel = rig.relayout(mode); E.markDirty(); uiState.update(s => { s.view.mode = mode; });
    if (mode !== 'project' || (!E.phone && !dz.hidden && dz.dataset.full !== '1' && card.hidden)) { cs.free = true; cs.flyDist = 0; goHome(travel); }
    else if (cs.auto && !cs.manual && !W.sel && E.now >= cs.userUntil) goHome(travel);
    else if (changed) rig.recentre(travel);
    rig.syncTree();
    for (const b of document.querySelectorAll('.seg button[data-mode]')) b.setAttribute('aria-pressed', String(b.dataset.mode === mode));
    if (!board.hidden) bd.build(); }
  E.setMode = setMode;
  for (const b of document.querySelectorAll('.seg button[data-mode]')) b.addEventListener('click', () => setMode(b.dataset.mode));
  bAuto.addEventListener('click', () => { cs.auto = !cs.auto; cs.userUntil = 0; bAuto.setAttribute('aria-pressed', String(cs.auto)); shimmer(bAuto); uiState.update(s => { s.view.auto = cs.auto; }); hud(); });
  bBoard.addEventListener('click', () => { shimmer(bBoard); bd.toggle(); }); $('board-close').addEventListener('click', () => bd.toggle(false)); $('card-close').addEventListener('click', closeCard);
  $('b-replay').addEventListener('click', () => { if (!board.hidden) bd.toggle(false); if (!dz.hidden) E.closeDecisions?.(); }, true);
  $('b-home').addEventListener('click', fitAll);
  bLabels.addEventListener('click', () => { ui.labels = !ui.labels; E.markDirty(); bLabels.setAttribute('aria-pressed', String(ui.labels)); shimmer(bLabels); uiState.update(s => { s.view.labels = ui.labels; }); });
  let needIdx = 0; gNeed.addEventListener('click', () => { const n = W.needs(); if (n.length) select(n[needIdx++ % n.length]); else bd.toggle(true); });
  gDone.addEventListener('click', () => bd.toggle(true)); gWork.addEventListener('click', () => bd.toggle(true, 'state'));
  function hud() {
    const isDemo = document.body.classList.contains('demo'), first = !isDemo && W.hasState === false; // nothing is known before the first sample of a host
    const n = W.needs().length, known = W.fleetProgress(), p = round(known * 100), busy = W.busy(), left = cs.userUntil - E.now, words = W.countText?.(W.agents);
    setTxt(gNeed.firstElementChild, first ? '–' : n); gNeed.classList.toggle('hot', n > 0); gNeed.classList.toggle('zero', n === 0);
    setTxt(gDone.firstElementChild, known === null ? '–' : p + '%'); setTxt(gDone.children[1], known === null && !first ? 'untracked' : 'done');
    gDone.classList.toggle('zero', known === null); gDone.dataset.unknown = known === null ? '1' : ''; gDone.style.setProperty('--fp', known === null ? '0%' : p + '%');
    gDone.title = 'How far the open work is' + (words ? ', ' + words : '') + '. Press for Agents.';
    setTxt(gWork.firstElementChild, first ? '–' : busy); gWork.classList.toggle('zero', busy === 0);
    const offline = !isDemo && W.link === false, allStale = !isDemo && (offline || (W.hosts.length > 0 && W.hosts.every(m => m.feed?.status === 'unavailable')));
    if (!isDemo) { setTxt(worldBadge, W.full ? 'Paused' : first ? 'Loading' : offline ? 'Reconnecting' : 'Live'); document.body.dataset.link = offline ? 'offline' : 'live'; }
    glance.dataset.stale = allStale ? '1' : ''; setTxt($('tag'), tag(W));
    setTxt(bAuto, 'Auto' + (E.phone ? ' ' : ': ') + (!cs.auto ? 'off' : W.sel ? 'paused' : left > 0 ? (E.phone ? '' : 'in ') + Math.ceil(left) + ' s' : 'on'));
    // Data that gets too old turns unknown without any message, so the still picture of reduced motion has to notice it.
    const facts = W.objs.map(o => o.type === 'hub' || o.type === 'machine' ? W.health(o) + (o.type === 'machine' ? W.ciJobs(o) || '' : '') : '').join(); if (facts !== lastFacts) { lastFacts = facts; sceneDirty = true; }
    if (!card.hidden) { $('b-focus').hidden = W.sel?.type !== 'agent' || W.sel.state === 'gone'; fillCard(); } if (!board.hidden) bd.refresh(); }

  // ---- loop
  let scale = 1, last = 0, acc = 0, nfr = 0, lastHud = 0, lastDrawMs = -1e9, calmDt = 0, lastCamKey = '', wasActive = true;
  function resize() { E.phone = isPhone(); W.maxHero = E.phone ? 2 : 3; sceneDirty = true;
    const dpr = min(devicePixelRatio || 1, 2), ow = round(innerWidth * dpr), oh = round(innerHeight * dpr); lb.scale(dpr);
    R.resize(max(2, round(ow * scale)), max(2, round(oh * scale))); if (ov.width !== ow || ov.height !== oh) { ov.width = ow; ov.height = oh; } rig.onWindow(cam.w, cam.h); cam.update(innerWidth, innerHeight); margins(); }
  const N = THEME.cloudN[E.phone ? 1 : 0], crnd = mulberry(THEME.seed + 99);
  const dress = o => { o.r *= sizeOf(W.shape.small); if (o.type === 'agent') o.cloud = new Cloud(N, crnd, false); o.fresh = true; };
  let dirty = false; W.objs.forEach(dress); W.onAdd = o => { if (o) { dress(o); o.vis = 0; } dirty = true; };
  W.core.cloud = new Cloud(THEME.coreN[E.phone ? 1 : 0], crnd, true); const prewarm = () => R.prewarmClouds?.([N, THEME.coreN[E.phone ? 1 : 0]]); prewarm();
  W.portrait = innerHeight > innerWidth * 1.05; W.phone = isPhoneScene(); W.layout(saved.view.mode);
  bAuto.setAttribute('aria-pressed', String(cs.auto)); bLabels.setAttribute('aria-pressed', String(ui.labels));
  for (const b of document.querySelectorAll('.seg button[data-mode]')) b.setAttribute('aria-pressed', String(b.dataset.mode === saved.view.mode));
  const restoreCard = () => { if (!pendingCard) return; const o = W.objs.find(x => x.id === pendingCard && x.phase !== 'gone');
    if (o) { pendingCard = null; select(o, {quiet: true}); } else if (W.hasState === true) { pendingCard = null; uiState.update(s => { if (s.card.id) s.card.id = null; }); } };
  const settle = () => { rig.relayout(W.mode); dirty = false; restoreCard(); if (!board.hidden) bd.build(); rig.checkTree(); hud(); };
  settle(); for (const o of W.objs) o.vis = o.tvis; if (THEME.init) THEME.init(E);
  resize(); if (saved.panel === 'board' && !(E.phone && !card.hidden)) bd.toggle(true); fit(baseYaw(), basePitch()); Object.assign(cam, G); [cam.ox, cam.oy] = shiftOf(); cam.update(innerWidth, innerHeight); addEventListener('resize', resize);
  if (typeof ResizeObserver === 'function') { const ro = new ResizeObserver(margins); ro.observe($('top')); ro.observe($('bottom')); }
  hud();
  // A browser can take the graphics context, often from a page in the background. The renderer is built again when it gives the context back, or on a new canvas, tried every two seconds while the page is visible.
  let returnTimer = 0, tries = 0;
  const watchContext = () => { const own = glc; own.addEventListener('webglcontextlost', e => { e.preventDefault(); lose(); }); own.addEventListener('webglcontextrestored', () => { if (own === glc) rebuild(); }); };
  function lose() { if (returnTimer) return; stopped = true; returnTimer = setTimeout(() => { returnTimer = 0;
    if (document.hidden) { stopped = false; return; }
    const next = glc.cloneNode(false); glc.replaceWith(next); glc = next; watchContext();
    if (!rebuild()) { if (++tries === 3) $('nogl').hidden = false; lose(); } }, 2000); }
  function rebuild() { let next = null; try { next = createRenderer(glc); } catch (err) { console.error(String(err)); }
    if (!next || next.gl.isContextLost()) return false;
    clearTimeout(returnTimer); returnTimer = tries = 0; stopped = false; $('nogl').hidden = true;
    Object.assign(R, next); baseSp = R.sp; prewarm(); THEME.backdrop?.(E); resize(); schedule(); return true; }
  watchContext();
  function tick(nowMs) { rafPending = 0;
    if (document.hidden || stopped) return; // the return to the page starts the loop again
    if (R.gl.isContextLost() || R.gl.canvas !== glc) { lose(); return; } // a context can come back to a canvas that has left the page
    const started = performance.now();
    if (R.ready) {
      let ok = false; try { ok = R.ready(); } catch (err) { if (R.gl.isContextLost()) { lose(); return; } stopped = true; console.error(String(err)); $('nogl').hidden = false; return; }
      if (!ok) { schedule(); return; }
    }
    // Finish shader setup, but give a pending snapshot the first frame instead of drawing an empty map.
    if (W.hasState === false && !last && nowMs < firstPaintDeadline) { schedule(); return; }
    if (!wasActive && !sceneDirty && !dirty && !woke && !cs.drag && !cs.home && !cs.flyDist && !rig.isGliding() && !reduce && nowMs - lastDrawMs < 29) { schedule(); return; }
    woke = false; fling.off();
    const gap = last ? (nowMs - last) / 1000 : 1 / 60, real = clamp(gap, .001, 1), dt = min(real, .1); last = nowMs; if (gap > 1) W.epoch += gap - 1; E.now = nowMs / 1000; E.dt = dt; E.frames++;
    for (let rest = real; rest > 1e-6; rest -= .1) { W.step(min(rest, .1)); playback.record(); }
    E.t = W.t; E.ta = reduce ? 40 : W.t; if (dirty) { W.place(OK, reduce); settle(); } rig.stepShape(dt); W.place(OK, reduce);
    const vdt = !wasActive ? min(dt, 1 / 30) : dt, moving = rig.stepObjects(vdt) | fling.step(min(real, .25));
    playback.update();
    camStep(vdt); cam.update(innerWidth, innerHeight);
    // The camera that follows a selected plot moves as slowly as the plot, so only a change of the distance between the two counts as motion.
    const plot = !cs.free && W.sel?.turn ? W.sel : null, aim = plot ? [cam.tx - plot.x, cam.ty - plot.y, cam.tz - plot.z].map(v => v.toFixed(1)) : [cam.tx, cam.ty, cam.tz].map(v => v.toFixed(2));
    const camKey = `${cam.yaw.toFixed(4)},${cam.pitch.toFixed(4)},${cam.dist.toFixed(2)},${aim},${cam.ox.toFixed(4)},${cam.oy.toFixed(4)}`;
    const camMoved = camKey !== lastCamKey; lastCamKey = camKey;
    const fastUi = E.frames <= 70 || moving || camMoved || cs.drag || cs.home || cs.flyDist > 0 || rig.isGliding() || abs(cs.vy) > .001 || abs(cs.vp) > .001;
    const active = fastUi || (reduce && E.frames < 90) || sceneDirty || dirty || (!E.historyView && W.flights.length + W.wakes.length + W.fx.length > 0) || W.agents.some(a => a.phase === 'born' || a.phase === 'dying') || R.sp !== baseSp;
    // Exclude calm intervals and rests from the quality controller, so pacing never shrinks the canvas.
    if (!HQ && E.frames > 20 && active && wasActive) { acc += clamp(real - rested / 1000, 0, .1); if (++nfr >= 20) { const avg = acc / nfr; acc = nfr = 0; if (avg > .028) { if (scale > .56) { scale = max(.55, scale - .15); resize(); } else E.dens = .5; } else if (avg < .017) { if (E.dens < 1) E.dens = 1; else if (scale < .99) { scale = min(1, scale + .1); resize(); } } } }
    else if (!active) { acc = nfr = 0; }
    rested = 0; wasActive = active; calmDt = min(.2, calmDt + dt);
    const drawNow = active || (!reduce && nowMs - lastDrawMs >= 29);
    const force2d = sceneDirty || dirty;
    sceneDirty = false;
    if (drawNow) {
      const cdt = active ? vdt : calmDt; calmDt = 0; lastDrawMs = nowMs;
      if (!reduce || E.frames < 90) { for (const a of W.agents) a.cloud.step(E.t, cdt, a.state === 'work' ? 2 : a.state === 'think' || a.state === 'done' || a.state === 'harvest' || (a.state === 'gone' && a.end === 'harvest') ? 1 : 0); const b = W.busy(); W.core.cloud.step(E.t, cdt, b >= 8 ? 2 : b >= 4 ? 1 : 0); }
      R.begin(); THEME.background(E);
      if (W.mode === 'project') E.orbits(); else if (W.mode === 'machine') E.rounds();
      if (E.bossK > .02) for (const a of W.agents) { const b = a.boss || W.hubs.you; R.seg(a.x, a.y, a.z, b.x, b.y, b.z, -1.2, .62, .72, 1, .1 * E.bossK, .42 * E.bossK); }
      for (const o of W.objs) if (o.vis > .02) THEME.draw[o.type](E, o);
      const view = E.historyView || W;
      for (const f of view.flights) { const k = easeIO(clamp((view.t - f.t0) / f.dur, 0, 1));
        if (reduce) { const c = C[f.kc], a = (1 - k) * (E.follow && E.follow.flight !== f ? .1 : .7); R.seg(f.from.x, f.from.y, f.from.z, f.to.x, f.to.y, f.to.z, f.hero ? -1.6 : -.9, c[0], c[1], c[2], a * .3, a); } else THEME.flight(E, f, k); }
      if (!E.historyView && THEME.wake && !reduce) for (const x of W.wakes) THEME.wake(E, x.f, clamp((W.t - x.t0) / .7, 0, 1));
      if (!E.historyView) for (const x of W.fx) { if (x.type === 'note' || !E.inFocus(x.o)) continue; const k = clamp((W.t - x.t0) / x.life, 0, 1); if (!(THEME.fx && THEME.fx(E, x, k))) E.fxDefault(x, k); }
      if (W.sel && W.sel.state === 'gone' && W.t - W.sel.phaseT > 3.4) select(null);
      if (W.sel && W.sel.vis > .3 && !W.sel.drawn) { const o = W.sel, s = max(o.r * 2.3, 16 * E.px(o)); E.bbArc(o.x, o.y, o.z, s, E.now * .6, E.now * .6 + TAU * .22, -1.4, [1, 1, 1], .8, 40); E.bbArc(o.x, o.y, o.z, s, E.now * .6 + PI, E.now * .6 + PI + TAU * .22, -1.4, [1, 1, 1], .8, 40); }
      if (cs.drag) { const u = cam.dist * TV * 2 / innerHeight; R.sp(cam.tx, cam.ty, cam.tz, 9 * u, 1, 1, 1, .7, 3); R.sp(cam.tx, cam.ty, cam.tz, 2.5 * u, 1, 1, 1, .9, 1); }
      R.end(cam, THEME.look, E.ta); E.drawnFrames++; E.onDraw?.(nowMs, active);
      lb.draw(nowMs, force2d, fastUi); setTimeout(restAfter, 0, started);
    }
    if (nowMs - lastHud > 250) { lastHud = nowMs; hud(); }
    schedule(); }
  document.addEventListener('visibilitychange', () => { if (document.hidden) return; cancelAnimationFrame(rafPending); rafPending = 0; E.markDirty(); });
  schedule();
  return E;
}
