import test from 'node:test';
import assert from 'node:assert/strict';
import {addLabels} from './labels.mjs';
import {attention, stateKey, NEED_WORDS} from './sim.mjs';
import {demoWorld} from './demo.mjs';
import {makeMix} from './theme.mjs';
import {createRenderer} from './gl.mjs';
import {startIkarus, launchBrowser} from './decisions-board.fixture.mjs';

const THEME = makeMix(), agent = (name, state, why = '') => ({name, state, why});

test('every state has one colour of the shared palette, and a failed or refused wait reads red', () => {
  assert.equal(stateKey(agent('a', 'wait', 'failed')), 'fail'); assert.equal(stateKey(agent('a', 'wait', 'approval')), 'fail'); assert.equal(stateKey(agent('a', 'wait', 'question')), 'need');
  for (const state of ['work', 'think', 'done', 'harvest', 'idle', 'gone', 'fail', 'need']) assert.ok(THEME.colors[THEME.state[state]], 'no colour for ' + state);
  assert.ok(attention(agent('a', 'wait', 'failed')) < attention(agent('a', 'wait', 'question')) && attention(agent('a', 'wait', 'question')) < attention(agent('a', 'work')));
});

// Draws the labels of a Boss scene on a canvas whose letters are 6 px wide, so the layout does not depend on a font. Every label must keep clear of the other labels and of the light and picture of every agent but its own one, and the drawn texts must be those in `shown`.
function bossLabels(agents, {objs = agents, fx = [], icons = () => {}, shown}) {
  Object.assign(globalThis, {innerWidth: 800, innerHeight: 600, getComputedStyle: () => ({fontFamily: 'sans-serif'}), document: {body: {}}});
  const g2 = new Proxy({measureText: txt => ({width: 6 * txt.length})}, {get: (t, k) => k in t ? t[k] : () => {}, set: () => true});
  const E = {W: {mode: 'boss', agents, objs, fx, flights: [], sel: null, maxHero: 3, t: 0}, cam: {project: (x, y) => ({x, y, w: 1, s: 10})}, THEME: makeMix(), phone: false};
  addLabels(E, g2, {cs: {m: {t: 0, b: 0, l: 0, r: 0}}, ui: {labels: true}, icons}).draw();
  // A chip keeps 3 px of air around it in the placed list, so its painted box is 3 px smaller on each side.
  const chips = new Map([...agents.filter(a => a.state === 'wait').map(a => [a.why, a]), ...fx.map(x => [x.label, x.o])]);
  const labels = E.placed.filter(r => r[4] !== undefined).map(r => chips.has(r[4]) ? [r[0] + 3, r[1] + 3, r[2] - 6, r[3] - 6, r[4]] : r);
  const discs = agents.flatMap(a => [{a, x: a.x, y: a.y, r: 10 * a.r, what: 'light'}, ...(a.drawn ? [{a, ...a.drawn, what: 'picture'}] : [])]);
  const meets = ([x, y, w, h], d) => Math.hypot(Math.max(x - d.x, 0, d.x - x - w), Math.max(y - d.y, 0, d.y - y - h)) < d.r;
  for (const r of labels) for (const d of discs) if (d.a !== chips.get(r[4])) assert.ok(!meets(r, d), `"${r[4]}" lies on the ${d.what} of ${d.a.name}`);
  for (const r of labels) for (const q of labels) if (r !== q) assert.ok(!(r[0] < q[0] + q[2] && r[0] + r[2] > q[0] && r[1] < q[1] + q[3] && r[1] + r[3] > q[1]), `"${r[4]}" lies on "${q[4]}"`);
  assert.deepEqual(labels.map(r => r[4]).sort(), shown.slice().sort());
}
const boss = (name, x, y, extra) => ({type: 'agent', id: name, name, x, y, z: 0, r: 1, vis: 1, state: 'work', ...extra});

