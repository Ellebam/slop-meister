// The pulled and thrown things of the Star Map and the camera around the heart, without a browser. A stand-in window has the size of a phone or a desktop.
import assert from 'node:assert/strict';
import {test} from 'node:test';
import {createCamera} from './gl.mjs';
import {createCameraRig} from './camera.mjs';
import {createFling, throwSpeed, FLIGHT} from './fling.mjs';
import {demoWorld} from './demo.mjs';
import {OVERSEES} from './sim.mjs';
import {shapeOf, sizeOf} from './rings.mjs';

const SIZES = [[390, 844], [1440, 900]], length = v => Math.hypot(...v);
function scene(width, height, {mode = 'project', reduce = false} = {}) {
  Object.assign(globalThis, {innerWidth: width, innerHeight: height}); const phone = width < 720, off = {hidden: true, dataset: {}}, board = {hidden: true, dataset: {}}, W = demoWorld({seed: 7}, () => 1e12);
  W.shape = shapeOf(width, height); for (const o of W.objs) o.r *= sizeOf(W.shape.small);
  const cam = createCamera(), cs = {m: {l: 12, r: 12, t: phone ? 134 : 70, b: phone ? 153 : 91}, auto: true, userUntil: 0, vy: 0, vp: 0}, E = {W, THEME: {}, now: 1, drawnFrames: 1, bossK: 0, reduce}, ptrs = new Map();
  const rig = createCameraRig({E, W, cam, cs, ptrs, isPhoneScene: () => phone, dz: off, board, OK: 1}); cam.update(width, height); rig.relayout(mode);
  // The change of the arrangement is over: the page has moved everything to its new place.
  for (const o of W.objs) Object.assign(o, {x: o.tx, y: o.ty, z: o.tz, vis: 1, tvis: 1, route: null}); rig.fit(0, rig.basePitch()); Object.assign(cam, rig.G); [cam.ox, cam.oy] = rig.shiftOf(); cam.update(width, height);
  const fling = createFling({E, W, cam, planeAt: rig.planeAt, tv: rig.TV, margins: () => cs.m, reduce}), at = o => { const p = cam.project(o.x, o.y, o.z); return [p.x, p.y]; };
  E.fling = fling;
  // One picture: every thing is on its place, then the flight moves it.
  const picture = (n = 1) => { let busy = false; for (let i = 0; i < n; i++) { fling.off(); busy = fling.step(1 / 60); } return busy; };
  const turn = (yaw, pitch, n = 40) => { cs.auto = false; cs.manual = cs.whole = true; for (let i = 0; i < n; i++) { E.now += 1 / 60; rig.turn(yaw / n, pitch / n); rig.camStep(1 / 60); cam.update(width, height); } for (let i = 0; i < 90; i++) { E.now += 1 / 60; rig.camStep(1 / 60); cam.update(width, height); } };
  return {W, cam, cs, E, ptrs, rig, board, fling, at, picture, turn, width, height};
}

test('every single thing can be taken in the Planet view, but never the heart, and nothing in Boss', () => {
  const {W} = scene(390, 844); assert.equal(W.movable(W.core), false);
  for (const o of [W.hubs.you, W.hubs.vault, W.hubs.web, ...W.machines, ...W.projects]) assert.ok(W.movable(o), `${o.id} cannot be taken`);
  assert.ok(W.agents.some(W.movable), 'no agent can be taken'); const boss = scene(390, 844, {mode: 'boss'}).W; assert.ok(!boss.objs.some(boss.movable), 'something can be taken in Boss');
});

test('a thing stays under the finger, falls back to its place and leaves the heart where it is', () => {
  for (const [w, h] of SIZES) for (const pick of [W => W.machines[0], W => W.hubs.you, W => W.hubs.web, W => W.projects[0]]) {
    const {W, fling, at, picture} = scene(w, h), o = pick(W), heart = at(W.core), a = at(o), side = a[0] > w / 2 ? -1 : 1, z = [a[0] + side * 60, a[1] + (a[1] > h / 2 ? -30 : 30)], places = W.objs.map(o => [o.tx, o.ty, o.tz]);
    fling.take(o, ...a); fling.move(...z, 10); picture(); assert.ok(length(at(o).map((v, i) => v - z[i])) < 1, `${o.id} is not under the finger`); assert.deepEqual(at(W.core), heart);
    fling.letGo(500); let n = 0; while (picture() && n++ < 1200) assert.deepEqual(at(W.core), heart, 'the heart moved'); assert.ok(n > 180 && n < 900, `${o.id} came home after ${(n / 60).toFixed(1)} s`);
    assert.ok(length([o.x - o.tx, o.y - o.ty, o.z - o.tz]) < 1e-6, `${o.id} is not at home`); assert.deepEqual(W.objs.map(o => [o.tx, o.ty, o.tz]), places, 'a place in the layout changed'); }
});

test('the ring takes everything on it along, but not the heart', () => {
  const {W, fling, at, picture} = scene(1440, 900), heart = at(W.core), a = at(W.machines[0]); assert.equal(fling.rings.length, 1); fling.take(fling.rings[0], ...a); fling.move(a[0] + 50, a[1] + 20, 10); picture();
  const moved = W.objs.filter(o => o.type !== 'agent' && o.add && length(o.add) > .5); assert.deepEqual(new Set(moved), new Set([W.hubs.you, W.hubs.vault, ...W.machines])); assert.deepEqual(at(W.core), heart);
});

