// The Machine view on the real page: the button, the saved word, the names, the list and one, two and five computers on a phone. The calculation is in machine-view.test.mjs.
import test, {after, before} from 'node:test';
import assert from 'node:assert/strict';
import {cameraStill, clearSoftware3d, launchBrowser, startIkarus, tapped} from './decisions-board.fixture.mjs';
import {waitDrawn} from './mobile-labels.fixture.mjs';
import {createServer} from './server.mjs';

let browser; before(async () => { browser = await launchBrowser(); }); after(() => browser.close());

// All data is invented. Mac has most agents, Oak has none and Birch gives no answer.
const PLOTS = ['atlas', 'harbor', 'lumen', 'quill'], TOOLS = ['Claude Code', 'Codex', 'Antigravity'], up = at => ({state: 'up', sampledAt: new Date(at).toISOString()});
const workers = (host, count) => Array.from({length: count}, (_, i) => ({id: `${host}:term-${i}`, host, name: `${host}-task-${i}`, tool: TOOLS[i % 3], status: 'connected', plot: PLOTS[i % 4], turn: i === 5 ? 'approval' : 'open'}));
const COMPUTERS = [['mac', 'Mac', 40, 52], ['spruce', 'Spruce', 23, 61], ['oak', 'Oak', 7, 34], ['elm', 'Elm', 57, 43], ['birch', 'Birch']];
const withComputers = (count, change = p => p) => (value, config, icon) => createServer(() => { const state = value(), now = Date.parse(state.sampledAt); return {...state, hosts: state.hosts.slice(0, count).sort((a, b) => a.id < b.id ? -1 : 1).filter(h => count > 1 || h.id === 'mac'), platform: change({
  computers: COMPUTERS.slice(0, count).map(([id, label, cpu, memory]) => cpu ? {id, label, ...up(now - 5000), cpu, memory} : {id, label, state: 'unknown', sampledAt: null, cpu: null, memory: null}),
  services: [], ci: {computer: 'mac', ...up(now - 5000), jobs: [{id: '1', state: 'running'}, {id: '2', state: 'passed'}]}, events: []})}; }, config, icon);
const start = count => startIkarus({host: 'mac', sessions: workers('mac', count > 1 ? 22 : 34), extraHosts: count > 1 ? [{host: 'spruce', sessions: workers('spruce', 13)}] : [], browser, create: withComputers(count)});
// The view rests when the camera does and every agent at a computer is on its round. On its way an agent can cross the round, so three pictures in a row must show it. A slow page trails the moving place of an agent for ever, so only the distance to the computer counts.
const rest = async page => { await page.evaluate(() => { window.resting = {picture: window.__ikarus.frames, seen: 0}; });
  await waitDrawn(page, () => { const {W, cs, frames} = window.__ikarus, r = window.resting; if (r.picture === frames) return false; if (r.picture !== frames - 1) r.seen = 0; r.picture = frames;
    r.seen = cs.rest && W.objs.every(o => !o.route && Math.abs(o.vis - o.tvis) < .04) && W.agents.every(a => a.anchor !== a.machine || Math.abs(Math.hypot(a.x - a.machine.x, a.z - a.machine.z) - a.orad) < .25) ? r.seen + 1 : 0; return r.seen >= 3; }, null, {end: 60000}); };