test('in a Boss row no label lies on another label or on the light or picture of another agent, and the hub, the waiting bot and every note keep their labels', () => {
  // A Boss row as it stands on screen: the hub over the dispatcher, four bots 90 px apart under it with lights of 10 px and pictures of 12 px in radius. The dispatcher's light is 3 px, so its picture reaches far past it.
  // Arlo's picture was pushed 40 px off its light, under the worker hs-0. The workers have no picture, and k-2 is still fading in.
  const bobbin = boss('Bobbin', 400, 300, {r: .3, pic: true}), bots = ['Arlo', 'BIRCH', 'Emery'].map((n, i) => boss(n, 300 + 90 * i, 400, {pic: true})), kelp = boss('KELP', 570, 400, {state: 'wait', why: 'approval', pic: true});
  const workers = [boss('hs-0', 260, 360), boss('k-1', 570, 440), boss('k-2', 570, 470, {vis: .3})];
  const hub = {type: 'hub', name: 'You', x: 400, y: 268, z: 0, r: 1, vis: 1}, agents = [bobbin, ...bots, kelp, ...workers], moved = {Arlo: [-40, 0]};
  const fx = bots.map((o, i) => ({type: 'note', top: true, o, label: 'done ' + i, kc: 'ok', life: 9, t0: 0}));
  const icons = P => { for (const a of agents) { const p = P(a), [dx, dy] = moved[a.name] || [0, 0]; a.drawn = a.pic && p ? {x: p.x + dx, y: p.y + dy, r: 12} : null; } };
  bossLabels(agents, {objs: [hub, ...agents], fx, icons, shown: ['You', 'approval', ...fx.map(x => x.label)]});
});

test('in a crowded Boss crew a waiting worker keeps its need chip further out when every place beside it lies on a neighbour', () => {
  // Three columns of workers 30 px apart: every place beside w-3 meets the light of a neighbour.
  const agents = [170, 200, 230].flatMap(x => [0, 1, 2, 3, 4, 5, 6].map(i => boss((x === 200 ? 'w-' : 'n' + x + '-') + i, x, 200 + 30 * i)));
  Object.assign(agents[10], {state: 'wait', why: 'approval'});
  bossLabels(agents, {shown: ['approval']});
});

test('Plot mode keeps labels clear of the lights of agents, and a single repository reads singular', () => {
  Object.assign(globalThis, {innerWidth: 800, innerHeight: 600, getComputedStyle: () => ({fontFamily: 'sans-serif'}), document: {body: {}}});
  const drawn = [];
  const g2 = new Proxy({measureText: txt => ({width: 6 * txt.length}), fillText: txt => drawn.push(String(txt))}, {get: (t, k) => k in t ? t[k] : () => {}, set: () => true});
  const p0 = {type: 'project', name: 'solo', x: 300, y: 260, z: 0, r: 1.5, vis: 1, repos: ['only-repo']};
  const a1 = boss('alpha-1', 300, 230, {r: 1.2, state: 'work'}), a2 = boss('alpha-2', 360, 260, {r: 1.2, state: 'work'});
  const E = {W: {mode: 'project', agents: [a1, a2], projects: [p0], objs: [p0, a1, a2], fx: [], flights: [], sel: null, maxHero: 3, t: 0, projRepos: () => ['very-long-repository-name-1', 'very-long-repository-name-2']}, cam: {project: (x, y) => ({x, y, w: 1, s: 10})}, THEME: makeMix(), phone: false};
  addLabels(E, g2, {cs: {m: {t: 0, b: 0, l: 0, r: 0}}, ui: {labels: true}, icons: () => {}}).draw();
  const meets = ([x, y, w, h], d) => Math.hypot(Math.max(x - d.x, 0, d.x - x - w), Math.max(y - d.y, 0, d.y - y - h)) < d.r;
  const labels = E.placed.filter(r => r[4] !== undefined);
  assert.ok(labels.length > 0);
  for (const r of labels) for (const a of [a1, a2]) assert.ok(!meets(r, {x: a.x, y: a.y, r: 10 * a.r}), `Plot label "${r[4]}" overlaps ${a.name}`);
  // Single repository fallback uses singular '1 repository'.
  drawn.length = 0; E.W.projRepos = () => ['r'.repeat(110)];
  addLabels(E, g2, {cs: {m: {t: 0, b: 0, l: 0, r: 0}}, ui: {labels: true}, icons: () => {}}).draw();
  assert.ok(drawn.includes('1 repository'), `expected singular "1 repository", got: ${drawn.join(', ')}`);
  assert.ok(!drawn.includes('1 repositories'));
});

