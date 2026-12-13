import test from 'node:test';
import assert from 'node:assert/strict';
import {mkdtemp, rm, realpath} from 'node:fs/promises';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {chromium} from '../node_modules/@playwright/test/index.mjs';
import {createServer} from './server.mjs';
import {LiveState} from './live-state.mjs';
import {publishSnapshot, SNAPSHOT_VERSION} from './snapshot.mjs';

// Fourteen workers in two plots make an Agents panel that scrolls on a phone. Two of them need the operator and three work.
const NEEDS = {w00: 'approval', w01: 'question'}, WORKING = ['w05', 'w06', 'w07'];

test('the phone Agents panel keeps its place after a card closes, has three fixed heights with text of at least 14 px, and sorts its rows by need', {timeout: 480000}, async () => {
  const directory = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-board-'))), live = new LiveState({host: 'spruce', senders: ['mac'], labels: {mac: 'Mac'}}), config = {host: '', origin: ''}, now = Date.now();
  const names = Array.from({length: 14}, (_, i) => 'w' + String(i).padStart(2, '0'));
  const session = (name, i) => ({id: 'mac:term-' + name, host: 'mac', name, tool: 'Claude Code', status: 'connected', plot: i < 8 ? 'alpha' : 'beta',
    turn: NEEDS[name] ? (NEEDS[name] === 'approval' ? 'approval' : 'asks') : WORKING.includes(name) ? 'open' : 'quiet'});
  const server = createServer(() => live.value(), config, id => live.icon(id));
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  config.host = `127.0.0.1:${server.address().port}`; config.origin = `http://${config.host}`;
  let browser;
  try {
    await publishSnapshot(directory, {version: SNAPSHOT_VERSION, epoch: 'board', sequence: 0, aliases: {}, contexts: [], events: [], sessions: names.map(session),
      host: {id: 'mac', status: 'live', sampledAt: new Date(now).toISOString(), sources: {terminals: true, runs: true, inbox: true}}});
    await new Promise(resolve => setTimeout(resolve, 2)); await live.read(directory); server.broadcast();
    browser = await chromium.launch({headless: true});
    // reduced motion holds every agent at its start, so the label layout is the same on every run
    const page = await browser.newPage({viewport: {width: 390, height: 844}, hasTouch: true, reducedMotion: 'reduce'}), errors = []; page.setDefaultTimeout(120000);
    page.on('pageerror', error => errors.push(error.message)); page.on('console', message => { if (message.type() === 'error') errors.push(message.text()); });
    await page.goto(config.origin + '/');
    await page.waitForFunction(() => { const E = window.__ikarus; return E && E.W.agents.length === 14 && E.frames > 30; });
    await page.evaluate(() => { const {R} = window.__ikarus, {gl} = R; R.end = () => { gl.bindFramebuffer(gl.FRAMEBUFFER, null); gl.clear(gl.COLOR_BUFFER_BIT); }; });
    // Names and state come first: the agents that need the operator carry their name in the chip, the working ones carry their name, and no two labels overlap.
    const tags = () => page.evaluate(() => window.__ikarus.placed.filter(r => r[4]).map(r => ({text: r[4], box: r.slice(0, 4)})));
    await page.waitForFunction(() => { const texts = window.__ikarus.placed.map(r => r[4]); return ['w00 · approval', 'w01 · question', 'w05', 'w06', 'w07'].every(x => texts.includes(x)); });
    // a chip keeps 3 px of air around it, so boxes shrink by 3 px before they are compared
    const drawn = (await tags()).map(r => ({text: r.text, box: [r.box[0] + 3, r.box[1] + 3, r.box[2] - 6, r.box[3] - 6]}));
    const clash = drawn.flatMap((a, i) => drawn.slice(i + 1).filter(b => a.box[0] < b.box[0] + b.box[2] && a.box[0] + a.box[2] > b.box[0] && a.box[1] < b.box[1] + b.box[3] && a.box[1] + a.box[3] > b.box[1]).map(b => a.text + ' / ' + b.text));
    assert.deepEqual(clash, [], 'labels overlap');
    assert.ok(drawn.filter(r => /^w\d\d$/.test(r.text)).length <= 9, 'the name budget holds');
    // a name of 70 characters is cut to fit and stays on the screen. It sorts first among the working names, so the other tags make room.
    await page.evaluate(() => { window.__ikarus.W.agents.find(a => a.name === 'w06').name = 'a' + 'x'.repeat(69); });
    await page.waitForFunction(() => window.__ikarus.placed.some(r => /^ax+…$/.test(r[4]) && r[0] >= 0 && r[0] + r[2] <= innerWidth));
    await page.evaluate(() => { window.__ikarus.W.agents.find(a => a.name.startsWith('axx')).name = 'w06'; });
    const body = page.locator('#board-body'), scroll = () => body.evaluate(node => Math.round(node.scrollTop));
    // A row opens its card. Closing the card brings the Agents panel back at the place it was.
    await page.locator('#b-board').click();
    await body.evaluate(node => { node.scrollTop = 150; });
    const placed = await scroll(); assert.ok(placed > 100, 'the Agents panel scrolls: ' + placed);
    // a script click keeps the scroll place, a pointer click first scrolls the row into view
    await page.locator('#board-body button.row').filter({hasText: 'w09'}).evaluate(row => row.click());
    assert.equal(await page.locator('#card-title').innerText(), 'w09'); assert.equal(await page.locator('#board').isHidden(), true);
    const smallCard = await page.locator('#card').evaluate(node => [...node.querySelectorAll('*')].filter(e => [...e.childNodes].some(c => c.nodeType === 3 && c.data.trim()) && parseFloat(getComputedStyle(e).fontSize) < 14).map(e => `${e.className || e.tagName}:${getComputedStyle(e).fontSize}`));
    assert.deepEqual(smallCard, [], 'phone card text under 14 px');
    await page.locator('#card-close').click();
    assert.equal(await page.locator('#board').isVisible(), true, 'the Agents panel is back after the card closes'); assert.equal(await scroll(), placed);
    // Phone Agents sheet opens with >= 3 visible rows, hides the bottom bar while open, supports grip resize and Full toggle, and keeps text >= 14 px.
    const board = page.locator('#board'), height = () => board.evaluate(node => Math.round(node.getBoundingClientRect().height));
    assert.equal(await page.locator('#bottom').isHidden(), true, 'bottom bar hides on phone while Agents sheet is open');
    const visibleRows = await page.evaluate(() => { const b = document.getElementById('board-body').getBoundingClientRect();
      return [...document.querySelectorAll('#board-body .row')].filter(r => { const rc = r.getBoundingClientRect(); return rc.bottom > b.top && rc.top < b.bottom; }).length; });
    assert.ok(visibleRows >= 3, `expected at least 3 rows above fold, got ${visibleRows}`);
    const h0 = await height();
    await page.locator('#board-grip').focus(); await page.keyboard.press('Shift+ArrowUp');
    const h1 = await height(); assert.ok(h1 > h0 + 40, `grip resize did not grow Agents sheet: ${h0} -> ${h1}`);
    await page.locator('#board-full').click();
    const hFull = await height(); assert.ok(hFull > h1, `Full toggle did not expand Agents sheet: ${h1} -> ${hFull}`);
    await page.locator('#board-full').click();
    assert.equal(await height(), h1, 'toggling Full off restores custom dragged height');
    const small = await board.evaluate(node => [...node.querySelectorAll('*')].filter(e => [...e.childNodes].some(c => c.nodeType === 3 && c.data.trim()) && parseFloat(getComputedStyle(e).fontSize) < 14).map(e => e.className || e.tagName));
    assert.deepEqual(small, [], 'text under 14 px');
    // A row with repeated rounds hides its progress bar when progress becomes unknown while keeping the round cells visible.
    const timedSessions = extra => names.map((name, i) => name === 'w05' ? {...session(name, i), ...extra} : session(name, i));
    const updated = Date.now(), sec = Math.floor(updated / 1000), hostMeta = {id: 'mac', status: 'live', sampledAt: new Date(updated).toISOString(), sources: {terminals: true, runs: true, inbox: true}};
    await publishSnapshot(directory, {version: SNAPSHOT_VERSION, epoch: 'board', sequence: 1, aliases: {}, contexts: [], events: [], host: hostMeta,
      sessions: timedSessions({stage: 'implement', startedAt: sec - 600, stepStartedAt: sec - 500, expectedFinishAt: sec + 1000, rounds: 2})});
    await new Promise(resolve => setTimeout(resolve, 2)); await live.read(directory); server.broadcast();
    await page.waitForFunction(() => { const row = [...document.querySelectorAll('#board-body .row')].find(r => r.textContent.includes('w05'));
      return row && !row.querySelector('.pbar').hidden && parseFloat(row.querySelector('.pbar i').style.width) > 0 && row.querySelector('.ov').childElementCount === 2; }, null, {timeout: 15000});
    await publishSnapshot(directory, {version: SNAPSHOT_VERSION, epoch: 'board', sequence: 2, aliases: {}, contexts: [], events: [], host: {...hostMeta, sampledAt: new Date().toISOString()},
      sessions: timedSessions({rounds: 2})});
    await new Promise(resolve => setTimeout(resolve, 2)); await live.read(directory); server.broadcast();
    await page.waitForFunction(() => [...document.querySelectorAll('#board-body .row')].find(r => r.textContent.includes('w05'))?.querySelector('.pbar')?.hidden === true, null, {timeout: 15000});
    const staleBar = await page.evaluate(() => { const row = [...document.querySelectorAll('#board-body .row')].find(r => r.textContent.includes('w05'));
      return {barHidden: row.querySelector('.bar').hidden, pbHidden: row.querySelector('.pbar').hidden, width: row.querySelector('.pbar i').style.width, rounds: row.querySelector('.ov').childElementCount}; });
    assert.deepEqual(staleBar, {barHidden: false, pbHidden: true, width: '0%', rounds: 2});
    // Sorted by need: the two agents that wait for the operator come first, then the three that work.
    const listed = () => page.evaluate(() => [...document.querySelectorAll('#board-body .row .n')].map(n => n.firstChild.data));
    await page.locator('#board-tools [data-sort=state]').click();
    assert.deepEqual((await listed()).slice(0, 5), ['w00', 'w01', 'w05', 'w06', 'w07']);
    await page.locator('#board-tools [data-sort=name]').click(); assert.deepEqual((await listed()).slice(0, 3), ['w00', 'w01', 'w02']);
    await page.locator('#board-tools [data-sort=group]').click(); assert.equal((await listed()).length, 14);
    // one table gives a state its colour in the scene and on the Agents panel, also for a row with overage
    const same = await page.evaluate(() => { const E = window.__ikarus, probe = document.createElement('i'), rgb = css => { probe.style.color = css; document.body.append(probe); const v = getComputedStyle(probe).color; probe.remove(); return v; };
      const dot = state => { const row = document.querySelector(`#board-body .row[data-state=${state}]`); return getComputedStyle(row.querySelector('.dot')).backgroundColor; };
      const scene = name => 'rgb(' + E.agentLook(E.W.agents.find(a => a.name === name)).c.map(x => Math.round(x * 255)).join(', ') + ')';
      const over = document.createElement('button'); over.className = 'row'; over.dataset.state = 'fail'; over.dataset.over = '1'; over.innerHTML = '<span class="dot"></span>'; document.getElementById('board-body').append(over);
      const result = {think: [scene('w05'), dot('think')], need: [scene('w01'), dot('need')], fail: [scene('w00'), dot('fail')], over: [rgb('var(--s-fail)'), getComputedStyle(over.querySelector('.dot')).backgroundColor]}; over.remove(); return result; });
    for (const [state, [scene, board]] of Object.entries(same)) assert.equal(scene, board, `${state} has one colour in the scene and in the Agents panel`);
    // The working count in the bar opens the Agents panel sorted by state.
    await page.locator('#board-close').click(); await page.locator('#g-work').click();
    assert.deepEqual((await listed()).slice(0, 2), ['w00', 'w01']); await page.locator('#board-close').click();
    // A tap on empty space closes a card opened from the Agents panel and brings the Agents panel back at its place.
    await page.locator('#b-board').click(); await body.evaluate(node => { node.scrollTop = 150; });
    await page.locator('#board-body button.row').filter({hasText: 'w09'}).evaluate(row => row.click()); await page.locator('#card').waitFor();
    // a point of the scene that no object holds, and that no sheet covers
    const empty = await page.evaluate(() => { const E = window.__ikarus; for (let y = 130; y < 700; y += 20) for (let x = 10; x < 380; x += 20) if (!E.pick(x, y) && document.elementFromPoint(x, y)?.tagName === 'CANVAS') return {x, y}; });
    assert.ok(empty, 'the scene has an empty point'); await page.mouse.click(empty.x, empty.y); await page.waitForTimeout(300);
    assert.equal(await page.locator('#card').isHidden(), true, 'the card is closed'); assert.equal(await page.locator('#board').isVisible(), true, 'the Agents panel is back'); assert.equal(await scroll(), 150);
    await page.locator('#board-close').click();
    // A card opened from the scene does not bring the Agents panel back.
    await page.evaluate(() => window.__ikarus.select(window.__ikarus.W.agents[0])); await page.locator('#card-close').click();
    assert.equal(await page.locator('#board').isHidden(), true);
    assert.deepEqual(errors, []);
  } finally { await browser?.close(); server.closeStreams(); server.closeAllConnections(); await new Promise(resolve => server.close(resolve)); await rm(directory, {recursive: true}); }
});