test('a planet takes its crew along, a finger that rested throws nothing, and reduced motion never swings past', () => {
  const {W, fling, at, picture} = scene(1440, 900), p = W.projects.find(p => W.agents.some(a => a.anchor === p)), a = at(p); fling.take(p, ...a); fling.move(a[0] + (a[0] > 720 ? -80 : 80), a[1], 10); picture(120);
  for (const x of W.agents.filter(x => x.anchor === p)) assert.ok(length(x.add) > length(p.add) * .9, `${x.id} stays behind`);
  const line = [0, 20, 40].map(t => ({t, q: [t / 10, 0, 0]})); assert.deepEqual(throwSpeed(line, 45), [100, 0, 0]); assert.deepEqual(throwSpeed(line, 105), [0, 0, 0], 'a finger that rested throws');
  const calm = scene(390, 844, {reduce: true}), o = calm.W.machines[0], b = calm.at(o); calm.fling.take(o, ...b); calm.fling.move(b[0] + (b[0] > 195 ? -70 : 70), b[1], 10); calm.picture(); calm.fling.letGo(12); let last = length(o.add); while (calm.picture()) { const now = length(o.add || [0, 0, 0]); assert.ok(now <= last + 1e-9, 'it swings past'); last = now; }
});

test('the view turns around the heart, shows everything, and can still be zoomed out from every side', () => {
  for (const [w, h] of SIZES) for (const [yaw, pitch] of [[.8, 0], [1.57, 0], [-2.2, 0], [3.1, -.4], [.4, -1.6]]) {
    const {W, cam, cs, rig, at, turn} = scene(w, h), heart = at(W.core), name = `${w}x${h} after ${yaw}, ${pitch}`; turn(yaw, pitch); const now = at(W.core);
    assert.ok(length(now.map((v, i) => v - heart[i])) < 1, `${name}: the heart moved to ${now.map(Math.round)}`); assert.ok(rig.zoomMax() > cam.dist * 1.3, `${name}: stands at ${cam.dist.toFixed()}, the limit is ${rig.zoomMax().toFixed()}`);
    for (const o of W.objs.filter(o => /^(hub|machine|project)$/.test(o.type))) { const [x, y] = at(o); assert.ok(x > 0 && x < w && y > cs.m.t - 6 && y < h - cs.m.b + 6, `${name}: ${o.id} is outside the picture`); } }
});

test('nothing is held or displaced after a switch to Boss, and a thing that ends in the hand is let go', () => {
  const {W, cam, rig, fling, at, picture} = scene(1440, 900), p = W.projects.find(p => W.agents.some(a => a.anchor === p)); fling.take(p, ...at(p)); fling.move(at(p)[0] + 80, at(p)[1], 10); picture(30); fling.letGo(500); picture(10); fling.take(W.machines[0]); fling.off(); rig.relayout('boss');
  rig.turn(0, -5); assert.equal(cam.pitch, .06, 'Boss shows its tree from below');
  assert.equal(picture(), false); assert.equal(fling.held(), null); assert.ok(W.objs.every(o => !o.add && !o.fling && !o.lag), 'something is displaced in Boss');
  const again = scene(390, 844), a = again.W.agents.find(again.W.movable); again.fling.take(a, ...again.at(a)); again.W.objs.splice(again.W.objs.indexOf(a), 1); again.W.agents.splice(again.W.agents.indexOf(a), 1); again.picture(); assert.equal(again.fling.held(), null);
});

