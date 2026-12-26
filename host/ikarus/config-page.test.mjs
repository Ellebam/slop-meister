import test from 'node:test';
import assert from 'node:assert/strict';
import {chromium} from '../node_modules/@playwright/test/index.mjs';
import {viewer} from '../../fixtures/ikarus/viewer.mjs';
import {LiveState} from './live-state.mjs';
import {standInBoard, startIkarus, question} from './decisions-board.fixture.mjs';

test('the page starts without the bot tables when /api/config never answers', {timeout: 60000}, async () => {
  const live = new LiveState({host: 'viewer', senders: []}), config = {host: '', origin: ''};
  const server = await viewer('/nonexistent/ikarus-fixture', live, config);
  let browser, stalled = 0;
  try {
    browser = await chromium.launch({headless: true});
    const page = await browser.newPage();
    await page.route('**/api/config', () => { stalled++; });
    await page.goto(config.origin + '/');
    await page.waitForFunction(() => window.__ikarus?.frames > 5, null, {timeout: 20000});
    assert.equal(stalled, 1, 'the page asked for /api/config once and got no answer');
  } finally {
    await browser?.close();
    await server.stop();
  }
});

test('a planet reads as its display name everywhere, one without reads as before, and the key stays the key', {timeout: 240000}, async () => {
  const LONG = 'A long name for a small wooden hut', worker = (name, plot) => ({id: 'mac:term-' + name, host: 'mac', name, tool: 'Claude Code', status: 'connected', plot, turn: 'asks'});
  const task = worker('garden-4', 'garden');
  const ikarus = await startIkarus({sessions: [worker('w1', 'garden'), worker('w2', 'hollow'), worker('w3', 'shed'), task],
    aliases: {'mac:run:run_000007': task.id}, contexts: ['garden', 'hollow'].map(name => ({kind: 'project', name, id: 'mac:project:' + name, parent: 'mac', agents: [task.id]}))});
  const board = await standInBoard([question(7, {title: 'First?', plot: 'garden', options: ['Yes']}), question(8, {title: 'Second?', plot: 'hollow', options: ['Yes']})], [ikarus.origin]);
  Object.assign(ikarus.config, {board: board.origin, planets: {garden: 'Ikarus', shed: LONG}, oversees: {Arlo: ['garden', 'shed']}});
  try {
    for (const viewport of [{width: 1440, height: 900}, {width: 390, height: 844}]) {
      const page = await ikarus.open(viewport); page.setDefaultTimeout(20000); const title = () => page.locator('#card-title').innerText();
      // The name of each planet, as the map draws it.
      await page.evaluate(() => { const own = CanvasRenderingContext2D.prototype.fillText; window.drawn = new Set(); CanvasRenderingContext2D.prototype.fillText = function (text, ...at) { window.drawn.add(text); return own.call(this, text, ...at); }; });
      await page.waitForFunction(() => { window.__ikarus.markDirty(); return ['IKARUS', 'HOLLOW', 'A LONG NAME FOR A S…'].every(name => window.drawn.has(name)); });
      const select = (type, name) => page.evaluate(([type, name]) => { const E = window.__ikarus; E.select(E.W.objs.find(o => o.type === type && o.name === name)); }, [type, name]);
      for (const [key, agent, name] of [['garden', 'w1', 'Ikarus'], ['hollow', 'w2', 'hollow'], ['shed', 'w3', LONG]]) {
        await select('project', key); await page.waitForFunction(name => document.querySelector('#card-title').textContent === name, name); assert.equal(await title(), name);
        assert.ok(await page.evaluate(() => { const h = document.querySelector('#card-title'); return h.scrollWidth <= h.clientWidth; }), `${viewport.width}: the card cuts ${name}`);
        assert.equal(await page.evaluate(() => window.__ikarus.uiState.get().card.id), '#p:' + key, 'the saved card names the planet by its key');
        await select('agent', agent); await page.waitForFunction(text => document.querySelector('#card-body .sub')?.textContent.endsWith(text), ' · planet ' + name);
      }
      await select('agent', task.name);
      await page.locator('#card-title', {hasText: 'Ikarus-4'}).waitFor();
      assert.match(await page.innerText('#card-body'), /repositories Ikarus, hollow/);
      await page.locator('#card-body summary').click();
      assert.deepEqual(await page.locator('#card-body details div').allTextContents(), ['garden-4', 'garden', 'hollow']);
      await page.locator('#b-focus').click();
      await page.waitForFunction(() => document.querySelector('#following').textContent.startsWith('Focus · '));
      assert.equal(await page.textContent('#following'), 'Focus · Ikarus-4'); await page.locator('#b-follow').click();
      // Focus names both ends of an action.
      await select('agent', 'w1'); await page.locator('#b-focus').click(); await page.evaluate(() => { const {W} = window.__ikarus; W.launch(W.sel, W.sel.project, 'files', 'step'); });
      await page.waitForFunction(() => document.querySelector('#following').textContent === 'Request · w1 → Ikarus'); await page.locator('#b-follow').click();
      await page.evaluate(() => window.__ikarus.select(null));
      await page.locator('#b-board').click();
      assert.ok((await page.innerText('#board-body')).includes('Ikarus-4'));
      const groups = await page.locator('#board-body .gt').allTextContents(); for (const name of ['Ikarus', 'hollow', LONG]) assert.ok(groups.includes(name), `${name} in ${groups}`);
      await page.locator('#board-close').click();
      // The keyboard says which thing it took.
      const said = await page.evaluate(() => { const all = [], E = window.__ikarus, press = key => document.activeElement.dispatchEvent(new KeyboardEvent('keydown', {key, bubbles: true})); document.querySelector('#ov').focus(); for (let i = 0; i < E.W.objs.length; i++) { press('m'); all.push(document.querySelector('#say').textContent); } press('Enter'); return all; });
      assert.ok(said.some(text => text.startsWith('Ikarus taken.')) && said.some(text => text.startsWith('hollow taken.')), said.join('\n'));
      await page.locator('#g-dz').click(); await page.locator('#dq-title', {hasText: 'First?'}).waitFor();
      assert.equal(await page.locator('#dz .plot .pn').first().innerText(), 'Ikarus');
      const tips = await page.locator('#dz-body .qrow').evaluateAll(rows => rows.map(row => row.title)); for (const text of ['asks · planet Ikarus ·', 'asks · planet hollow ·']) assert.ok(tips.some(tip => tip.includes(text)), `${text} in ${tips}`);
      assert.ok(tips.some(tip => tip.startsWith('Ikarus-4 asks')));
      // Nobody reads the old name of a planet that has a display name.
      const read = await page.evaluate(() => document.body.textContent + [...document.querySelectorAll('[title],[aria-label]')].map(n => n.title + n.ariaLabel).join() + [...window.drawn].join());
      assert.deepEqual(read.match(/.{0,60}\b(garden|shed)\b.{0,30}/gi), null);
      assert.deepEqual(await page.evaluate(() => window.__ikarus.W.projects.map(p => p.name).sort()), ['fixture', 'garden', 'hollow', 'shed']);
      assert.deepEqual(ikarus.errors, []);
    }
  } finally { await ikarus.stop(); await board.stop(); }
});

