import test from 'node:test';
import assert from 'node:assert/strict';
import {mkdtemp, rm, realpath} from 'node:fs/promises';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {chromium} from '../node_modules/@playwright/test/index.mjs';
import {PALETTE, NAMED, makeHues, ringsOf, drawFrame} from './frames.mjs';
import {SNAPSHOT_VERSION} from './snapshot.mjs';
import {LiveState} from './live-state.mjs';
import {publish, viewer} from '../../fixtures/ikarus/viewer.mjs';

// Our settings give each of our bots its calendar colour, as the server passes them to the page.
Object.assign(NAMED, {oak: 0, kelp: 1, birch: 2, hazel: 3, arlo: 4, bobbin: 5, emery: 6, beech: 7});
const NAMES = ['Bobbin', 'Emery', 'Beech', 'BIRCH', 'HAZEL', 'OAK', 'KELP', 'Arlo'];
const bots = names => names.map(name => ({id: 'mac:bot:' + name, name}));
const apart = (a, b) => { const d = Math.abs(a - b) % 360; return Math.min(d, 360 - d); };
const blank = () => ({read: () => ({}), write() {}});
const same = (one, other) => [...one].every(([id, colour]) => other.get(id) === colour);
const hueOf = (colours, name) => colours.get('mac:bot:' + name).hue;

test('each bot of the table has its calendar colour, any other bot takes a free spare, and the colours stay the same', () => {
  const hues = makeHues(blank())(bots(NAMES));
  assert.equal(new Set(hues.values()).size, 8);
  // the four table bots keep their slots: OAK grey, KELP 291, BIRCH 231, HAZEL 153
  assert.deepEqual(['OAK', 'KELP', 'BIRCH', 'HAZEL'].map(name => hueOf(hues, name)), [220, 291, 231, 153]);
  // the other four bots have their own calendar colours too, in any case, and a name of the object prototype is no bot of the table
  assert.deepEqual(['Arlo', 'Bobbin', 'Emery', 'Beech'].map(name => hueOf(makeHues(blank())(bots([name.toUpperCase()])), name.toUpperCase())), [355, 50, 195, 22]);
  assert.ok(PALETTE.includes(makeHues(blank())(bots(['constructor', '__proto__', 'toString'])).get('mac:bot:constructor')), 'a name of the object prototype gave no colour');
  // seven bots of the table and four others have eleven different colours, the fourth other bot takes the colour of the bot that is not there
  const mixed = makeHues(blank())(bots([...NAMES.filter(name => name !== 'Beech'), 'Xa', 'Xb', 'Xc', 'Xd'])); assert.equal(new Set(mixed.values()).size, 11);
  assert.ok(hues.get('mac:bot:OAK').sat < .3, 'Graphite is not grey');
  // the same names in another order, and a viewer opened later, give the same colours
  assert.ok(same(hues, makeHues(blank())(bots([...NAMES].reverse()))));
  const again = makeHues(blank()); again(bots(NAMES)); assert.ok(same(hues, again(bots(NAMES))));
  // a name in any case has its colour, and no two colours of the table lie close together
  assert.equal(makeHues(blank())([{id: 'x', name: 'oak'}]).get('x'), hues.get('mac:bot:OAK'));
  const coloured = PALETTE.filter(colour => colour.sat > .5);
  for (let i = 0; i < coloured.length; i++) for (let j = i + 1; j < coloured.length; j++) assert.ok(apart(coloured[i].hue, coloured[j].hue) >= 20, `colours ${coloured[i].hue} and ${coloured[j].hue} are close`);
  // a bot outside the table takes the free spare farthest from the colours in use, never a colour of the table
  // the first spare is the one farthest from the colours of the table, and three bots take the three spares, whatever their names
  const gap = colour => Math.min(...PALETTE.slice(0, 8).map(o => apart(colour.hue, o.hue)));
  for (let i = 0; i < 12; i++) { const name = 'Bot' + 'abcdefghijkl'[i], first = makeHues(blank())(bots([name])).get('mac:bot:' + name);
    assert.equal(gap(first), Math.max(...PALETTE.slice(8).map(gap)), `${name} did not take the spare farthest from the table`);
    const three = [...makeHues(blank())(bots([name, name + '2', name + '3'])).values()].map(colour => PALETTE.indexOf(colour)).sort((a, b) => a - b);
    assert.deepEqual(three, [8, 9, 10], `${name} and two more bots did not take the three spares`); }
  for (const count of [1, 2, 3]) { const given = [...makeHues(blank())(bots(['Xa', 'Xb', 'Xc'].slice(0, count))).values()]; assert.ok(given.every(colour => PALETTE.indexOf(colour) >= 8), 'a bot took a colour of the table');
    for (let i = 0; i < given.length; i++) for (let j = i + 1; j < given.length; j++) assert.ok(apart(given[i].hue, given[j].hue) >= 40, `${count} bots have colours ${given[i].hue} and ${given[j].hue} close together`); }
});