const saved = (context, mode) => context.addInitScript(mode => { if (!localStorage.getItem('ikarus-ui-state')) localStorage.setItem('ikarus-ui-state', JSON.stringify({view: {mode, auto: true, labels: true}})); }, mode);
// All words and marks of one picture with their boxes, and what they cover. The saved box of a mark has 3 pixels of air on each side. The page draws the names again after 60 ms at the latest, so the picture waits longer than that.
const picture = page => page.evaluate(async () => { const E = window.__ikarus, {W, cam} = E, texts = [], fill = CanvasRenderingContext2D.prototype.fillText; CanvasRenderingContext2D.prototype.fillText = function (text, ...at) { texts.push(text); return fill.call(this, text, ...at); };
  E.markDirty(); for (let n = E.drawnFrames, from = performance.now(); E.drawnFrames < n + 3 || performance.now() - from < 150;) await new Promise(requestAnimationFrame); CanvasRenderingContext2D.prototype.fillText = fill;
  const boxes = E.placed.filter(r => r[4]).map(r => { const air = ['approval', 'question'].includes(r[4]) ? 3 : 0; return {text: r[4], l: r[0] + air, t: r[1] + air, r: r[0] + r[2] - air, b: r[1] + r[3] - air}; }), covers = [], agents = W.agents.map(a => { const p = a.drawn || cam.project(a.x, a.y, a.z); return {a, x: p.x, y: p.y, rad: a.r * cam.project(a.x, a.y, a.z).s}; });
  for (const q of boxes) { for (const {a, x, y, rad} of agents) if (Math.hypot(Math.max(q.l - x, 0, x - q.r), Math.max(q.t - y, 0, y - q.b)) < rad * .95) covers.push(`${q.text} covers ${a.name}`);
    for (const o of boxes) if (o !== q && q.l < o.r && o.l < q.r && q.t < o.b && o.t < q.b) covers.push(`${q.text} covers ${o.text}`); }
  const blocks = W.machines.map(m => { const p = cam.project(m.x, m.y, m.z), far = cam.project(m.x, m.y, m.z - m.span), low = cam.project(m.x, m.y, m.z + m.span); return {id: m.id, size: m.r * p.s, vis: m.vis, l: p.x - m.span * p.s, r: p.x + m.span * p.s, t: far.y, b: low.y}; });
  return {texts, covers, blocks, names: boxes.map(b => b.text), w: cam.w, h: cam.h, top: E.cs.m.t, bottom: cam.h - E.cs.m.b}; });

for (const count of [1, 2, 5]) test(`${count === 1 ? 'one computer' : count + ' computers'} with more than thirty agents on a phone and on a wide screen: large, apart, with their data, and no name or mark covers an agent`, {timeout: 150000}, async () => {
  const ikarus = await start(count);
  // The third window has a font with wide letters, as some computers have, and the fourth is a small phone.
  try { await Promise.all([[390, 844], [1440, 900], [390, 844, 'monospace'], [360, 740]].map(async ([width, height, font]) => {
    const context = await browser.newContext({viewport: {width, height}}), page = await context.newPage(), errors = [], at = `${count} at ${width}${font ? ' in ' + font : ''}`; page.setDefaultTimeout(60000); page.on('pageerror', error => errors.push(error.message)); await saved(context, 'machine');
    if (font) await context.addInitScript(font => addEventListener('DOMContentLoaded', () => { document.body.style.fontFamily = font; }), font);
    await page.goto(ikarus.origin + '/'); await clearSoftware3d(page); await page.waitForFunction(n => window.__ikarus.W.machines.length === n && window.__ikarus.W.agents.length > 30, count); await rest(page);
    assert.equal(await page.evaluate(() => window.__ikarus.W.mode), 'machine', at); assert.equal(await page.locator('#controls button[data-mode="machine"]').getAttribute('aria-pressed'), 'true', at);
    // Six moments of one round. The agents move, so the names must find a new free place each time.
    for (let n = 0; n < 6; n++) { await page.evaluate(() => { const {W} = window.__ikarus; W.epoch += 13; W.place(3.6); for (const a of W.agents) { a.x = a.tx; a.y = a.ty; a.z = a.tz; } }); const seen = await picture(page);
      assert.deepEqual(seen.covers, [], `${at}, moment ${n}`); assert.ok(seen.names.includes('approval'), `${at}: the mark is missing`); if (width > 360) for (const name of ['Fleet heart', 'You', 'Vault']) assert.ok(seen.names.includes(name), `${at}: ${name} has no name`);
      for (const [id, label, cpu, memory] of COMPUTERS.slice(0, count)) { const m = seen.blocks.find(b => b.id === id); assert.ok(seen.names.includes(label), `${at}: ${label} has no name`); assert.ok(m.vis > .95 && m.size > 12 * Math.min(1, width / 390), `${at}: ${label} is small, ${m.size}`);
        if (cpu) assert.ok(seen.texts.includes(`up · CPU ${cpu} % · memory ${memory} %`), `${at}: ${label} shows no load`); else assert.ok(seen.texts.includes('unknown'), `${at}: ${label} does not say that it gives no answer`);
        assert.ok(m.l > -2 && m.r < seen.w + 2 && m.t > seen.top - 2 && m.b < seen.bottom, `${at}: ${label} leaves the window`); for (const o of seen.blocks) if (o !== m) assert.ok(m.r <= o.l + 1 || o.r <= m.l + 1 || m.b <= o.t + 1 || o.b <= m.t + 1, `${at}: ${label} covers ${o.id}`); }
      assert.ok(!seen.texts.some(t => /-task-/.test(t)), `${at}: an agent has its name on the map`); if (width > 1000) for (const plot of PLOTS) assert.equal(seen.names.filter(t => t === plot).length, Math.min(count, 2), `${at}: ${plot} stands once at each computer that has it`); }
    await page.locator('#b-labels').click(); const bare = await picture(page); assert.ok(!bare.names.some(t => PLOTS.includes(t)), `${at}: Labels leaves a planet name`); assert.deepEqual(bare.covers, [], at);
    assert.deepEqual(errors, []); await context.close(); }));
    assert.deepEqual(ikarus.errors, []);
  } finally { await ikarus.stop(); }
});