test('the heart keeps its place while the view goes home, comes back from behind the eye, and Auto waits for the hand', () => {
  for (const [w, h] of SIZES) { const {W, cam, cs, E, rig, fling, at, turn} = scene(w, h), heart = at(W.core), step = n => { for (let i = 0; i < n; i++) { E.now += 1 / 60; rig.camStep(1 / 60); cam.update(w, h); const far = length(at(W.core).map((v, i) => v - heart[i])); assert.ok(far < 1, `${w}x${h}: the heart is ${far.toFixed(1)} px off`); } };
    turn(1.2, -.5); const away = cam.yaw; cs.auto = true; cs.userUntil = 0; fling.take(W.hubs.web, ...at(W.hubs.web)); step(120); assert.equal(cam.yaw, away, 'Auto turns the view under the hand'); fling.letGo(); step(240); assert.ok(Math.abs(cam.yaw) < .05, 'Auto did not go home'); }
  // The way home starts where the view stands, also from beyond the limit of the straight view, with a thing in the hand and without.
  for (const inHand of [false, true]) { const {W, cam, cs, rig, fling, at, turn, E} = scene(390, 844), step = () => { const d = cam.dist; E.now += 1 / 60; rig.camStep(1 / 60); cam.update(390, 844); return Math.abs(cam.dist - d); }; turn(Math.PI / 2, 0); cs.whole = false; cam.dist = rig.zoomMax(); const far = cam.dist; if (inHand) fling.take(W.machines[0], ...at(W.machines[0])); rig.goHome();
    for (let i = 0; i < 60; i++) { const d = step(); assert.ok(d < 14, `the view jumps by ${d.toFixed(0)} on the way home from ${far.toFixed(0)}, in the hand: ${inHand}`); } fling.letGo(); for (let i = 0; i < 300; i++) step(); assert.ok(cam.dist < far * .6, 'the view never comes home'); }
  // Closing the card of a thing goes home softly, although the room for the picture changes in the same moment.
  for (const calm of [true, false]) { const {cam, cs, rig, W, E} = scene(390, 844), o = W.objs.find(o => o.type === 'project'); cs.auto = false; cs.m.b += 200; rig.onMargins(); Object.assign(cam, {dist: 79, tx: o.x, ty: o.y, tz: o.z, yaw: .8}); cs.m.b -= 200; rig.onMargins(); rig.goHome(0, calm); const d = cam.dist; let most = 0, last = d; for (let i = 0; i < 90; i++) { E.now += 1 / 60; rig.camStep(1 / 60); most = Math.max(most, Math.abs(cam.dist - last)); last = cam.dist; } const share = most / Math.abs(last - d); assert.ok(calm ? share < .08 : share > .1, `the largest picture does ${(share * 100).toFixed(0)} percent of the way, calm ${calm}`); }
  // A touch that stops the way home leaves the view where it is.
  { const {cam, cs, rig, turn, E} = scene(390, 844); turn(Math.PI / 2, 0); cs.whole = false; cam.dist = rig.zoomMax(); rig.goHome(); for (let i = 0; i < 5; i++) { E.now += 1 / 60; rig.camStep(1 / 60); } rig.takeover(); const d = cam.dist; for (let i = 0; i < 60; i++) { E.now += 1 / 60; rig.camStep(1 / 60); } assert.ok(Math.abs(cam.dist - d) < 1, `a touch on the way home pulls the view from ${d.toFixed(0)} to ${cam.dist.toFixed(0)}`); }
  // Zooming out from a view with the heart behind the eye brings it back without a jump.
  { const {W, cam, cs, rig, at} = scene(1440, 900), eye = () => cam.eye.slice(); cs.manual = true; cam.tz -= 90; const from = [cam.tx, cam.ty, cam.tz]; let last = null; for (let d = 40; d <= rig.zoomMax(); d += .5) { [cam.tx, cam.ty, cam.tz] = from; cam.dist = d; rig.centre(); cam.update(1440, 900); if (last) assert.ok(length(eye().map((v, i) => v - last[i])) < 4, `the eye jumps at distance ${d}`); last = eye(); } }
  { const {W, cam, cs, rig, fling, at, E} = scene(1440, 900); cam.dist += 30; const d = cam.dist; cs.auto = false; fling.take(W.machines[0], ...at(W.machines[0])); rig.goHome(); E.now += 1; rig.camStep(1 / 60); assert.equal(cam.dist, d, 'the way home starts under the hand'); fling.letGo(); for (let i = 0; i < 200; i++) { E.now += 1 / 60; rig.camStep(1 / 60); } assert.ok(cam.dist < d - 20, 'the way home never starts'); }
  for (const [w, h] of SIZES) { const {cam, cs, rig, E} = scene(w, h, {mode: 'boss'}), {dist, tx, ty, tz} = cam; cs.auto = cs.home = false; cs.manual = cs.whole = true; for (let i = 0; i < 90; i++) { E.now += 1 / 60; rig.turn(.01, 0); rig.camStep(1 / 60); } assert.deepEqual([cam.dist, cam.tx, cam.ty, cam.tz], [dist, tx, ty, tz], `${w}: a turn in Boss moves the zoom or the centre`); }
  { const {cam, cs, rig, E} = scene(1440, 900, {mode: 'boss'}); cs.auto = cs.home = false; cs.manual = true; cam.pitch = -1.8; for (let i = 0; i < 200; i++) { E.now += 1 / 60; rig.camStep(1 / 60); } assert.ok(cam.pitch > .05, `Boss keeps the pitch ${cam.pitch}`); }
  const {W, cam, cs, rig, at} = scene(1440, 900), heart = at(W.core); cs.manual = true; Object.assign(cam, {dist: 9, tz: cam.tz - 400}); cam.update(1440, 900); assert.equal(cam.project(W.core.x, W.core.y, W.core.z), null); cam.dist = rig.zoomMax(); cam.update(1440, 900); assert.equal(cam.project(W.core.x, W.core.y, W.core.z), null); rig.centre(); cam.update(1440, 900); assert.ok(length(at(W.core).map((v, i) => v - heart[i])) < 1, 'the heart did not come back');
});