test('a saved boss tree opens as Commander and keeps the full button row', {timeout: 90000}, async () => {
  const ikarus = await startIkarus();
  try {
    for (const viewport of [{width: 390, height: 844}, {width: 1440, height: 900}]) {
      const page = await ikarus.open(viewport);
      await page.evaluate(() => localStorage.setItem('ikarus-ui-state', JSON.stringify({view: {mode: 'boss'}})));
      await page.reload();
      await page.waitForFunction(() => window.__ikarus?.W.mode === 'boss' && window.__ikarus.frames > 2);
      const buttons = page.getByRole('group', {name: 'Group by'}).getByRole('button');
      assert.deepEqual(await buttons.allTextContents(), ['Planet', 'Machine', 'Commander']);
      assert.equal(await buttons.last().getAttribute('aria-pressed'), 'true');
      assert.ok(await buttons.evaluateAll(list => list.every(b => {
        const range = document.createRange(); range.selectNodeContents(b);
        return b.offsetTop === list[0].offsetTop && b.scrollWidth <= b.clientWidth && range.getClientRects().length === 1;
      })));
    }
  } finally { await ikarus.stop(); }
});

test('late planet names refresh open cards and Commander headings', {timeout: 90000}, async () => {
  const agent = {host: 'mac', tool: 'Codex', status: 'connected', turn: 'open'};
  const ikarus = await startIkarus({sessions: [
    {...agent, id: 'mac:term-lead', name: 'atlas-lead', plot: 'atlas', role: 'manager'},
    {...agent, id: 'mac:term-task', name: 'task', plot: 'shed', manager: 'atlas-lead', managerHost: 'mac'},
  ]});
  try {
    const page = await ikarus.open();
    await page.locator('[data-mode="boss"]').click();
    await page.locator('#b-board').click();
    await page.locator('#board-body .gt', {hasText: 'atlas-lead and team'}).waitFor();
    const seen = [];
    for (const [type, name] of [['project', 'Sky'], ['machine', 'Orbit'], ['agent', 'Cloud']]) {
      await page.evaluate(type => {
        const E = window.__ikarus, task = E.W.agents.find(a => a.name === 'task');
        E.select(type === 'project' ? task.boss.project : type === 'machine' ? task.machine : task);
      }, type);
      await page.locator('#card-body', {hasText: '-lead'}).waitFor();
      // Apply the late configuration to the versioned module the page actually loaded.
      await page.evaluate(async name => {
        const {PLANETS} = await import(new URL('sim.mjs', document.querySelector('script[type=module]').src));
        PLANETS.atlas = name; window.__ikarus.markDirty();
      }, name);
      await page.locator('#board-body .row', {hasText: name + '-lead'}).waitFor();
      seen.push((await page.innerText('#card-body')).match(/\w+-lead/)?.[0], await page.textContent('#board-body .gt'));
    }
    assert.deepEqual(seen, ['Sky-lead', 'Sky-lead and team', 'Orbit-lead', 'Orbit-lead and team', 'Cloud-lead', 'Cloud-lead and team']);
  } finally { await ikarus.stop(); }
});