test('a bot that arrives moves only itself, also when its name sorts first, a reload keeps every colour, and a bot that leaves frees its colour', () => {
  const memory = {data: {}, read() { return this.data; }, write(held) { this.data = held; }};
  const hues = makeHues(memory), before = hues(bots(NAMES));
  for (const name of ['Aaron', 'Zed', 'Arlo2']) { const after = hues(bots([...NAMES, name]));
    assert.ok(same(before, after), `${name} moved another bot`); assert.ok(!new Set(before.values()).has(after.get('mac:bot:' + name))); assert.equal(hues(bots(NAMES)).size, 8); }
  // a fresh viewer without memory that sees nine bots at once still gives nine distinct colours
  assert.equal(new Set(makeHues(blank())(bots([...NAMES, 'Aaron'])).values()).size, 9);
  // a reload of the same viewer shows the colours of before, also when a clash made a bot take the next colour
  const open = makeHues(memory), roster = bots([...NAMES, 'Aaron']), shown = open(roster);
  assert.deepEqual([...makeHues(memory)(roster)], [...shown]);
  // a bot that shares the colour of a bot of the table keeps it after a reload, and a slot that does not exist is ignored
  const kept = bots(['Xa', 'Xb', 'Xc']), remembered = {read: () => ({'mac:bot:Xa': 3, 'mac:bot:Xb': 99, 'mac:bot:Xc': -1}), write() {}}, back = makeHues(remembered)(kept);
  assert.equal(back.get('mac:bot:Xa'), PALETTE[3]); assert.ok(PALETTE.includes(back.get('mac:bot:Xb')) && PALETTE.includes(back.get('mac:bot:Xc')));
});

test('eleven bots get eleven colours, and from the twelfth on a colour is shared by the least used first without moving a bot', () => {
  const hues = makeHues(blank()), names = Array.from({length: 13}, (_, i) => 'Bot' + i);
  const eleven = hues(bots(names.slice(0, 11))); assert.equal(new Set(eleven.values()).size, 11);
  const thirteen = hues(bots(names)); assert.ok(same(eleven, thirteen), 'a later bot moved another bot');
  const use = new Map(); for (const colour of thirteen.values()) use.set(colour, (use.get(colour) || 0) + 1);
  assert.ok(thirteen.size === 13 && [...thirteen.values()].every(colour => PALETTE.includes(colour)) && Math.max(...use.values()) === 2 && use.size === 11);
});

// Runs drawFrame on a recording context. `stops` are the colour stops of the glow, `arcs` the circles with their line width, `calls` every call by name.
const record = (extra = {}) => { const out = {stops: [], arcs: [], calls: [], gradient: null}; let width = 0;
  const g = new Proxy({}, {get: (_, name) => (...a) => { out.calls.push(name);
      if (name === 'createRadialGradient') { out.gradient = a; return {addColorStop: (offset, colour) => out.stops.push([offset, colour])}; }
      if (name === 'arc') out.arcs.push({x: a[0], y: a[1], radius: a[2], width, full: a[4] - a[3] === 2 * Math.PI}); },
    set: (_, name, value) => { if (name === 'lineWidth') width = value; if (name === 'strokeStyle') out.stroke = value; return true; }});
  drawFrame(g, {x: 100, y: 100, r: 20, id: 'mac:bot:Fixed', colour: PALETTE[3], t: 3, work: 0, rings: 2, alpha: 1, ...extra}); return out; };
const parse = colour => { const [, h, s, l, a] = /^hsla\((\d+) (\d+)% (\d+)% \/ ([\d.e-]+)\)$/.exec(colour); return {hue: +h, saturation: +s, lightness: +l, alpha: +a}; };
const strength = extra => parse(record(extra).stops[0][1]).alpha;