test('after a change of the group or a visit to one thing the heart comes softly back to its place, also with Auto off, and the angle and the zoom stay', () => {
  // The page changes the group: a new arrangement, then the camera. The things stand in their new places at once, because only the camera counts here.
  const change = (s, mode, far) => { const travel = s.rig.relayout(mode); for (const o of s.W.objs) Object.assign(o, {x: o.tx, y: o.ty, z: o.tz, route: null}); if (mode === 'boss') s.rig.goHome(travel); else s.rig.recentre(travel); return steps(s, far); };
  const steps = ({cam, rig, E, width, height}, n = 200) => { let most = 0, way = 0; for (let i = 0; i < n; i++) { const a = [cam.tx, cam.ty, cam.tz, cam.dist]; E.now += 1 / 60; rig.camStep(1 / 60); cam.update(width, height); const d = Math.hypot(cam.tx - a[0], cam.ty - a[1], cam.tz - a[2], cam.dist - a[3]); most = Math.max(most, d); way += d; } return way < 1 ? 0 : most / way; };
  for (const [w, h] of [[390, 844], [1440, 900]]) for (const [name, before] of [['zoomed all the way out in Boss', s => { s.cs.manual = true; s.cam.dist = s.rig.zoomMax(); }], ['Auto off', () => {}], ['turned and zoomed out in Boss', s => { s.cs.manual = true; s.rig.turn(.9, 0); s.cam.dist = s.rig.zoomMax(); }]]) {
    const s = scene(w, h), {cam, cs, rig, W, at} = s, heart = at(W.core); cs.auto = false; change(s, 'boss'); before(s); const {yaw, pitch, dist} = cam;
    const share = change(s, 'project'), off = length(at(W.core).map((v, i) => v - heart[i]));
    assert.ok(off < 1, `${name}, ${w}: the heart stands ${off.toFixed(0)} px beside its place`); assert.ok(share < .08, `${name}, ${w}: one picture does ${(share * 100).toFixed(0)} percent of the way`);
    assert.equal(cam.yaw, yaw); assert.equal(cam.pitch, pitch); assert.ok(Math.abs(cam.dist - Math.min(dist, rig.zoomMax())) < .5, `${name}, ${w}: the zoom changes from ${dist.toFixed(0)} to ${cam.dist.toFixed(0)}`);
  }
  // Whoever turns and zooms while the heart is on its way keeps both, and the heart still arrives.
  { const s = scene(390, 844), {cam, cs, rig, W, at, E} = s, heart = at(W.core); cs.auto = false; cs.manual = true; cam.tz += 25; rig.recentre(); steps(s, 20); rig.takeover(); rig.turn(.5, 0); cam.dist = 120; const {yaw} = cam; steps(s); assert.ok(length(at(W.core).map((v, i) => v - heart[i])) < 1); assert.equal(cam.yaw, yaw); assert.equal(cam.dist, 120); assert.equal(rig.isGliding(), false); }
  // A panel that was open during the change closes: the heart takes its place in the whole window.
  { const s = scene(1440, 900), {cam, cs, rig, W, at} = s, heart = at(W.core); cs.auto = false; cs.manual = true; s.board.hidden = false; cs.m = {...cs.m, l: 480}; rig.onMargins(); steps(s); rig.recentre(); steps(s); s.board.hidden = true; cs.m = {...cs.m, l: 12}; rig.onMargins(); steps(s); assert.ok(length(at(W.core).map((v, i) => v - heart[i])) < 1, 'the heart stays beside its place after the panel closes'); cam.update(1440, 900); }
});

test('whoever opens Boss during a flight sees the thing set off from where it flies', () => {
  for (const [w, h] of SIZES) for (const pick of [W => W.machines[0], W => W.hubs.web, W => W.agents.find(W.movable)]) {
    const {W, E, rig, fling, at, picture} = scene(w, h), o = pick(W), [x, y] = at(o); fling.take(o, x, y); for (let i = 0; i < 9; i++) fling.move(x + i * 14, y + i * 9, i * 8); fling.letGo(64); picture(30);
    const seen = () => [o.x, o.y, o.z], from = seen(); assert.ok(length(o.add) > 1, `${o.id} does not fly`); rig.relayout('boss'); assert.ok(o.route, `${o.id} has no way to Boss`);
    fling.off(); E.now += 1 / 60; rig.stepObjects(1 / 60); fling.step(1 / 60); const jump = length(seen().map((v, i) => v - from[i])); assert.ok(jump < .5, `${w}: ${o.id} jumps ${jump.toFixed(1)} units`); assert.equal(fling.flying(), false);
  }
});

test('zooming out leaves the heart in its place, and brings one that stands beside it softly back', () => {
  for (const [w, h] of SIZES) for (const yaw of [0, .9, -2.2]) {
    const name = `${w}, turned by ${yaw}`, s = scene(w, h), {W, cam, cs, E, rig, at, turn} = s, heart = at(W.core), off = () => length(at(W.core).map((v, i) => v - heart[i])), step = () => { E.now += 1 / 60; rig.camStep(1 / 60); cam.update(w, h); };
    const run = n => { let last = off(), most = 0; const from = last; for (let i = 0; i < n; i++) { step(); most = Math.max(most, Math.abs(off() - last)); last = off(); } return from < 5 ? 0 : most / from; };
    if (yaw) turn(yaw, 0); cs.auto = false; cs.manual = true; const whole = cam.dist, zoom = k => { rig.zoom(k); cam.update(w, h); };
    for (let i = 0; i < 8; i++) { zoom(1.12); assert.ok(off() < .5, `${name}: the heart moves by ${off().toFixed(1)} px`); step(); } run(90); assert.ok(off() < .5); assert.ok(Math.abs(cam.dist - rig.zoomMax()) < .5, 'the way out ends before the limit');
    // The way in goes to the middle of the window as before. Close to a thing the first steps out stay there.
    const aim = [cam.tx, cam.ty, cam.tz]; while (cam.dist > whole * .3) zoom(.88); assert.deepEqual([cam.tx, cam.ty, cam.tz], aim, 'the way in goes elsewhere'); rig.pan(40, 30); const near = [cam.tx, cam.ty, cam.tz]; zoom(1.12); run(90); assert.ok(length([cam.tx, cam.ty, cam.tz].map((v, i) => v - near[i])) < 1e-6, 'the view leaves what one looks at');
    // Further out the heart comes back within a second, also when the wheel turns on and on. No picture does a large part of the way.
    while (cam.dist < whole * .6) zoom(1.12); assert.ok(off() > 5, `${name}: nothing to bring back`); let share = run(20); zoom(1.05); share = Math.max(share, run(70)); assert.ok(off() < .5, `${name}: the heart stands ${off().toFixed(0)} px beside its place`); assert.ok(share < .1, `${name}: one picture does ${(share * 100).toFixed(0)} percent of the way`);
    // A move by hand right after the wheel counts.
    zoom(1.05); rig.pan(60, 0); cam.update(w, h); const moved = off(); run(90); assert.ok(Math.abs(off() - moved) < .5, 'the move by hand is lost'); zoom(1.05); run(20); cam.tx += 20; cam.update(w, h); const put = off(); run(90); assert.ok(Math.abs(off() - put) < .5, 'the place that somebody chose is lost');
  }
  // A panel opens while the heart is still on its way: after it closes the heart takes its place in the whole window, and the zoom is the same.
  for (const [w, h] of SIZES) for (const begin of [s => s.rig.zoom(1.3), s => s.rig.recentre()]) {
    const s = scene(w, h), {W, cam, cs, E, rig, board, at} = s, heart = at(W.core), steps = n => { for (let i = 0; i < n; i++) { E.now += 1 / 60; rig.camStep(1 / 60); cam.update(w, h); } }, m = {...cs.m}; rig.onMargins(); cs.auto = false; cs.manual = true; cam.tx += 6; begin(s); steps(10); const {dist} = cam;
    board.hidden = false; cs.m = w < 720 ? {...m, b: 420} : {...m, l: 480}; rig.onMargins(); steps(120); board.hidden = true; cs.m = m; rig.onMargins(); steps(120); const off = length(at(W.core).map((v, i) => v - heart[i])); assert.ok(off < 1, `${w}: the heart stands ${off.toFixed(0)} px beside its place after the panel`); assert.ok(Math.abs(cam.dist - dist) < 1, `${w}: the zoom changes from ${dist.toFixed(0)} to ${cam.dist.toFixed(0)}`);
  }
  // A move by hand in the same moment in which a panel opens is still there after it closes.
  { const s = scene(1440, 900), {cam, cs, E, rig, board} = s, steps = n => { for (let i = 0; i < n; i++) { E.now += 1 / 60; rig.camStep(1 / 60); cam.update(1440, 900); } }, m = {...cs.m}; rig.onMargins(); cs.auto = false; cs.manual = true; cam.tx += 6; rig.zoom(1.3); steps(10); rig.pan(120, 0); const {tx} = cam; board.hidden = false; cs.m = {...m, l: 480}; rig.onMargins(); steps(120); board.hidden = true; cs.m = m; rig.onMargins(); steps(120); assert.ok(Math.abs(cam.tx - tx) < 1e-6, 'the panel takes the move by hand back'); }
});

