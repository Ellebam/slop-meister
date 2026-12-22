import test from 'node:test';
import assert from 'node:assert/strict';
import {mkdtemp, rm, unlink, realpath} from 'node:fs/promises';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {chromium} from '../node_modules/@playwright/test/index.mjs';
import {execFile} from 'node:child_process';
import {promisify} from 'node:util';
import {fileURLToPath} from 'node:url';
import {publish as publishState, slop, viewer} from '../../fixtures/ikarus/viewer.mjs';
import {LiveState} from './live-state.mjs';
import {SNAPSHOT_VERSION} from './snapshot.mjs';

// Every check of the picture and the feed runs in Live mode: synthetic snapshots go through the real store, server and stream to the page.
// Demo mode has one check: the button changes the mode, the page marks invented data, and no feed is read.
const NAME = 'Synthetic <img src=x onerror="window.INJECTED=true">', PROJECT = 'fixture <b>project</b>';
// A session in several repositories, with a name longer than a phone row. Its repositories go on the row's second line and under the plot in the scene.
const LONG = 'long-session-name-that-runs-past-the-width-of-a-phone-row', REPOS = ['shed-inventory-service', 'hollow-irrigation', 'greenhouse-controller', 'pond-pump-scheduler'];
// The card lists the last four actions, so the command comes last.
const KINDS = [['vault read', {}], ['file edit', {}], ['subagent', {}], ['model call', {tokens: 1234, rawType: 'usage'}], ['command', {program: 'git'}]];

function snapshot(host, now) {
  const id = host + ':term-fixture', time = n => new Date(now - 14000 + n * 300).toISOString();
  const value = {version: SNAPSHOT_VERSION, epoch: 'fixture-epoch', sequence: 0, aliases: {},
    sessions: [{id, host, name: host === 'spruce' ? NAME : 'Mac fixture', tool: 'Claude Code', role: 'worker', status: 'connected', plot: 'fixture', projectId: host + ':project:fixture'}],
    contexts: [{id: host + ':project:fixture', kind: 'project', name: PROJECT, parent: host, agents: [id]}],
    events: KINDS.map(([kind, extra], n) => ({id: `${id}:e${n}`, sender: id, receiver: host, kind, status: 'completed', time: time(n), observedAt: time(n), ...extra})),
    host: {id: host, status: 'live', sampledAt: new Date(now).toISOString(), sources: {terminals: true, runs: true, inbox: host === 'spruce'}}};
  if (host === 'spruce') {
    // A worker of a manager wave that repeated two rounds.
    const second = Math.round(now / 1000);
    value.sessions.push({id: host + ':term-spine', host, name: 'spine-fixture', tool: 'Claude Code', status: 'connected', plot: 'fixture', projectId: host + ':project:fixture',
      stage: 'proof', startedAt: second - 600, stepStartedAt: second, rounds: 2, manager: 'spine-lead', managerHost: 'spruce'},
      {id: host + ':term-lead', host, name: 'spine-lead', tool: 'Claude Code', role: 'manager', status: 'connected', plot: 'fixture', projectId: host + ':project:fixture'},
      {id: host + ':term-long', host, name: LONG, tool: 'Codex', status: 'connected', plot: 'fixture', projectId: host + ':project:fixture'});
    value.contexts.push(...REPOS.map(name => ({id: host + ':project:' + name, kind: 'project', name, parent: host, agents: [host + ':term-long']})));
    // A second project holds one session at its answer, one finished and one that builds: its bar is their plain average.
    const progress = {host, tool: 'Claude Code', status: 'connected', plot: 'progress-check', projectId: host + ':project:progress'};
    value.sessions.push({...progress, id: host + ':term-answer', name: 'answer-fixture', turn: 'asks', stage: 'answer', startedAt: second - 14400, stepStartedAt: second - 13200}, {...progress, id: host + ':term-done', name: 'done-fixture', turn: 'ended', stage: 'accept', startedAt: second - 10800, stepStartedAt: second - 1800},
      {...progress, id: host + ':term-busy', name: 'busy-fixture', state: 'working', stage: 'implement', startedAt: second - 600, stepStartedAt: second - 300});
    value.contexts.push({id: host + ':project:progress', kind: 'project', name: 'progress fixture', parent: host, agents: []});
    value.host.progress = {status: 'read', sessions: 4};
    value.host.finished = {status: 'unavailable', tasks: []};
  } else {
    // A harvested task, one whose name Slopmeister withheld and resumed from an earlier record, and one that ended before the viewer's day.
    const end = Math.floor(now / 1000), midnight = new Date(now).setHours(0, 0, 0, 0) / 1000;
    value.host.finished = {status: 'read', tasks: [{name: 'harvest-fixture', tool: 'Claude Code', project: 'hollow-fixture', start: end - 7200, end, seconds: 3600},
      {name: null, tool: 'Codex', project: null, start: end - 900, end, seconds: 300, earlier: true},
      {name: 'yesterday-fixture', tool: 'Claude Code', project: 'hollow-fixture', start: midnight - 7200, end: midnight - 60, seconds: 60}]};
    // A session held at a permission prompt needs the operator in red.
    value.sessions.push({id: host + ':term-prompt', host, name: 'prompt-fixture', tool: 'Claude Code', status: 'connected', plot: 'prompt-check', turn: 'approval'});
  }
  return value;
}