test('labels draw in 60 fps lockstep during active transitions and pace calmly when stationary', () => {
  Object.assign(globalThis, {innerWidth: 800, innerHeight: 600, getComputedStyle: () => ({fontFamily: 'sans-serif'}), document: {body: {}}});
  let clears = 0;
  const g2 = new Proxy({clearRect: () => { clears++; }, measureText: txt => ({width: 6 * txt.length})}, {get: (t, k) => k in t ? t[k] : () => {}, set: () => true});
  const a1 = boss('alpha-1', 300, 260, {r: 1.2, state: 'work'});
  const E = {W: {mode: 'project', agents: [a1], projects: [], objs: [a1], fx: [], flights: [], sel: null, maxHero: 3, t: 0}, cam: {project: (x, y) => ({x, y, w: 1, s: 10})}, THEME: makeMix(), phone: false};
  const lb = addLabels(E, g2, {cs: {m: {t: 0, b: 0, l: 0, r: 0}}, ui: {labels: true}, icons: () => {}});
  // Active transition (`fast = true`): every 16.7 ms frame must redraw without 80-220 ms throttling.
  lb.draw(100, true, true);
  lb.draw(116.7, false, true);
  lb.draw(133.4, false, true);
  assert.equal(clears, 3, 'active transitions must redraw 2D labels/icons on every frame');
  // Calm (`fast = false`): skips sub-60 ms redraws, redraws at >= 60 ms, and always honors `force = true`.
  lb.draw(166.7, false, false);
  assert.equal(clears, 3, 'calm frame < 60 ms skips redundant 2D redraw');
  lb.draw(195, false, false);
  assert.equal(clears, 4, 'calm frame >= 60 ms redraws');
  lb.draw(205, true, false);
  assert.equal(clears, 5, 'forced redraw bypasses calm pacing');
});

test('createRenderer defers LINK_STATUS via KHR_parallel_shader_compile and supports prewarmClouds', () => {
  const COMPLETION_STATUS_KHR = 0x91b1, LINK_STATUS = 0x8b82, ACTIVE_UNIFORMS = 0x8b86;
  let compileReady = false, linkQueries = 0, bufferUploads = 0;
  const gl = new Proxy({
    LINK_STATUS, ACTIVE_UNIFORMS, VERTEX_SHADER: 1, FRAGMENT_SHADER: 2, ARRAY_BUFFER: 3, STATIC_DRAW: 4, DYNAMIC_DRAW: 5,
    FLOAT: 6, TEXTURE_2D: 7, FRAMEBUFFER: 8, COLOR_ATTACHMENT0: 9, FRAMEBUFFER_COMPLETE: 10, R11F_G11F_B10F: 11,
    getExtension: name => name === 'KHR_parallel_shader_compile' ? {COMPLETION_STATUS_KHR} : {},
    createShader: () => ({}), createProgram: () => ({}), createBuffer: () => ({}), createVertexArray: () => ({}),
    createTexture: () => ({}), createFramebuffer: () => ({}),
    checkFramebufferStatus: () => 10,
    bufferData: () => { bufferUploads++; },
    getProgramParameter: (_p, param) => {
      if (param === COMPLETION_STATUS_KHR) return compileReady;
      if (param === LINK_STATUS) { linkQueries++; return true; }
      if (param === ACTIVE_UNIFORMS) return 0;
      return true;
    },
  }, {get: (t, k) => k in t ? t[k] : () => {}});
  const R = createRenderer({getContext: () => gl});
  assert.equal(linkQueries, 0, 'createRenderer must not block on LINK_STATUS when KHR_parallel_shader_compile is present');
  assert.equal(R.ready(), false, 'ready() must stay false while parallel compile is pending');
  assert.equal(linkQueries, 0);
  const beforePrewarm = bufferUploads;
  R.prewarmClouds([80, 520]);
  assert.equal(bufferUploads, beforePrewarm + 2, 'prewarmClouds must upload cloud VAOs eagerly before first draw');
  compileReady = true;
  assert.equal(R.ready(), true, 'ready() must finalize once COMPLETION_STATUS_KHR is true');
  assert.equal(linkQueries, 8, 'all 8 WebGL programs must be link-checked once ready');
});