// Pulls a thing by a part of the way from its centre to its place and throws it along that line, in pixels per second. The clock of the map runs on, as in the page.
function thrown(s, o, part, speed = 0) {
  const {W, fling, at, rig} = s, c = at(o.anchor || W.core), a = at(o), d = a.map((v, i) => (v - c[i]) * part), l = length(d) || 1, z = a.map((v, i) => v + d[i]);
  fling.take(o, ...a); fling.move(...z, 10); s.picture(2); for (let i = 1; i <= 4; i++) fling.move(...z.map((v, k) => v + d[k] / l * speed * i * .01), 1000 + i * 10); fling.letGo(1040);
  return (dt = 1 / 60) => { fling.off(); W.step(dt); W.place(1, false); rig.stepObjects(dt); return fling.step(dt); };
}
const around = o => { const c = o.anchor || {x: 0, y: 0, z: 0}, d = [o.x - c.x, o.y - c.y, o.z - c.z]; if (!o.anchor) return Math.atan2(d[2], d[0]); const {sin, cos} = Math, n = o.onode, t = o.otilt; return Math.atan2(d[0] * sin(n) * cos(t) + d[1] * sin(t) + d[2] * cos(n) * cos(t), d[0] * cos(n) - d[2] * sin(n)); };

test('a thrown thing swings round its own centre and slips into its orbit with the speed of the orbit', () => {
  // An outside service stands at the edge of the window, so it is pulled inward.
  for (const [w, h] of SIZES) for (const pick of [W => W.agents.find(a => W.movable(a) && !a.anchor.mid), W => W.projects[0], W => W.machines[1], W => W.hubs.web]) {
    const s = scene(w, h), o = pick(s.W), next = thrown(s, o, o.type === 'hub' ? -.5 : .5, 200), heart = s.at(s.W.core), name = `${w}x${h} ${o.id}`; let sweep = 0, last = around(o), n = 0, p = null, most = 0, speed = null;
    while (next(), o.fling) { let d = around(o) - last; last = around(o); d -= 2 * Math.PI * Math.round(d / 2 / Math.PI); assert.ok(d > -.01, `${name} turns back by ${d.toFixed(3)} after ${n} pictures`); sweep += d; n++; const now = [o.x, o.y, o.z], v = p && now.map((q, i) => q - p[i]); if (speed) most = Math.max(most, length(v.map((q, i) => q - speed[i]))); speed = v; p = now; assert.deepEqual(s.at(s.W.core), heart, 'the heart moved'); assert.ok(n < 700, `${name} never comes home`); }
    assert.ok(sweep > 2.4, `${name} goes only ${sweep.toFixed(1)} round its centre`); assert.ok(Math.abs(n / 60 - FLIGHT[o.type].time) < .1, `${name} is home after ${(n / 60).toFixed(1)} s`);
    // The first pictures on the orbit go on just as the last ones of the flight.
    const v = [o.x - p[0], o.y - p[1], o.z - p[2]]; assert.ok(length(v.map((q, i) => q - speed[i])) < .02, `${name} jumps into its orbit`); assert.ok(most < 2.5, `${name} changes its speed by ${most.toFixed(2)} in one picture`); }
});