test('a frame is light: a pale core in the colour of the bot that fades to nothing at 2.15 image radii, with no bolt and no outline', () => {
  const frame = record({colour: PALETTE[3]}), stops = frame.stops.map(([offset, colour]) => ({offset, ...parse(colour)}));
  assert.ok(stops.every(stop => stop.hue === 153), 'a stop leaves the colour of the bot');
  assert.ok(stops[0].lightness >= 80, 'the core is not pale');
  assert.ok(stops.every((stop, i) => !i || stop.alpha < stops[i - 1].alpha) && stops.at(-1).alpha === 0, `alphas ${stops.map(s => s.alpha)} do not fade to nothing`);
  assert.deepEqual(frame.gradient.slice(0, 5), [100, 100, 20 * .4, 100, 100]); assert.equal(frame.gradient[5], 43);
  assert.equal(frame.calls.filter(name => name === 'moveTo' || name === 'lineTo').length, 0);
  assert.equal(frame.calls.filter(name => name === 'fill').length, 1);
  assert.ok(frame.calls.length <= 14, `${frame.calls.length} calls`);
  // Graphite is grey but still a visible light: low saturation, as pale as the others and a core that never fades below .3
  const grey = record({colour: PALETTE[0]}).stops.map(([, colour]) => parse(colour));
  assert.ok(grey.every(stop => stop.saturation <= 15 && stop.hue === 220) && grey[0].lightness >= 80 && grey[0].alpha >= .3, "Graphite is not a pale grey light that stays visible");
});

test('the glow breathes slowly with a phase of its own, and a bot at work glows stronger', () => {
  const series = extra => Array.from({length: 400}, (_, i) => strength({t: i * .05, ...extra}));
  const idle = series({work: 0}), busy = series({work: 1}), mean = list => list.reduce((a, b) => a + b) / list.length;
  assert.ok(Math.max(...idle) / Math.min(...idle) >= 1.25, 'an idle glow does not breathe');
  assert.ok(Math.max(...idle) / Math.min(...idle) <= 2, 'an idle glow flashes');
  assert.ok(Math.max(...busy) < .85, 'the working glow flares too brightly');
  assert.ok(mean(busy) > 1.5 * mean(idle), `work ${mean(busy)} against rest ${mean(idle)}`);
  for (const list of [idle, busy]) for (let i = 1; i < list.length; i++) assert.ok(Math.abs(list[i] - list[i - 1]) <= .02, `the glow jumps by ${Math.abs(list[i] - list[i - 1])} in 50 ms`);
  assert.ok(new Set(['Arlo', 'Bobbin', 'Emery', 'Beech', 'Plain', 'Odd', 'Extra'].map(name => strength({id: 'mac:bot:' + name, t: 0}).toFixed(3))).size >= 5, 'the bots breathe in step');
  // bots of one colour breathe apart, because the phase comes from the id
  assert.notEqual(strength({id: 'mac:bot:One', colour: PALETTE[3], t: 0}), strength({id: 'mac:bot:Two', colour: PALETTE[3], t: 0}));
  // a still frame does not depend on a moving clock
  assert.equal(strength({t: 0, work: .5}), strength({t: 0, work: .5}));
});

test('the rings are thin and pale and sit outside the image, one per role step', () => {
  for (const rings of [0, 1, 2]) { const frame = record({rings}), circles = frame.arcs.slice(1);
    assert.equal(frame.arcs[0].radius, frame.gradient[5], 'the first circle is the glow'); assert.equal(circles.length, rings); assert.equal(frame.calls.filter(name => name === 'stroke').length, rings);
    for (const ring of circles) { assert.ok(ring.full && ring.width <= 1 && ring.radius >= 20 * 1.2 && ring.radius < frame.gradient[5], `a ring of ${ring.radius} px, width ${ring.width}`); const colour = parse(frame.stroke); assert.ok(colour.lightness >= 85 && colour.alpha <= .25 && colour.saturation <= 40, `a ring colour of ${frame.stroke}`); }
    if (rings === 2) assert.ok(circles[1].radius - circles[0].radius >= 20 * .15, 'two rings merge'); }
});

