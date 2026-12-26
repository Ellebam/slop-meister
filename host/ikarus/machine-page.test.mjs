// The Machine view on the real page: the button, the saved word, the names, the list and one, two and five computers on a phone. The calculation is in machine-view.test.mjs.
import test, {after, before} from 'node:test';
import assert from 'node:assert/strict';
import {cameraStill, clearSoftware3d, launchBrowser, startIkarus, tapped} from './decisions-board.fixture.mjs';
import {createServer} from './server.mjs';

let browser; before(async () => { browser = await launchBrowser(); }); after(() => browser.close());

// All data is invented. Mac has most agents, Oak has none and Birch gives no answer.
const PLOTS = ['atlas', 'harbor', 'lumen', 'quill'], TOOLS = ['Claude Code', 'Codex', 'Antigravity'], up = at => ({state: 'up', sampledAt: new Date(at).toISOString()});
const workers = (host, count) => Array.from({length: count}, (_, i) => ({id: `${host}:term-${i}`, host, name: `${host}-task-${i}`, tool: TOOLS[i % 3], status: 'connected', plot: PLOTS[i % 4], turn: i === 5 ? 'approval' : 'open'}));
const COMPUTERS = [['mac', 'Mac', 40, 52], ['spruce', 'Spruce', 23, 61], ['oak', 'Oak', 7, 34], ['elm', 'Elm', 57, 43], ['birch', 'Birch']];
const withComputers = count => (value, config, icon) => createServer(() => { const state = value(), now = Date.parse(state.sampledAt); return {...state, hosts: state.hosts.slice(0, count).sort((a, b) => a.id < b.id ? -1 : 1).filter(h => count > 1 || h.id === 'mac'), platform: {
  computers: COMPUTERS.slice(0, count).map(([id, label, cpu, memory]) => cpu ? {id, label, ...up(now - 5000), cpu, memory} : {id, label, state: 'unknown', sampledAt: null, cpu: null, memory: null}),
  services: [], ci: {computer: 'mac', ...up(now - 5000), jobs: [{id: '1', state: 'running'}, {id: '2', state: 'passed'}]}, events: []}}; }, config, icon);
const start = count => startIkarus({host: 'mac', sessions: workers('mac', count > 1 ? 22 : 34), extraHosts: count > 1 ? [{host: 'spruce', sessions: workers('spruce', 13)}] : [], browser, create: withComputers(count)});
const rest = page => page.waitForFunction(() => window.__ikarus.W.objs.every(o => !o.route) && window.__ikarus.cs.rest);
const saved = (context, mode) => context.addInitScript(mode => { if (!localStorage.getItem('ikarus-ui-state')) localStorage.setItem('ikarus-ui-state', JSON.stringify({view: {mode, auto: true, labels: true}})); }, mode);
// All words and marks of one picture with their boxes, and what they cover. A mark may stand at its own agent, and its saved box has 3 pixels of air on each side. The page draws the names again after 60 ms at the latest, so the picture waits longer than that.
const picture = page => page.evaluate(async () => { const E = window.__ikarus, {W, cam} = E, texts = [], fill = CanvasRenderingContext2D.prototype.fillText; CanvasRenderingContext2D.prototype.fillText = function (text, ...at) { texts.push(text); return fill.call(this, text, ...at); };
  E.markDirty(); for (let n = E.drawnFrames, from = performance.now(); E.drawnFrames < n + 3 || performance.now() - from < 150;) await new Promise(requestAnimationFrame); CanvasRenderingContext2D.prototype.fillText = fill;
  const boxes = E.placed.filter(r => r[4]).map(r => { const air = ['approval', 'question'].includes(r[4]) ? 3 : 0; return {text: r[4], l: r[0] + air, t: r[1] + air, r: r[0] + r[2] - air, b: r[1] + r[3] - air}; }), covers = [], agents = W.agents.map(a => { const p = a.drawn || cam.project(a.x, a.y, a.z); return {a, x: p.x, y: p.y, rad: a.r * cam.project(a.x, a.y, a.z).s}; });
  for (const q of boxes) { for (const {a, x, y, rad} of agents) if (!(['approval', 'question'].includes(q.text) && a.state === 'wait') && Math.hypot(Math.max(q.l - x, 0, x - q.r), Math.max(q.t - y, 0, y - q.b)) < rad * .95) covers.push(`${q.text} covers ${a.name}`);
    for (const o of boxes) if (o !== q && q.l < o.r && o.l < q.r && q.t < o.b && o.t < q.b) covers.push(`${q.text} covers ${o.text}`); }
  const blocks = W.machines.map(m => { const p = cam.project(m.x, m.y, m.z), far = cam.project(m.x, m.y, m.z - m.span), low = cam.project(m.x, m.y, m.z + m.span); return {id: m.id, size: m.r * p.s, vis: m.vis, l: p.x - m.span * p.s, r: p.x + m.span * p.s, t: far.y, b: low.y}; });
  return {texts, covers, blocks, names: boxes.map(b => b.text), w: cam.w, h: cam.h, top: E.cs.m.t, bottom: cam.h - E.cs.m.b}; });

for (const count of [1, 2, 5]) test(`${count === 1 ? 'one computer' : count + ' computers'} with more than thirty agents on a phone and on a wide screen: large, apart, with their data, and no name or mark covers an agent`, {timeout: 150000}, async () => {
  const ikarus = await start(count);
  try { await Promise.all([[390, 844], [1440, 900]].map(async ([width, height]) => {
    const context = await browser.newContext({viewport: {width, height}}), page = await context.newPage(), errors = [], at = `${count} at ${width}`; page.setDefaultTimeout(60000); page.on('pageerror', error => errors.push(error.message)); await saved(context, 'machine');
    await page.goto(ikarus.origin + '/'); await clearSoftware3d(page); await page.waitForFunction(n => window.__ikarus.W.machines.length === n && window.__ikarus.W.agents.length > 30, count); await rest(page);
    assert.equal(await page.evaluate(() => window.__ikarus.W.mode), 'machine', at); assert.equal(await page.locator('#controls button[data-mode="machine"]').getAttribute('aria-pressed'), 'true', at);
    // Six moments of one round. The agents move, so the names must find a new free place each time.
    for (let n = 0; n < 6; n++) { await page.evaluate(() => { const {W} = window.__ikarus; W.epoch += 13; W.place(3.6); for (const a of W.agents) { a.x = a.tx; a.y = a.ty; a.z = a.tz; } }); const seen = await picture(page);
      assert.deepEqual(seen.covers, [], `${at}, moment ${n}`); assert.ok(seen.names.includes('approval'), `${at}: the mark is missing`);
      for (const [id, label, cpu, memory] of COMPUTERS.slice(0, count)) { const m = seen.blocks.find(b => b.id === id); assert.ok(seen.names.includes(label), `${at}: ${label} has no name`); assert.ok(m.vis > .95 && m.size > 12, `${at}: ${label} is small, ${m.size}`);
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
    assert.deepEqual(await page.locator('#controls button[data-mode]').allTextContents(), ['Planet', 'Machine', 'Boss']); assert.equal(await page.evaluate(() => window.__ikarus.W.mode), 'project');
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