test('a small pull makes a small curve, and nothing changes suddenly between a small and a large one', () => {
  const path = part => { const s = scene(1440, 900), o = s.W.projects[0], next = thrown(s, o, part), out = []; while (next(), o.fling) out.push([...o.add]); return out; };
  const small = path(.05), far = p => Math.max(...p.map(length)); assert.ok(far(small) < 8, `a small pull leads ${far(small).toFixed(1)} away`); assert.ok(small.some(p => Math.abs(p[0] * small[0][2] - p[2] * small[0][0]) > .3 * length(small[0]) ** 2), 'a small pull snaps straight back');
  let last = null; for (let part = .02; part < .16; part += .01) { const now = path(part); if (last) { const d = Math.max(...now.map((p, i) => length(p.map((v, k) => v - (last[i] || [0, 0, 0])[k])))); assert.ok(d < 4, `one step more in the hand moves the path by ${d.toFixed(1)}`); } last = now; }
});

test('the others bend a little toward a thing that flies, their crews too, and after ten throws everything is where it belongs', () => {
  const s = scene(1440, 900), {W, fling} = s, p = W.projects[0], bent = new Map(); let next = thrown(s, p, -.5, 300); const run = () => { let n = 0; while (next()) { for (const o of W.objs) if (o !== p && o.add && o.anchor !== p && !o.fling) bent.set(o, Math.max(bent.get(o) || 0, length(o.add))); assert.equal(W.core.add ?? null, null, 'the heart moved'); assert.ok(n++ < 700, 'it never ends'); } }; run();
  const others = [...W.machines, ...W.projects.filter(o => o !== p)].map(o => bent.get(o) || 0); assert.ok(Math.max(...others) > .4, 'the others feel nothing'); assert.ok(Math.max(...bent.values()) < 2.6, `something bends by ${Math.max(...bent.values()).toFixed(1)}`); assert.ok(W.agents.some(a => a.anchor !== p && bent.get(a) > .05), 'the crews stay behind');
  // A light thing far away pulls less than a planet.
  const most = Math.max(...others); bent.clear(); next = thrown(s, W.agents.find(a => W.movable(a) && !a.anchor.mid && a.anchor !== p), .5, 300); run(); assert.ok(Math.max(...W.machines.map(o => bent.get(o) || 0)) < most / 2, 'an agent pulls like a planet');
  for (let i = 0; i < 10; i++) { next = thrown(s, [...W.projects, ...W.machines, W.hubs.you][i], i % 2 ? .4 : -.4, 400); for (let k = 0; k < 40; k++) next(); } run(); assert.ok(!fling.flying()); assert.ok(W.objs.every(o => !o.add && !o.lag && !o.sway && !o.fling), 'something is left over');
});

test('nothing jumps when several things fly at once or a bent one is taken, and the ring only spirals to the middle', () => {
  const s = scene(1440, 900), {W, fling} = s, [a, b] = W.projects, step = thrown(s, a, -.4, 300); for (let i = 0; i < 100; i++) step(); const next = thrown(s, b, .4, 300), old = new Map();
  for (let i = 0; i < 620; i++) { next(); for (const o of [...W.projects, ...W.machines]) { const now = [o.x, o.y, o.z], m = old.get(o), v = m && now.map((q, k) => q - m.p[k]); if (m?.v) { const d = length(v.map((q, k) => q - m.v[k])); assert.ok(d < 1.5, `${o.id} jumps by ${d.toFixed(2)} in picture ${i}`); } old.set(o, {p: now, v}); } }
  // The keyboard takes a thing that the flight of another has bent. It stays where it is.
  const t = scene(1440, 900), m = t.W.machines[0], go = thrown(t, t.W.projects[0], -.5, 300); for (let i = 0; i < 200; i++) go(); const was = [m.x, m.y, m.z]; assert.ok(length(m.add || [0, 0, 0]) > .05); t.fling.take(m); t.picture(); assert.ok(length([m.x, m.y, m.z].map((v, i) => v - was[i])) < .05, 'a bent thing jumps in the hand');
  const r = scene(1440, 900), you = r.W.hubs.you, q = r.at(r.W.machines[0]); r.fling.take(r.fling.rings[0], ...q); r.fling.move(q[0] + 90, q[1] + 30, 10); r.picture(); r.fling.letGo(500); let far = length(you.add); while (r.picture()) { const now = length(you.add || [0, 0, 0]); assert.ok(now < far + .02, 'the ring swings out again'); far = now; }
});