test('a dispatcher has two rings, a bot with a crew one, and a worker that already left is no crew', () => {
  const boss = {dispatcher: false}, other = {dispatcher: false}, worker = {boss, state: 'idle'};
  assert.equal(ringsOf({dispatcher: true}, []), 2);
  assert.equal(ringsOf(boss, [boss, worker]), 1);
  assert.equal(ringsOf(boss, [boss, {...worker, state: 'gone'}]), 0);
  assert.equal(ringsOf(other, [boss, worker]), 0);
});

// A one-pixel PNG stands for the image the Mac makes.
const small = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==', 'base64').toString('base64');

test('in Chromium every bot gets a glow on an additive layer under the labels, a bot at work glows stronger, and reduced motion gives one still frame', {timeout: 240000}, async () => {
  const directory = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-frames-'))), live = new LiveState({host: 'spruce', senders: ['mac'], labels: {mac: 'Mac'}}), config = {host: '', origin: '', colours: {...NAMED}}, now = Date.now();
  const bot = (name, extra) => ({id: 'mac:bot:' + name, host: 'mac', name, tool: 'Codex', role: name === 'Bobbin' ? 'dispatcher' : 'bot', status: 'connected', plot: 'bots', ...extra});
  const server = await viewer(directory, live, config);
  let browser;
  try {
    await publish(directory, {version: SNAPSHOT_VERSION, epoch: 'frames', sequence: 0, aliases: {}, contexts: [], events: [],
      sessions: [bot('Odd', {role: 'worker', icon: small}), bot('Bobbin', {icon: small}), bot('Emery', {icon: small, manager: 'Bobbin', managerHost: 'mac', state: 'working'}), bot('Plain', {tool: 'unknown', manager: 'Emery', managerHost: 'mac'}),
        {id: 'mac:term-1', host: 'mac', name: 'Worker', tool: 'Claude Code', status: 'connected', plot: 'fixture'}],
      host: {id: 'mac', status: 'live', sampledAt: new Date(now).toISOString(), sources: {terminals: true, runs: true, inbox: true}}});
    await new Promise(resolve => setTimeout(resolve, 2)); await server.sync();
    browser = await chromium.launch({headless: true});
    // Each page runs in a fresh browser context, so its colours are those of an empty memory.
    const colours = makeHues(blank())(bots(['Bobbin', 'Emery', 'Plain'])), hues = Object.fromEntries(['Bobbin', 'Emery', 'Plain'].map(name => [name, hueOf(colours, name)]));
    for (const reduced of [false, true]) {
      const page = await browser.newPage({viewport: {width: 390, height: 844}, hasTouch: true, reducedMotion: reduced ? 'reduce' : 'no-preference'}), errors = []; page.setDefaultTimeout(90000);
      page.on('pageerror', error => errors.push(error.message));
      // The page clears its label canvas at the start of each frame, so `last` is the whole of one frame, and the glow layer is drawn within it.
      // drawFrame draws its gradient, then the glow circle, then the rings, so on the glow layer every full circle belongs to the gradient before it, wherever two bots stand. A gradient on another canvas of the page is a stray glow; the detached feather canvas is not on the page.
      await page.addInitScript(() => { const proto = CanvasRenderingContext2D.prototype, fresh = () => ({glows: [], stray: 0, lines: 0, cleared: 0}), glowLayer = canvas => canvas.nextElementSibling?.id === 'ov'; window.__cur = fresh(); window.__last = null; window.__frameSeq = 0; window.__curNow = 0; window.__lastNow = 0;
        const wrap = (name, note) => { const original = proto[name]; proto[name] = function () { note.call(this, arguments); return original.apply(this, arguments); }; };
        wrap('clearRect', function () { if (this.canvas.id === 'ov') { window.__last = window.__cur; window.__lastNow = window.__curNow; window.__cur = fresh(); window.__curNow = window.__ikarus?.now ?? 0; window.__frameSeq++; } else window.__cur.cleared++; });
        wrap('lineTo', function () { if (glowLayer(this.canvas)) window.__cur.lines++; });
        wrap('arc', function (a) { if (glowLayer(this.canvas) && a[4] - a[3] === 2 * Math.PI) window.__cur.glows.at(-1).circles.push({x: a[0], y: a[1], r: a[2]}); });
        const gradient = proto.createRadialGradient; proto.createRadialGradient = function () { const made = gradient.apply(this, arguments); if (!glowLayer(this.canvas)) { if (this.canvas.isConnected) window.__cur.stray++; return made; }
          const entry = {x: arguments[0], y: arguments[1], first: null, circles: []}, add = made.addColorStop.bind(made);
          made.addColorStop = (offset, colour) => { entry.first ??= colour; add(offset, colour); }; window.__cur.glows.push(entry); return made; };
        // Once frozen, the page draws no more frames, so the last frame and the places of the bots belong together.
        const raf = window.requestAnimationFrame.bind(window); window.requestAnimationFrame = callback => raf(time => { if (!window.__frozen) callback(time); }); });
      await page.goto(config.origin + '/');
      await page.waitForFunction(() => window.__ikarus?.W.agents.filter(a => a.bot).length === 3 && window.__last?.glows.length === 3);
      // Software rendering is slow. Clear the 3D layer after boot; the glow and label layers keep drawing normally.
      await page.evaluate(() => { const {R} = window.__ikarus, {gl} = R; R.end = () => { gl.bindFramebuffer(gl.FRAMEBUFFER, null); gl.clear(gl.COLOR_BUFFER_BIT); }; });
      // Before the portraits load, every cloud still has its own projected radius.
      await page.waitForFunction(() => {
        const {agents} = window.__ikarus.W;
        return agents.filter(a => a.bot && a.drawn).length === 2 && agents.find(a => a.name === 'Emery').cloud.w[2] > .95;
      });
      const layer = await page.evaluate(() => { const fx = document.querySelector('#ov').previousElementSibling, ov = document.querySelector('#ov'); return {blend: getComputedStyle(fx).mixBlendMode, events: getComputedStyle(fx).pointerEvents, same: fx.width === ov.width && fx.height === ov.height, tag: fx.tagName}; });
      assert.deepEqual(layer, {blend: 'screen', events: 'none', same: true, tag: 'CANVAS'});
      const capture = async (minAdvance = 0) => {
        const start = await page.evaluate(() => ({seq: window.__frameSeq, now: window.__ikarus.now}));
        await page.waitForFunction(({seq, now, minAdvance, still}) => { if (still) window.__ikarus.markDirty(); return window.__frameSeq >= seq + 2 && window.__last?.glows.length === 3 && (!minAdvance || window.__lastNow - now >= minAdvance); }, {...start, minAdvance, still: reduced});
        return page.evaluate(() => ({...window.__last, shown: window.__ikarus.W.agents.filter(a => a.bot && a.vis > .5 && window.__ikarus.cam.project(a.x, a.y, a.z)).length}));
      };
      // Under reduced motion the clouds stop after frame 90, so a bot that starts or stops work later must still change its glow.
      // Plain has neither a portrait nor a known tool, so icon fitting never moves its frame. The reduced run puts Plain on Bobbin's place for good, and checks that their glows meet.
      let frozenCloud = null;
      if (reduced) {
        const beforeSwap = await page.evaluate(() => { window.__ikarus.frames = 90; return window.__frameSeq; });
        await page.waitForFunction(seq => { window.__ikarus.markDirty(); return window.__frameSeq > seq; }, beforeSwap); // a still page draws only when something changes
        frozenCloud = await page.evaluate(() => { const A = window.__ikarus.W.agents, bobbin = A.find(a => a.name === 'Bobbin'), plain = A.find(a => a.name === 'Plain'), emery = A.find(a => a.name === 'Emery');
          const snap = {emery: emery.cloud.w[2], plain: plain.cloud.w[2]}; emery.live = ''; plain.live = 'working';
          // Emery stands apart, so its picture never pushes the one of Bobbin aside.
          for (const axis of ['x', 'y', 'z']) { Object.defineProperty(plain, axis, {get: () => bobbin[axis], set() {}, configurable: true}); Object.defineProperty(emery, axis, {get: () => bobbin[axis] + (axis === 'z' ? 12 : 0), set() {}, configurable: true}); }
          return snap; });
        await page.waitForFunction(() => { const A = window.__ikarus.W.agents; return A.find(a => a.name === 'Plain').state === 'work' && A.find(a => a.name === 'Emery').state === 'idle'; });
      }
      const first = await capture(0), second = await capture(reduced ? 0 : .4);
      if (reduced) assert.deepEqual(await page.evaluate(() => { const A = window.__ikarus.W.agents; return {emery: A.find(a => a.name === 'Emery').cloud.w[2], plain: A.find(a => a.name === 'Plain').cloud.w[2]}; }), frozenCloud, 'clouds kept stepping after frame 90 under reduced motion');
      await page.waitForFunction(() => window.__cur?.glows.length === 3);
      // A glow belongs to the bot of its colour and lies at that bot's place, and so do its rings, so two bots on one place keep their own glows and rings.
      const places = await page.evaluate(hues => { window.__frozen = true; const E = window.__ikarus; return Object.fromEntries(E.W.agents.filter(a => a.bot).map(a => { const p = a.drawn || E.cam.project(a.x, a.y, a.z),
        glow = window.__cur.glows.find(g => g.first?.startsWith(`hsla(${hues[a.name]} `) && Math.hypot(g.x - p.x, g.y - p.y) < 4);
        return [a.name, {first: glow?.first, x: glow?.x, y: glow?.y, rings: glow ? glow.circles.filter(c => Math.hypot(c.x - p.x, c.y - p.y) < 4).length - 1 : -1, size: glow?.circles[0].r}]; })); }, hues);
      if (reduced) assert.ok(Math.hypot(places.Bobbin.x - places.Plain.x, places.Bobbin.y - places.Plain.y) < 4, `Plain is not drawn on Bobbin: ${JSON.stringify(places)}`);
      // each bot has a glow, also the one without an image, and the glows have one size; two rings for the dispatcher, one for Emery who leads a crew, none for a bot without a crew
      assert.deepEqual(Object.fromEntries(Object.entries(places).map(([name, p]) => [name, [Boolean(p.first), p.rings]])), {Bobbin: [true, 2], Emery: [true, 1], Plain: [true, 0]});
      assert.ok(Math.abs(places.Plain.size - places.Emery.size) < .01 && Math.abs(places.Bobbin.size - places.Emery.size) < .01, `glow sizes ${JSON.stringify(places)}`);
      for (const f of [first, second]) { assert.equal(f.glows.length, 3); assert.equal(f.shown, 3); assert.equal(f.stray, 0, 'a glow is drawn outside the glow layer'); assert.equal(f.lines, 0, 'a bolt or a line is drawn'); assert.equal(f.cleared, 1, 'the glow layer is not cleared once per frame'); }
      // Emery works in the normal run, and Plain does after the swap in the reduced run: the glow has the strength drawFrame gives a bot at work, and not the strength of rest. A still frame shows the same glow twice.
      const alphaOf = colour => Number(/\/ ([\d.e-]+)\)$/.exec(colour)[1]), botNames = ['Bobbin', 'Emery', 'Plain'];
      const byBot = f => Object.fromEntries(botNames.map(name => [name, f.glows.find(g => g.first?.startsWith(`hsla(${hues[name]} `))]));
      const firstByBot = byBot(first), secondByBot = byBot(second);
      for (const name of botNames) assert.ok(firstByBot[name] && secondByBot[name], `missing glow for ${name}`);
      if (reduced) { for (const name of botNames) { assert.equal(firstByBot[name].first.split(' ').slice(0, 3).join(' '), secondByBot[name].first.split(' ').slice(0, 3).join(' ')); assert.ok(Math.abs(alphaOf(firstByBot[name].first) - alphaOf(secondByBot[name].first)) < .05, 'a glow breathes under reduced motion'); }
        const expect = name => page.evaluate(async ({colour, id}) => { const {drawFrame} = await import('/frames.mjs'), read = work => { let first; const g = new Proxy({}, {get: (_, key) => key === 'createRadialGradient' ? () => ({addColorStop: (o, c) => { first ??= c; }}) : () => {}, set: () => true}); drawFrame(g, {x: 0, y: 0, r: 20, id, colour, t: 0, work, rings: 0, alpha: 1}); return first; }; return [read(1), read(0)]; },
          {colour: {hue: Number(/hsla\((\d+)/.exec(places[name].first)[1]), sat: 1}, id: 'mac:bot:' + name});
        const [plain, emery] = [await expect('Plain'), await expect('Emery')];
        // The phase comes from the id, so the two strengths differ by an amount that depends on the bot. The glow must be nearer to its own state, and the two states must differ.
        const near = (name, [work, rest], want) => { const got = alphaOf(places[name].first), [right, wrong] = want === 'work' ? [work, rest] : [rest, work];
          assert.ok(Math.abs(alphaOf(work) - alphaOf(rest)) > .05, `the glows of work and rest are alike for ${name}: ${work} ${rest}`); assert.ok(Math.abs(got - alphaOf(right)) < .02 && Math.abs(got - alphaOf(wrong)) > .05, `${name} glows ${places[name].first}, at work ${work}, at rest ${rest}, should be ${want}`); };
        near('Plain', plain, 'work'); near('Emery', emery, 'rest'); }
      else assert.ok(botNames.some(name => firstByBot[name].first !== secondByBot[name].first), 'the glows do not breathe');
      assert.deepEqual(errors, []); await page.close();
    }
    // A glow reaches 2.15 image radii and ends at nothing, measured on a real canvas.
    const probe = await browser.newPage(); await probe.goto(config.origin + '/');
    const edge = await probe.evaluate(async () => { const {drawFrame} = await import('/frames.mjs'), scale = 8, r = 11, reach = 2.15 * r, c = Math.ceil(reach) + 3, size = 2 * c * scale, canvas = document.createElement('canvas'), g = canvas.getContext('2d', {willReadFrequently: true}); let beyond = 0, rim = 0, inside = 0;
      canvas.width = canvas.height = size;
      for (let i = 0; i < 24; i++) { g.setTransform(1, 0, 0, 1, 0, 0); g.clearRect(0, 0, size, size); g.setTransform(scale, 0, 0, scale, 0, 0); drawFrame(g, {x: c, y: c, r, id: 'probe' + i, colour: {hue: (i * 37) % 360, sat: i % 3 ? 1 : .18}, t: i / 3, work: i % 2, rings: 2, alpha: 1});
        const px = g.getImageData(0, 0, size, size).data; for (let y = 0; y < size; y++) for (let x = 0; x < size; x++) { const d = Math.hypot((x + .5) / scale - c, (y + .5) / scale - c), alpha = px[(y * size + x) * 4 + 3];
          if (d > 1.7 * r && d < 1.8 * r) inside = Math.max(inside, alpha);
          if (d > reach + .5 && alpha > 0) beyond = Math.max(beyond, d); if (d > reach - 1 && d <= reach + .5) rim = Math.max(rim, alpha); } }
      return {beyond, rim, inside}; });
    assert.ok(edge.inside > 0 && edge.inside < 32, `expected a soft glow outside the rings, got alpha ${edge.inside}`);
    assert.equal(edge.beyond, 0, `a glow reaches ${edge.beyond} px`); assert.ok(edge.rim <= 8, `the glow still has an alpha of ${edge.rim} at its edge`);
    // The rim of an image fades out. At the smallest image of 22 px across, the opaque part must stay as wide as the hard circle of 16 px that the fade replaced, and the rim must reach nothing.
    const soft = await probe.evaluate(async () => { const {feather} = await import('/icons.mjs'), solid = document.createElement('canvas'); solid.width = solid.height = 96; const s = solid.getContext('2d'); s.fillStyle = '#fff'; s.fillRect(0, 0, 96, 96);
      const h = feather(solid).getContext('2d', {willReadFrequently: true}), row = h.getImageData(0, 48, 96, 1).data; let opaque = 0; for (let i = 0; i < 48; i++) if (row[(48 + i) * 4 + 3] >= 250) opaque = i + 1; return {opaque: opaque / 48, edge: row[95 * 4 + 3]}; });
    assert.ok(soft.opaque * 22 >= 16, `the opaque part of an image of 22 px is ${(soft.opaque * 22).toFixed(1)} px across`); assert.ok(soft.edge <= 16, `the rim of an image has an alpha of ${soft.edge}`); await probe.close();
    // Draw time of eight bots with two rings each, measured on the real canvas and only reported.
    const page = await browser.newPage(); await page.goto(config.origin + '/');
    const ms = await page.evaluate(async () => { const {drawFrame} = await import('/frames.mjs'), g = document.createElement('canvas').getContext('2d'), start = performance.now();
      for (let i = 0; i < 300; i++) for (let b = 0; b < 8; b++) drawFrame(g, {x: 40 + b * 30, y: 60, r: 14, id: 'probe' + b, colour: {hue: 72 + b * 20, sat: 1}, t: i / 60, work: 1, rings: 2, alpha: 1});
      g.getImageData(0, 0, 1, 1); return (performance.now() - start) / 300; });
    console.log(`frames: ${ms.toFixed(3)} ms per frame for eight bots with two rings each`);
  } finally { await browser?.close(); await server.stop(); await rm(directory, {recursive: true}); }
});