test('parallel shader link failure inside tick logs error, shows nogl message, and stops the loop', {timeout: 120000}, async () => {
  const browser = await launchBrowser(); let ikarus;
  try {
    ikarus = await startIkarus({browser});
    const page = await browser.newPage({viewport: {width: 800, height: 600}});
    const pageErrors = [], consoleErrors = [];
    page.on('pageerror', err => pageErrors.push(err.message));
    page.on('console', msg => { if (msg.type() === 'error') consoleErrors.push(msg.text()); });
    await page.addInitScript(() => {
      const COMPLETION_STATUS_KHR = 0x91b1, origGetContext = HTMLCanvasElement.prototype.getContext;
      HTMLCanvasElement.prototype.getContext = function (type, opts) {
        const ctx = origGetContext.call(this, type, opts);
        if (type === 'webgl2' && ctx && !ctx.__failLink) {
          ctx.__failLink = true;
          const origExt = ctx.getExtension.bind(ctx), origParam = ctx.getProgramParameter.bind(ctx);
          let polls = 0;
          ctx.getExtension = name => name === 'KHR_parallel_shader_compile' ? {COMPLETION_STATUS_KHR} : origExt(name);
          ctx.getProgramParameter = (p, param) => {
            if (param === COMPLETION_STATUS_KHR) return ++polls > 1;
            if (param === ctx.LINK_STATUS) return false;
            return origParam(p, param);
          };
        }
        return ctx;
      };
    });
    await page.goto(ikarus.origin + '/?demo');
    await page.waitForFunction(() => document.getElementById('nogl')?.hidden === false, null, {timeout: 60000});
    // A loop that still runs asks for the programs again and logs the failure again.
    const frames = await page.evaluate(async () => {
      const E = window.__ikarus; E.markDirty(); E.wake();
      for (let n = 0; n < 5; n++) await new Promise(requestAnimationFrame);
      return E.frames;
    });
    assert.equal(frames, 0, 'render loop must stay stopped after link failure');
    assert.deepEqual(pageErrors, [], 'deferred link failure must be caught without an uncaught pageerror');
    assert.equal(consoleErrors.filter(m => m.includes('WebGL program link failed')).length, 1, 'the link failure must be logged once: ' + consoleErrors);
  } finally { await ikarus?.stop(); await browser.close(); }
});

test('plot and hub labels bound offsets and fall back cleanly with leader lines', () => {
  Object.assign(globalThis, {innerWidth: 393, innerHeight: 852, getComputedStyle: () => ({fontFamily: 'sans-serif'}), document: {body: {}}});
  const leaders = [];
  const g2 = new Proxy({
    measureText: txt => ({width: 6 * txt.length}),
    lineTo: (x, y) => leaders.push([x, y]),
  }, {get: (t, k) => k in t ? t[k] : () => {}, set: () => true});
  const plot = {type: 'project', name: 'self', x: 200, y: 300, z: 0, r: 2.64, vis: 1, total: 0, idx: 0, seed: .2, kick: 0};
  const hub = {type: 'hub', name: 'Gemini', x: 200, y: 420, z: 0, r: 2.4, vis: 1};
  // Block primary below slot for plot with an orbiting worker disc so fallback above/side + leader triggers.
  const blocker = boss('b0', 200, 336, {r: 1.8, state: 'idle'});
  const E = {W: {mode: 'project', agents: [blocker], projects: [plot], objs: [plot, hub, blocker], fx: [], flights: [], sel: null, maxHero: 2, t: 0},
    cam: {up: [0, 1, 0], project: (x, y) => ({x, y, w: 1, s: 12})}, THEME: makeMix(), phone: true};
  const labels = addLabels(E, g2, {cs: {m: {t: 80, b: 100, l: 12, r: 12}}, ui: {labels: true}, icons: () => {}});
  labels.draw();
  const selfBox = E.placed.find(r => r[4] === 'SELF'), gemBox = E.placed.find(r => r[4] === 'Gemini');
  assert.ok(selfBox && gemBox, 'blocked plot and hub must still place via fallback');
  assert.ok(Math.abs(selfBox[1] + selfBox[3] - plot.y) <= 32, `plot fallback stayed close: ${selfBox}`);
  // A service is a block that rises one and a half times its radius, so its name starts right below the block, and at most 93 px away at any zoom.
  assert.ok(gemBox[1] - hub.y >= hub.r * 12 * 1.5 && gemBox[1] - hub.y <= hub.r * 12 * 1.5 + 4, `hub name not right below its block: ${gemBox[1] - hub.y}`);
  hub.r = 9; hub.y = 500; labels.draw(); const near = E.placed.find(r => r[4] === 'Gemini'); assert.ok(near && near[1] - hub.y <= 93, `hub offset bounded at high zoom: ${near && near[1] - hub.y}`); hub.r = 2.4; hub.y = 420;
  assert.ok(leaders.length > 0, 'fallback plot label must draw a short leader line');
  blocker.x = 80; plot.x += .5;
  labels.draw();
  assert.deepEqual(E.placed.find(r => r[4] === 'SELF'), [selfBox[0] + .5, ...selfBox.slice(1)], 'keep a safe fallback as the worker moves away');
  blocker.x = plot.x; blocker.y = selfBox[1] + 8;
  labels.draw();
  assert.ok(E.placed.find(r => r[4] === 'SELF')?.[1] > plot.y, 'move back below when the worker blocks the old slot');
  // Plot with tickets avoids covering its projected ticket progress bar.
  const tracked = {type: 'project', name: 'birchforest', x: 200, y: 300, z: 0, r: 2.64, vis: 1, total: 2, idx: 1, seed: .3, kick: 0};
  const Ebar = {W: {mode: 'project', agents: [], projects: [tracked], objs: [tracked], fx: [], flights: [], sel: null, maxHero: 2, t: 0},
    cam: {up: [0, 1, 0], project: (x, y) => ({x, y: 300 - (y - 300) * 6.4, w: 1, s: 6.4})}, THEME: makeMix(), phone: true};
  addLabels(Ebar, g2, {cs: {m: {t: 80, b: 100, l: 12, r: 12}}, ui: {labels: true}, icons: () => {}}).draw();
  const barBox = Ebar.placed.find(r => r[4] === 'BIRCHFOREST'), barY = 300 + tracked.r * 2.05 * 6.4;
  assert.ok(barBox && (barBox[1] + barBox[3] <= barY - 4 || barBox[1] >= barY + 4), `title must not cover ticket bar at y=${barY}: ${barBox}`);
});