test('a thing taken and let go without a move stays, a second hand starts anew, and a throw starts with its own speed', () => {
  const s = scene(1440, 900), {W, fling, at, picture} = s, m = W.machines[0], was = [m.x, m.y, m.z]; fling.take(m); picture(); fling.letGo(); picture(5); assert.deepEqual([m.x, m.y, m.z], was, 'a thing that nobody moved is gone'); assert.ok(!fling.flying());
  // Caught, moved and let go between two pictures: the new place counts, not the old flight.
  const p = W.projects[0], next = thrown(s, p, -.4, 300); for (let i = 0; i < 120; i++) next(); const a = at(p); fling.take(p, ...a); fling.move(a[0] + 90, a[1], 10); fling.letGo(500); const to = [p.x, p.y, p.z]; next(); assert.ok(length([p.x, p.y, p.z].map((v, i) => v - to[i])) < 1, 'the old flight goes on after a new one began');
  // The first picture after the hand has the speed of the hand, outward, inward and sideways.
  for (const part of [.3, -.3]) { const t = scene(1440, 900), o = t.W.projects[0], go = thrown(t, o, part, 400), b = t.at(o); go(); go(); const c = t.at(o), v = length(c.map((q, i) => q - b[i])) * 30; assert.ok(v > 280 && v < 700, `a throw with 400 px/s starts with ${v.toFixed(0)}`); }
  // An agent let go a little to the left or to the right of the same line makes the same rounds.
  const rounds = side => { const t = scene(1440, 900), o = t.W.agents.find(a => t.W.movable(a) && !a.anchor.mid), n = around(o) + side, {sin, cos} = Math, R = o.orad * 1.6, x = [cos(o.onode) * cos(n) + sin(o.onode) * cos(o.otilt) * sin(n), sin(o.otilt) * sin(n), -sin(o.onode) * cos(n) + cos(o.onode) * cos(o.otilt) * sin(n)]; t.fling.take(o); o.fling.p = ['x', 'y', 'z'].map((k, i) => o.anchor[k] + x[i] * R - o[k]); t.fling.letGo(); let sum = 0, last = null; while (t.picture()) { const q = around(o); if (last !== null) { const d = q - last; sum += d - 2 * Math.PI * Math.round(d / 2 / Math.PI); } last = q; } return sum; };
  assert.ok(Math.abs(rounds(.03) - rounds(-.03)) < .3, `${rounds(.03).toFixed(1)} and ${rounds(-.03).toFixed(1)}`);
  // The keyboard pulls no farther than the edge of the window, so nothing jumps back when it lets go.
  const k = scene(1440, 900), c = k.W.machines[0]; k.fling.take(c); for (let i = 0; i < 40; i++) { k.fling.nudge(60, 0); k.picture(); } const e = k.at(c); assert.ok(e[0] < 1440 + 20, `it stands at ${e[0].toFixed(0)}`); k.fling.letGo(); k.picture(); assert.ok(length(k.at(c).map((v, i) => v - e[i])) < 6, 'it jumps when the keyboard lets go');
  const q = scene(1440, 900), d = q.W.machines[0]; q.fling.take(d); for (let i = 0; i < 40; i++) { q.fling.nudge(60, 0); q.picture(); } const f = q.at(d); q.picture(60); assert.ok(length(q.at(d).map((v, i) => v - f[i])) < .1, 'a held thing creeps along the edge');
  q.fling.letGo(); q.picture(600); const g = q.fling.rings[0]; q.fling.take(g); for (let i = 0; i < 60; i++) { q.fling.nudge(60, 0); q.picture(); } assert.ok(length(g.fling.p) <= q.W.rings[0][0] + 1e-6, 'the keyboard pulls the ring out of the window');
  // A new size of the window with reduced motion takes the places at once. The thing in the hand and the one on its way keep their distance to them.
  for (const hold of [true, false]) { const r = scene(1440, 900, {reduce: true}), o = r.W.machines[0], x = r.at(o); r.fling.take(o, ...x); r.fling.move(x[0] + 60, x[1], 10); r.picture(); if (!hold) { r.fling.letGo(500); r.picture(3); } const was = [...o.add]; globalThis.innerWidth = 1100; r.rig.syncLayout(); assert.ok(length(o.add.map((v, i) => v - was[i])) < (hold ? 6 : .1), 'the offset changed'); r.fling.off(); assert.ok(length([o.x - o.tx, o.y - o.ty, o.z - o.tz]) < 1e-9, 'an offset was taken away twice'); }
});

test('the hardest throw stays in the picture, and a zoom during the flight moves nothing suddenly', () => {
  for (const [w, h] of SIZES) for (const side of [-1, 1]) { const s = scene(w, h); for (const o of [...s.W.projects, ...s.W.machines, s.W.hubs.web, s.W.hubs.claude]) { const a = s.at(o); s.fling.take(o, ...a); for (let i = 1; i <= 6; i++) s.fling.move(a[0] + side * i * 45, a[1] + side * i * 30, i * 9); s.fling.letGo(56);
    let n = 0; while (s.picture()) { const q = s.at(o); assert.ok(q[0] > 0 && q[0] < w && q[1] > 0 && q[1] < h, `${w}x${h}: ${o.id} is at ${q.map(Math.round)} after ${n} pictures`); n++; } } }
  // Zooming in by a little in each picture, until the orbit no longer fits: the place in the window goes on evenly.
  const s = scene(390, 844), o = s.W.projects[0], next = thrown(s, o, .6, 900), d = s.cam.dist; let last = null, v = null; for (let i = 0; i < 300; i++) { next(); s.cam.dist = d * (1 - i / 600); s.cam.update(390, 844); const q = s.at(o), now = last && q.map((x, k) => x - last[k]); if (v) assert.ok(length(now.map((x, k) => x - v[k])) < 9, `it jumps in picture ${i}`); v = now; last = q; }
});

test('an agent whose session moves to another planet in the air flies on from where one sees it', () => {
  for (const [w, h] of SIZES) for (const after of [1, 40, 200]) for (const hold of [false, true]) {
    const s = scene(w, h), {W, rig, at, fling, picture} = s, o = W.agents.find(a => W.movable(a) && !a.anchor.mid && !a.lead), from = o.anchor, to = W.projects.filter(p => p !== from).sort((a, b) => Math.hypot(b.x - from.x, b.z - from.z) - Math.hypot(a.x - from.x, a.z - from.z))[0], name = `${w}, ${o.id} after ${after} pictures${hold ? ' in the hand' : ''}`;
    let next = thrown(s, o, .8, 300); for (let i = 0; i < after; i++) next(); if (hold) { fling.take(o, ...at(o)); picture(); }
    // A new report of the session: the agent belongs to another planet, and the page arranges all things anew.
    let last = at(o); const steps = []; o.project = to; rig.relayout('project'); assert.equal(o.anchor, to);
    for (let i = 0; i < 700; i++) { next(); if (hold && i === 9) { assert.equal(fling.held(), o, `${name}: it falls out of the hand`); fling.letGo(500); } const q = at(o); steps.push(length(q.map((v, k) => v - last[k]))); last = q; }
    assert.ok(steps[0] < 25, `${name}: it jumps by ${steps[0].toFixed(0)} px`); assert.ok(Math.max(...steps) < 25, `${name}: one picture moves it by ${Math.max(...steps).toFixed(0)} px`);
    assert.ok(!fling.flying(), `${name}: it still flies`); assert.ok(length([o.x - o.tx, o.y - o.ty, o.z - o.tz]) < .1, `${name}: it is not at its new planet`);
  }
});