// Counts the bars over the agents in one picture. Only they have this width on a computer screen.
const bars = page => page.evaluate(async () => { const E = window.__ikarus, seg = E.seg; let n = 0; E.seg = (...at) => { if (at[6] === -3) n++; return seg(...at); }; E.markDirty(); for (const f = E.drawnFrames; E.drawnFrames < f + 2;) await new Promise(requestAnimationFrame); E.seg = seg; return n; });

test('the button Machine groups the map and the list by computer, the choice stays after a reload, and Demo knows it too', {timeout: 150000}, async () => {
  const ikarus = await start(5), context = await browser.newContext({viewport: {width: 1440, height: 900}}), page = await context.newPage(), errors = []; page.setDefaultTimeout(60000); page.on('pageerror', error => errors.push(error.message));
  try {
    await page.goto(ikarus.origin + '/'); await clearSoftware3d(page); await page.waitForFunction(() => window.__ikarus.W.agents.length > 30 && window.__ikarus.W.machines.length === 5);
    assert.deepEqual(await page.locator('#controls button[data-mode]').allTextContents(), ['Planet', 'Machine', 'Commander']); assert.equal(await page.evaluate(() => window.__ikarus.W.mode), 'project');
    const click = async mode => { await page.locator(`#controls button[data-mode="${mode}"]`).click(); await page.waitForFunction(m => window.__ikarus.W.mode === m, mode); };
    assert.ok(await bars(page) > 0, 'Planet keeps the empty bars'); await click('machine'); await rest(page); assert.equal(await bars(page), 0, 'an agent without a tracked task has a bar in Machine'); assert.ok(await page.evaluate(() => window.__ikarus.W.agents.every(a => a.anchor === a.machine) && window.__ikarus.W.projects.every(p => p.vis < .05)));
    // The view changes again while the agents still move, and everything arrives.
    await click('project'); await page.waitForTimeout(250); await click('machine'); await page.waitForTimeout(250); await click('boss'); await click('machine'); await rest(page);
    assert.ok(await page.evaluate(() => { const {W} = window.__ikarus; return W.agents.every(a => Math.abs(Math.hypot(a.x - a.machine.x, a.z - a.machine.z) - a.orad) < .5) && W.machines.every(m => Math.abs(m.r - m.tr) < 1e-6); }), 'an agent or a computer did not arrive');
    await page.locator('#b-board').click(); await page.locator('#board').waitFor(); const list = (await page.locator('#board').innerText()).split('\n').map(t => t.trim()), heads = list.map(t => t.toLowerCase()); assert.ok(heads.some(t => t.includes('by machine')), list.slice(0, 6).join('|'));
    const rows = COMPUTERS.map(([, label]) => heads.indexOf(label.toLowerCase())); assert.ok(rows[0] >= 0 && rows[1] > rows[0], 'Mac and Spruce head their groups in ' + list.slice(0, 12).join('|')); assert.ok(list.slice(rows[0], rows[1]).some(t => /^mac-task-0\s*atlas$/.test(t)), 'no row says the planet of its agent: ' + list.slice(rows[0], rows[0] + 9).join('|')); assert.ok(!list.slice(rows[0], rows[1]).some(t => t.startsWith('spruce-task')), 'an agent of Spruce stands under Mac');
    await page.locator('#board-close').click(); await page.reload(); await clearSoftware3d(page); await page.waitForFunction(() => window.__ikarus.W.agents.length > 30); assert.equal(await page.evaluate(() => window.__ikarus.W.mode), 'machine', 'the choice is lost after a reload');
    // A tap on a computer shows its whole round beside the card.
    await cameraStill(page); const p = await page.evaluate(() => { const {W, cam} = window.__ikarus, m = W.machines[0]; return cam.project(m.x, m.y, m.z); }); await tapped(page, () => page.mouse.click(p.x, p.y)); await page.locator('#card').waitFor(); await cameraStill(page); assert.match(await page.locator('#card').innerText(), /Mac[\s\S]*CPU\s+40\s*%/);
    assert.ok(await page.evaluate(() => { const {W, cam} = window.__ikarus; return W.agents.filter(a => a.machine === W.sel).every(a => { const p = cam.project(a.x, a.y, a.z); return p && p.x > 0 && p.x < cam.w && p.y > 0 && p.y < cam.h; }); }), 'an agent of the tapped computer is out of the window');
    await page.goto(ikarus.origin + '/?demo'); await clearSoftware3d(page); await rest(page); assert.ok(await page.evaluate(() => window.__ikarus.W.mode === 'machine' && window.__ikarus.W.agents.length > 0 && window.__ikarus.W.agents.every(a => a.anchor === a.machine)), 'Demo'); assert.ok(await bars(page) > 0, 'an agent with a tracked task keeps its bar in Machine');
    assert.deepEqual(errors, []);
  } finally { await context.close(); await ikarus.stop(); }
});