test('a live bot with a drawn picture skips its particle cloud, and a bot that ends keeps it for the end animation', () => {
  let clouds = 0;
  const E = {ta: 1, t: 2, dens: 1, ui: {labels: true}, C: {ok: [0, 1, 0], over: [1, 0, 0], gone: [.5, .5, .5], computer: [.5, .7, 1]}, W: {}, R: {}, cam: {up: [0, 1, 0], right: [1, 0, 0]},
    sp() {}, seg() {}, bbArc() {}, flatRing() {}, px: () => .1, agentLook: () => ({c: [1, 1, 1], gain: 1, mode: 0})};
  const theme = makeMix(); theme.init({phone: true, R: {}});
  const draw = state => theme.draw.agent(E, {type: 'agent', bot: true, r: 1.6, vis: 1, x: 0, y: 0, z: 0, seed: .1, over: 0, progress: null, recent: [], tool: 'codex', why: '', phase: '', phaseT: 0, end: '',
    machine: {tone: 'sender'}, drawn: {x: 10, y: 10, r: 11}, cloud: {draw: () => { clouds++; }}, state});
  draw('idle'); assert.equal(clouds, 0);
  draw('gone'); assert.equal(clouds, 1);
});

test('in a crowd two agents that need you at almost the same place both keep their mark, and the marks stay apart', () => {
  Object.assign(globalThis, {innerWidth: 390, innerHeight: 844, getComputedStyle: () => ({fontFamily: 'sans-serif'}), document: {body: {}}});
  const g2 = new Proxy({measureText: txt => ({width: 6 * txt.length})}, {get: (t, k) => k in t ? t[k] : () => {}, set: () => true});
  // A carpet of idle agents leaves no free place around the two.
  const crowd = Array.from({length: 150}, (_, i) => boss('i' + i, 60 + i % 10 * 30, 200 + Math.floor(i / 10) * 24, {r: 3, state: 'idle'}));
  const agents = [boss('w00', 210, 330, {r: 1.6, state: 'wait', why: 'approval'}), boss('w01', 200, 333, {r: 1.6, state: 'wait', why: 'question'}), ...crowd];
  const E = {W: {mode: 'project', agents, projects: [], objs: agents, fx: [], flights: [], sel: null, maxHero: 2, t: 0}, cam: {up: [0, 1, 0], project: (x, y) => ({x, y, w: 1, s: 12})}, THEME: makeMix(), phone: true};
  addLabels(E, g2, {cs: {m: {t: 80, b: 100, l: 12, r: 12}}, ui: {labels: true}, icons: () => {}}).draw();
  const [a, b] = ['approval', 'question'].map(text => E.placed.find(r => r[4] === text)); assert.ok(a && b, 'an agent that needs you has no mark');
  assert.ok(a[0] + a[2] <= b[0] || b[0] + b[2] <= a[0] || a[1] + a[3] <= b[1] || b[1] + b[3] <= a[1], 'the two marks cover each other');
});