test('the last agent of a planet flies on without a jump when its session moves, the old planet goes and the new one takes another place', () => {
  // A busy computer draws ten pictures a second. The way must not depend on that.
  for (const [w, h] of SIZES) for (const dt of [1 / 60, .1]) for (const after of [1, 80]) {
    const s = scene(w, h), {W, rig, at, fling} = s, [from, to] = [...W.projects].sort((a, b) => a.name < b.name ? -1 : 1), o = W.agents.find(a => a.anchor === from && !a.lead), name = `${w}, ${Math.round(1 / dt)} pictures a second, thrown ${after} pictures before`;
    for (const x of [...W.agents]) if (x !== o && x.project !== to) W.remove(x); for (const p of [...W.projects]) if (p !== from && p !== to) W.remove(p); o.project = from; rig.relayout('project');
    for (const x of W.objs) Object.assign(x, {x: x.tx, y: x.ty, z: x.tz, route: null}); W.place(1, false); Object.assign(o, {x: o.tx, y: o.ty, z: o.tz});
    const next = thrown(s, o, .8, 300), start = [to.x, to.z]; for (let i = 0; i < after; i++) next(); let last = at(o), most = 0;
    o.project = to; W.remove(from); rig.relayout('project'); for (let i = 0; i < 12 / dt; i++) { next(dt); const q = at(o); most = Math.max(most, length(q.map((v, k) => v - last[k]))); last = q; }
    assert.ok(length([to.x - start[0], to.z - start[1]]) > 20, `${name}: the new planet keeps its place, so this proves nothing`);
    assert.ok(most / dt < 2700, `${name}: it moves at ${(most / dt).toFixed(0)} px a second`); assert.ok(!fling.flying() && length([o.x - o.tx, o.y - o.ty, o.z - o.tz]) < .1, `${name}: it is not at its new planet`);
  }
});

test('a thrown agent that has moved flies on without a jump when a later layout changes its orbit', () => {
  // Its orbit gets smaller because it leads others now, or it is a bot between two planets and a third one comes or goes.
  for (const [w, h] of SIZES) for (const kind of ['lead', 'pair']) for (const wait of [30, 200, 395]) {
    const s = scene(w, h), {W, rig, at, fling} = s, [p, q, r] = [...W.projects].sort((a, b) => a.name < b.name ? -1 : 1), o = W.agents.find(a => a.anchor === p && !a.lead && !a.bot), name = `${w}, ${kind}, ${wait} pictures after the move`, next = thrown(s, o, .8, 300);
    try {
      next(); if (kind === 'pair') { o.bot = true; OVERSEES[o.name] = [q.name, r.name]; } else o.project = q; rig.relayout('project'); for (let i = 0; i < wait; i++) next();
      assert.ok(o.fling?.bound, `${name}: it does not fly any more, so this proves nothing`); let last = at(o); next(); let now = at(o), usual = length(now.map((v, k) => v - last[k])); last = now;
      if (kind === 'pair') { for (const x of W.agents.filter(a => a.project === p && a !== o)) W.remove(x); W.remove(p); } else o.lead = true; const orbit = o.orad, middle = o.anchor.x; rig.relayout('project');
      assert.ok(Math.abs(o.orad - orbit) > 1 || Math.abs(o.anchor.x - middle) > 1, `${name}: the orbit stays the same, so this proves nothing`);
      next(); now = at(o); const step = length(now.map((v, k) => v - last[k])); assert.ok(step < usual + 8, `${name}: one picture moves it by ${step.toFixed(0)} px and the one before by ${usual.toFixed(0)}`);
      for (let i = 0; i < 700; i++) next(); assert.ok(!fling.flying() && length([o.x - o.tx, o.y - o.ty, o.z - o.tz]) < .1, `${name}: it is not at its place`);
    } finally { delete OVERSEES[o.name]; }
  }
});

test('Home brings the whole view back while the mouse still pulls a thing', () => {
  for (const [w, h] of SIZES) { const {W, cam, cs, E, ptrs, rig, fling, at} = scene(w, h), o = W.projects[0], whole = cam.dist, step = n => { for (let i = 0; i < n; i++) { E.now += 1 / 60; rig.camStep(1 / 60); cam.update(w, h); } };
    cs.manual = true; cam.dist = whole * .6; cam.update(w, h);
    // The events of the page: the mouse goes down on a planet and pulls it, then Home, then the mouse moves on with its button down.
    const a = at(o), move = n => { if (!ptrs.has(1)) return; rig.takeover(); fling.move(a[0] + n, a[1], n); }; ptrs.set(1, {x: a[0], y: a[1]}); rig.takeover(); fling.take(o, ...a); move(20); step(5);
    rig.goHome(0, false, true); for (let n = 21; n < 60; n++) { move(n); step(1); } step(700);
    assert.ok(Math.abs(cam.dist - whole) < 1, `${w}: the view stands at ${cam.dist.toFixed(1)} and not at ${whole.toFixed(1)}`); assert.equal(fling.held(), null, 'the thing hangs in a hand that is gone'); }
});