test('with reduced motion the view changes at once, and the agents stand still in their rounds', {timeout: 90000}, async () => {
  const ikarus = await start(2), page = await ikarus.open({width: 390, height: 844});
  try {
    const at = mode => page.evaluate(async mode => { const E = window.__ikarus, {W} = E; document.querySelector(`#controls button[data-mode="${mode}"]`).click(); for (const n = E.frames; E.frames < n + 2;) await new Promise(requestAnimationFrame); return {mode: W.mode, away: W.objs.filter(o => o.tvis && (o.route || Math.hypot(o.x - o.tx, o.z - o.tz) > .01)).length, spots: W.agents.map(a => [a.x, a.z])}; }, mode);
    for (const mode of ['machine', 'boss', 'machine', 'project', 'machine']) { const {away, mode: now} = await at(mode); assert.deepEqual([now, away], [mode, 0]); }
    const first = (await at('machine')).spots; await page.evaluate(() => { window.__ikarus.W.epoch += 60; }); assert.deepEqual((await at('machine')).spots, first); assert.deepEqual(ikarus.errors, []);
  } finally { await ikarus.stop(); }
});

for (const turn of ['approval', 'open']) test(`${turn === 'open' ? 'in a calm round' : 'in a round where all wait'} no mark covers an agent, a planet in the inner lane has a line to its name, and a computer without numbers still shows its CI jobs`, {timeout: 120000}, async () => {
  // 36 agents on one computer. One more, alone on its planet between the two others, stands in an inner lane.
  const crew = [...workers('mac', 36).map((a, i) => ({...a, plot: i < 14 ? 'harbor' : 'tundra', turn})), {...workers('mac', 1)[0], id: 'mac:term-solo', plot: 'solo'}], silent = p => ({...p, computers: p.computers.map(c => ({...c, state: 'unknown', sampledAt: null, cpu: null, memory: null}))});
  const ikarus = await startIkarus({host: 'mac', sessions: crew, browser, create: withComputers(1, silent)});
  try { for (const [width, height] of [[390, 844], [1440, 900]]) { const context = await browser.newContext({viewport: {width, height}}), page = await context.newPage(), at = `at ${width}`; page.setDefaultTimeout(60000); await saved(context, 'machine');
    await page.goto(ikarus.origin + '/'); await clearSoftware3d(page); await page.waitForFunction(() => window.__ikarus.W.agents.length > 36); await rest(page);
    const solo = await page.evaluate(() => { const {W} = window.__ikarus, a = W.agents.find(a => a.project.name === 'solo'); return a.orad < Math.max(...W.agents.map(a => a.orad)); }); assert.ok(solo, 'the planet of one agent stands in the inner lane');
    await page.evaluate(() => { const from = CanvasRenderingContext2D.prototype.moveTo, to = CanvasRenderingContext2D.prototype.lineTo; let start; window.__lines = []; CanvasRenderingContext2D.prototype.moveTo = function (x, y) { start = [x, y]; return from.call(this, x, y); }; CanvasRenderingContext2D.prototype.lineTo = function (x, y) { if (window.__lines.length < 5000) window.__lines.push([...start, x, y]); return to.call(this, x, y); }; });
    let named = 0; for (let n = 0; n < 6; n++) { await page.evaluate(() => { const {W} = window.__ikarus; W.epoch += 13; W.place(3.6); for (const a of W.agents) { a.x = a.tx; a.y = a.ty; a.z = a.tz; } window.__lines.length = 0; }); const seen = await picture(page);
      assert.deepEqual(seen.covers, [], `${at}, moment ${n}`); if (turn === 'approval') assert.ok(seen.names.filter(t => t === 'approval').length > 5, `${at}: only ${seen.names.filter(t => t === 'approval').length} marks`);
      assert.ok(seen.texts.includes('unknown'), at); if (width > 1000) assert.ok(seen.texts.includes('own CI'), `${at}: the CI jobs are missing`);
      if (seen.names.includes('solo')) { named++; assert.ok(await page.evaluate(() => { const {W, cam} = window.__ikarus, a = W.agents.find(a => a.project.name === 'solo'), p = cam.project(a.x, a.y, a.z); return window.__lines.some(([x, y]) => Math.hypot(x - p.x, y - p.y) < 3 * a.r * p.s); }), `${at}: no line leads from the agent to the name of its planet`); } }
    if (turn === 'open' && width > 1000) assert.ok(named > 0, 'the planet in the inner lane never has a name'); await context.close(); }
  } finally { await ikarus.stop(); }
});