test('the map draws no name of 36 agents, a waiting agent shows only its need, and planets, computers and hubs keep their labels', () => {
  Object.assign(globalThis, {getComputedStyle: () => ({fontFamily: 'sans-serif'}), document: {body: {}}});
  const whys = Object.keys(NEED_WORDS), states = ['work', 'think', 'done', 'idle', 'work'];
  for (const [w, h, phone] of [[390, 844, true], [1440, 900, false]]) for (const mode of ['project', 'boss']) for (const labels of [true, false]) {
    Object.assign(globalThis, {innerWidth: w, innerHeight: h});
    // Every sixth agent waits, each for another reason, and every fifth one is a bot with a picture.
    const agents = Array.from({length: 36}, (_, i) => boss(`crew-${i}-invented`, w * (.1 + .16 * (i % 6)), h * (.2 + .1 * Math.floor(i / 6)), {r: 1.6, bot: i % 5 === 0, lead: i % 5 === 0, ...i % 6 ? {state: states[i % 5]} : {state: 'wait', why: whys[i / 6]}}));
    const things = [{type: 'project', name: 'atlas', r: 2}, {type: 'machine', name: 'Laptop', r: 1.8}, {type: 'hub', key: 'you', name: 'You', r: 1.8}, {type: 'hub', key: 'vault', name: 'Vault', r: 1.8}].map((o, i) => ({...o, x: w * (.15 + .23 * i), y: h * .77, z: 0, vis: 1}));
    const objs = [...things, ...agents], drawn = [], g2 = new Proxy({measureText: txt => ({width: 6 * txt.length}), fillText: txt => drawn.push(String(txt))}, {get: (t, k) => k in t ? t[k] : () => {}, set: () => true});
    const E = {W: {mode, agents, objs, fx: [], flights: [], sel: null, maxHero: 2, t: 0}, cam: {up: [0, 1, 0], pitch: .5, project: (x, y) => ({x, y, w: 1, s: 8})}, THEME: makeMix(), phone};
    const page = addLabels(E, g2, {cs: {m: {t: 80, b: 100, l: 12, r: 12}}, ui: {labels}, icons: P => { for (const a of agents) { const p = P(a); a.drawn = a.bot && p ? {x: p.x, y: p.y, r: 11} : null; } }});
    // Nothing selected, then a tapped worker, bot and waiting agent.
    for (const sel of [null, agents[1], agents[5], agents[6]]) { E.W.sel = sel; drawn.length = 0; page.draw(); const where = `${mode}, ${w} px, labels ${labels}, selected ${sel?.name}`;
      assert.deepEqual(drawn.filter(t => t.includes('crew-')), [], 'an agent name is on the map: ' + where);
      for (const need of Object.values(NEED_WORDS)) assert.ok(drawn.includes(need), `the mark "${need}" is missing: ${where}`);
      for (const name of ['ATLAS', 'Laptop', 'You', 'Vault']) assert.equal(drawn.includes(name), labels, `${name}: ${where}`); }
  }
});

test('a tapped agent that waits keeps its mark in a crowd of agents that wait too', () => {
  Object.assign(globalThis, {innerWidth: 390, innerHeight: 844, getComputedStyle: () => ({fontFamily: 'sans-serif'}), document: {body: {}}});
  for (const mode of ['project', 'boss']) {
    const agents = Array.from({length: 24}, (_, i) => boss('w' + String(i).padStart(2, '0'), 180 + i % 4 * 6, 400 + i % 3 * 6, {state: 'wait', why: 'failed'})), last = boss('w99', 190, 405, {state: 'wait', why: 'accept'});
    const g2 = new Proxy({measureText: txt => ({width: 6 * txt.length})}, {get: (t, k) => k in t ? t[k] : () => {}, set: () => true});
    const E = {W: {mode, agents: [...agents, last], objs: [...agents, last], fx: [], flights: [], sel: null, maxHero: 2, t: 0}, cam: {up: [0, 1, 0], pitch: .5, project: (x, y) => ({x, y, w: 1, s: 10})}, THEME: makeMix(), phone: true};
    const page = addLabels(E, g2, {cs: {m: {t: 80, b: 100, l: 12, r: 12}}, ui: {labels: true}, icons: () => {}}), marked = () => { page.draw(); return E.placed.some(r => r[4] === 'acceptance'); };
    assert.equal(marked(), false, mode + ': the crowd is too small to take a mark'); E.W.sel = last; assert.equal(marked(), true, mode + ': the tapped agent lost its mark');
  }
});

test('a new agent in Demo flies in without its name', () => {
  const W = demoWorld({maxHero: 3}), a = W.agents.find(x => !x.lead); W.birth(a);
  const f = W.flights.find(x => x.to === a); assert.ok(f?.hero, 'no flight to the new agent'); assert.equal(f.label, 'dispatch · agent');
});