// A second Mac, mac-studio, is listed but sends nothing, so it stands as its own machine and reads unknown.
test('a live snapshot of both hosts becomes one flight per event, a board row and a card, and the Demo button marks its invented fleet, on a desktop and on a phone', {timeout: 480000}, async () => {
  const directory = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-browser-'))), live = new LiveState({host: 'spruce', senders: ['mac', 'mac-studio'], labels: {mac: 'Mac', 'mac-studio': 'Mac studio'}}), config = {host: '', origin: ''};
  const server = await viewer(directory, live, config);
  let browser, timer, publishing = Promise.resolve();
  try {
    browser = await chromium.launch({headless: true});
    for (const [layout, viewport] of [['desktop', {width: 1280, height: 800}], ['phone', {width: 390, height: 844}]]) {
      const hosts = ['mac', 'spruce'].map(host => ({...snapshot(host, Date.now()), epoch: 'fixture-' + layout}));
      const publish = async () => {
        for (const value of hosts) {
          value.host.sampledAt = new Date().toISOString();
          await publishState(directory, value);
          value.sequence++;
        }
      };
      await publish();
      // A file time carries a fraction of a millisecond and can lie ahead of Date.now() in the same millisecond, which the store reads as not fresh.
      await new Promise(resolve => setTimeout(resolve, 2)); await server.sync();
      // Keep the live hosts reporting while software rendering runs past the freshness window.
      timer = setInterval(() => { publishing = publishing.then(publish); }, 10000);
      const page = await browser.newPage({viewport, hasTouch: layout === 'phone'}), errors = [], requests = [];
      page.setDefaultTimeout(120000);
      // The scene draws its labels on a canvas, so the page records each text it draws.
      await page.addInitScript(() => { const fill = CanvasRenderingContext2D.prototype.fillText; window.__drawn = new Set();
        CanvasRenderingContext2D.prototype.fillText = function (text, ...rest) { window.__drawn.add(String(text)); return fill.call(this, text, ...rest); }; });
      page.on('pageerror', error => errors.push(error.message)); page.on('request', request => requests.push(request.url()));
      page.on('console', message => { if (message.type() === 'error') errors.push(message.text()); });
      await page.goto(config.origin + '/');
      // A timeout alone does not say why. The failure names a missing renderer, or the frames drawn and the lights counted.
      const seen = () => page.evaluate(() => { const E = window.__ikarus; return E ? {frames: E.frames, worldTime: E.W.t, ...E.W.stats} : 'The page has no WebGL2 renderer'; });
      await page.waitForFunction(count => { const W = window.__ikarus?.W; return W && W.stats.returns === count && W.traced('spruce:term-fixture:e4')?.returned; }, 2 * KINDS.length)
        .catch(async error => assert.fail(`${error.message} ${JSON.stringify(await seen())}`));
      // Software rendering slows the Agents panel and card checks. Clear the 3D layer until Demo loads a fresh page.
      await page.evaluate(() => {
        const {R} = window.__ikarus, {gl} = R;
        R.end = () => {
          gl.bindFramebuffer(gl.FRAMEBUFFER, null);
          gl.clear(gl.COLOR_BUFFER_BIT);
        };
      });
      const stats = await page.evaluate(() => ({...window.__ikarus.W.stats, agents: window.__ikarus.W.agents.length}));
      assert.deepEqual(stats, {events: 2 * KINDS.length, flights: 2 * KINDS.length, returns: 2 * KINDS.length, history: 0, unplaced: 0, agents: 9});
      // The scene names the plot's repositories under its name, in full or as the names that fit and the count of the rest.
      await page.waitForFunction(names => [...window.__drawn].some(text => text === names.join(', ') ||
        text.startsWith(names[0]) && / \+\d+ more$/.test(text) || text === names.length + ' repositories'), [PROJECT, ...REPOS].sort());
      assert.match(await page.locator('#tag').innerText(), /^2 of 3 hosts/);
      assert.equal(await page.locator('#world').innerText(), 'Live');
      await page.locator('#b-board').click();
      assert.equal(await page.locator('#board-title').innerText(), 'Agents · by plot');
      const long = page.locator('#board-body button.row').filter({hasText: LONG}).locator('.m'), line = await long.boundingBox();
      assert.equal(await long.innerText(), [PROJECT, ...REPOS].join(', '));
      assert.ok(line.x >= 0 && line.x + line.width <= viewport.width, JSON.stringify(line));
      // Two of eleven steps are done at the answer, and the finished session is full.
      const bar = name => page.locator('#board-body button.row').filter({hasText: name}).locator('.pbar');
      assert.equal(await bar('answer-fixture').locator('i').evaluate(node => node.style.width), '18%');
      assert.equal(await bar('done-fixture').locator('i').evaluate(node => node.style.width), '100%');
      // The plain average of 2, 4 and 11 of 11 steps. Untracked rows hide their bar.
      const head = page.locator('#board-body section').filter({hasText: 'progress-check'});
      assert.equal(await head.locator(':scope > .pbar i').evaluate(node => node.style.width), '52%');
      assert.match(await head.locator('.gm').innerText(), /^3 sessions, 1 finished · 52 % · /);
      assert.equal(await page.locator('#board-body button.row').filter({hasText: 'Synthetic'}).locator('.bar').isHidden(), true);
      assert.equal(await page.locator('#board-body button.row').filter({hasText: 'Synthetic'}).locator('.m').innerText(), PROJECT);
      // The Mac has no timing reading. Its row hides its bar and leaves the word to the host line, beside spruce rows that keep their bars.
      assert.equal(await page.locator('#board-body button.row').filter({hasText: 'Mac fixture'}).locator('.bar').isHidden(), true);
      const macRow = await page.locator('#board-body button.row').filter({hasText: 'Mac fixture'}).locator('.m').innerText();
      assert.ok(!macRow.includes('unknown'), macRow);
      assert.equal(await page.locator('#board-body > .hosts p').filter({hasText: 'progress unknown'}).count(), 1);
      assert.match(await page.locator('#board-body section').filter({hasText: 'spine-lead'}).locator('.gm').innerText(), /^5 sessions, 1 manager, 3 unknown · 45 % · /);
      assert.match(await page.locator('#g-done').getAttribute('title'), /^How far the open work is, 1 finished, 1 manager, \d+ unknown\. /);
      const prompt = page.locator('#board-body button.row').filter({hasText: 'prompt-fixture'});
      assert.equal(await prompt.getAttribute('data-state'), 'fail');
      assert.equal(await prompt.locator('.s').evaluate(node => getComputedStyle(node).color), 'rgb(255, 90, 90)');
      const setMode = async name => {
        const wasOpen = await page.locator('#board').isVisible();
        if (layout === 'phone' && wasOpen) await page.locator('#board-close').click();
        await page.getByRole('button', {name, exact: true}).click();
        if (layout === 'phone' && wasOpen) await page.locator('#b-board').click();
      };
      await setMode('Machine');
      assert.equal(await page.locator('#board-title').innerText(), 'Agents · by machine');
      if (layout !== 'phone') assert.equal(await page.getByRole('button', {name: 'Machine', exact: true}).getAttribute('aria-pressed'), 'true');
      assert.equal(await page.locator('#board-body section:not(.done)').count(), 3);
      assert.equal(await page.locator('#board-body section:not(.done) h3').filter({hasText: 'Mac studio'}).locator('.gm').innerText(), 'host unknown');
      // each Mac stands at its own place, apart from spruce
      const spots = await page.evaluate(() => window.__ikarus.W.machines.map(m => [m.id, m.tx, m.tz].join(' ')));
      assert.deepEqual(spots.map(s => s.split(' ')[0]), ['mac', 'mac-studio', 'spruce']); assert.equal(new Set(spots.map(s => s.split(' ').slice(1).join(' '))).size, 3);
      const known = page.locator('#board-body button.row').filter({hasText: 'spine-fixture'});
      assert.equal(await known.locator('.pbar i').evaluate(node => node.style.width), '45%');
      assert.equal(await known.locator('.ov i').count(), 2);
      assert.match(await known.locator('.m').innerText(), /^proof · (under 1 min|\d+ min) in step · fixture <b>project<\/b>$/);
      assert.deepEqual(await page.locator('#board-body > .hosts p').allInnerTexts(), ['Mac · partial · progress unknown', 'Mac studio · host unknown', 'spruce · live · progress read']);
      // The tasks harvested today close the Agents panel apart from the running work. An unread history says so, and its sums read at least.
      const done = page.locator('#board-body section.done');
      assert.equal(await done.locator('h3').innerText(), 'DONE TODAY');
      assert.deepEqual(await done.locator('.hosts p').allInnerTexts(), ['Mac · 2 harvested', 'Mac studio · host unknown', 'spruce · history unavailable']);
      assert.deepEqual(await done.locator('.drow .n').allInnerTexts(), ['harvest-fixture', 'private session']);
      const lines = await done.locator('.drow .m').allInnerTexts();
      assert.match(lines[0], /^Claude Code · Mac · hollow-fixture · (\d+ \w+ )?\d\d:\d\d to \d\d:\d\d · 1 h 00 min worked$/);
      assert.match(lines[1], /^Codex · Mac · private project · (\d+ \w+ )?\d\d:\d\d to \d\d:\d\d · at least 5 min worked · started earlier$/);
      assert.deepEqual(await done.locator('.sum').allInnerTexts(), ['hollow-fixture · 1 task · at least 1 h 00 min', 'private project · 1 task · at least 5 min']);
      await setMode('Boss');
      const wave = page.locator('#board-body section').filter({hasText: 'spine-lead and team'});
      assert.equal(await wave.locator('button.row').count(), 2);
      await setMode('Machine');
      await known.click(); await page.locator('#card').waitFor();
      const spine = await page.locator('#card-body').innerText();
      assert.match(spine, /Ticket progress\s+45 %/); assert.match(spine, /proof/);
      assert.match(spine, /Time in step\s+(under 1 min|\d+ min)/); assert.match(spine, /Total time\s+1\d min/);
      await page.locator('#card-close').click();
      // on a phone the Agents panel comes back with the closed card, at the place it was
      await page.locator('#board-body button.row').filter({hasText: 'Synthetic'}).click();
      await page.locator('#card').waitFor();
      assert.equal(await page.locator('#card-title').innerText(), NAME);
      const card = await page.locator('#card-body').innerText();
      assert.match(card, /No steps recorded/);
      assert.equal(await page.locator('#card-body .pbar').count(), 0);
      assert.ok(card.includes('Claude Code') && card.includes('plot fixture · repository ' + PROJECT) && card.includes('run · git') && card.includes('Claude · 1.2k tokens'), card);
      assert.equal(await page.locator('#card img, #card b, #board img, #board b').count(), 0);
      assert.equal(await page.evaluate(() => window.INJECTED), undefined);
      const box = await page.locator('#card').boundingBox();
      assert.ok(box.x >= 0 && box.x + box.width <= viewport.width && box.y >= 0 && box.y + box.height <= viewport.height);
      if (layout === 'phone') assert.equal(await page.locator('#board').isHidden(), true);
      await page.locator('#card-close').click();
      // A host whose snapshot is gone reads unknown, never as a host without work.
      clearInterval(timer); await publishing; await server.sync();
      await unlink(join(directory, 'mac.json')); await server.sync();
      if (await page.locator('#board').isHidden()) await page.locator('#b-board').click();
      await page.waitForFunction(() => document.querySelector('#board-body .hosts p')?.textContent === 'Mac · host unknown');
      assert.equal(await page.locator('#board-body section.done .hosts p').first().innerText(), 'Mac · host unknown');
      assert.equal(await page.locator('#board-body section.done .drow').count(), 0);
      await setMode('Machine');
      const mac = page.locator('#board-body section').filter({hasText: 'Mac fixture'});
      assert.match(await mac.locator('.gm').innerText(), /^host unknown · /);
      assert.equal(await mac.locator('button.row').filter({hasText: 'Mac fixture'}).getAttribute('data-stale'), '1');
      assert.deepEqual(requests.filter(url => !url.startsWith(config.origin + '/')), []); assert.deepEqual(errors, []);
      await page.close();
    }
  } finally {
    clearInterval(timer); await publishing;
    if (browser) await browser.close(); await server.stop(); await rm(directory, {recursive: true});
  }
});

test('current Node sender and Open in Orca on the embedded viewer', async t => {
  for (const name of ['sender', 'show']) {
    const file = fileURLToPath(new URL('../../fixtures/ikarus/' + name + '.mjs', import.meta.url));
    const directory = await mkdtemp(join(tmpdir(), 'ikarus-'));
    t.after(() => rm(directory, {force: true, recursive: true}));
    const {NODE_TEST_CONTEXT, ...env} = process.env;
    await promisify(execFile)(process.execPath, [file, slop, directory, '--browser'],
      {env: {...env, IKARUS_TEST_BINARY: slop}, timeout: 30000});
  }
});