test('a reload with Auto off shows all computers, and a turned phone keeps every agent in its round at once', {timeout: 120000}, async () => {
  const ikarus = await start(5), context = await browser.newContext({viewport: {width: 390, height: 844}, reducedMotion: 'reduce'}), page = await context.newPage(); page.setDefaultTimeout(60000);
  try {
    await context.addInitScript(() => { if (!localStorage.getItem('ikarus-ui-state')) localStorage.setItem('ikarus-ui-state', JSON.stringify({view: {mode: 'machine', auto: false, labels: true}})); });
    for (const time of ['first', 'second']) { await page.goto(ikarus.origin + '/'); await clearSoftware3d(page); await page.waitForFunction(() => window.__ikarus.W.machines.length === 5 && window.__ikarus.W.agents.length > 30); await cameraStill(page); const seen = await picture(page);
      for (const m of seen.blocks) assert.ok(m.l > -2 && m.r < seen.w + 2 && m.t > seen.top - 2 && m.b < seen.bottom, `${time} load: ${m.id} is out of the window`); }
    await page.evaluate(() => { const E = window.__ikarus, {W} = E; window.__away = []; let wide = innerWidth; const look = () => { if (innerWidth !== wide && W.shape.wide > .5) window.__away.push(Math.max(...W.agents.map(a => Math.abs(Math.hypot(a.x - a.machine.x, a.z - a.machine.z) - a.orad)))); requestAnimationFrame(look); }; requestAnimationFrame(look); });
    await page.setViewportSize({width: 844, height: 390}); await page.waitForFunction(() => window.__away.length > 3); assert.ok(Math.max(...await page.evaluate(() => window.__away)) < .01, 'an agent leaves its round: ' + (await page.evaluate(() => window.__away.slice(0, 3))).join());
  } finally { await context.close(); await ikarus.stop(); }
});

test('Replay shows an action at the place where the agent works in the view of now', {timeout: 90000}, async () => {
  const ikarus = await start(2), page = await ikarus.open({width: 1440, height: 900});
  try {
    const click = mode => page.locator(`#controls button[data-mode="${mode}"]`).click(), replayed = async () => { await page.locator('#b-replay').click(); const seen = await page.evaluate(() => { const E = window.__ikarus, [f] = E.historyView.flights; return f && [f.from.name, f.to.type, f.to === (E.W.mode === 'machine' ? f.from.machine : f.from.project)]; }); await page.locator('#b-replay').click(); return seen; };
    for (const [ran, shown, type] of [['project', 'machine', 'machine'], ['machine', 'project', 'project'], ['machine', 'machine', 'machine']]) { await click(ran); await rest(page);
      await page.evaluate(async () => { const E = window.__ikarus, {W} = E, a = W.agents.find(a => a.name === 'mac-task-0'); W.launch(a, W.local(a), 'files', 'read · notes', {noReturn: true}); for (const n = E.frames; E.frames < n + 3;) await new Promise(requestAnimationFrame); }); await click(shown); await rest(page);
      await page.waitForFunction(() => !window.__ikarus.W.flights.length); assert.deepEqual(await replayed(), ['mac-task-0', type, true], `${ran} to ${shown}`); }
    assert.deepEqual(ikarus.errors, []);
  } finally { await ikarus.stop(); }
});
