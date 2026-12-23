import test from 'node:test';
import assert from 'node:assert/strict';
import {mkdtemp, rm, realpath} from 'node:fs/promises';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {chromium} from '../node_modules/@playwright/test/index.mjs';
import {viewer} from '../../fixtures/ikarus/viewer.mjs';
import {LiveState} from './live-state.mjs';
import {publishSnapshot, SNAPSHOT_VERSION} from './snapshot.mjs';

test('the page takes another look and goes back without a reload, and the fleet, the open card and the stream stay', {timeout: 240000}, async () => {
  const directory = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-looks-'))), live = new LiveState({host: 'spruce', senders: ['mac'], labels: {mac: 'Mac'}}), config = {host: '', origin: ''}, server = await viewer(directory, live, config);
  const session = (name, extra) => ({id: 'mac:term-' + name, host: 'mac', name, tool: 'Claude Code', status: 'connected', plot: 'alpha', turn: 'open', ...extra});
  const publish = async (sequence, names) => { await publishSnapshot(directory, {version: SNAPSHOT_VERSION, epoch: 'looks', sequence, aliases: {}, contexts: [], events: [], sessions: names.map(name => session(name)),
    host: {id: 'mac', status: 'live', sampledAt: new Date().toISOString(), sources: {terminals: true, runs: true, inbox: true}}}); await new Promise(resolve => setTimeout(resolve, 2)); await server.sync(); };
  let browser;
  try {
    await publish(0, ['w1', 'w2']);
    browser = await chromium.launch({headless: true});
    const page = await browser.newPage({viewport: {width: 640, height: 480}}), errors = []; page.setDefaultTimeout(60000);
    page.on('pageerror', error => errors.push(error.message)); page.on('console', message => { if (message.type() === 'error') errors.push(message.text()); });
    await page.goto(config.origin + '/');
    await page.waitForFunction(() => window.__ikarus?.W.agents.length === 2 && window.__ikarus.drawnFrames > 2);
    const seen = () => page.evaluate(() => { const E = window.__ikarus; return {agents: E.W.agents.map(a => [a.name, a.state, a.project.name]), card: [document.getElementById('card').hidden, E.W.sel?.name], canvases: document.querySelectorAll('#gl').length,
      legend: getComputedStyle(document.querySelector('#legend i')).backgroundColor, live: E.R.gl.canvas === document.getElementById('gl') && !E.R.gl.isContextLost(), error: E.R.gl.getError()}; });
    const drawn = async () => { const from = await page.evaluate(() => window.__ikarus.drawnFrames); await page.waitForFunction(n => window.__ikarus.drawnFrames > n + 2, from); };
    await page.evaluate(() => { const E = window.__ikarus; E.select(E.W.agents[0]); });
    const galaxy = await seen(); assert.deepEqual(galaxy.card, [false, galaxy.agents[0][0]]); assert.equal(galaxy.live, true);

    // The other look has its own renderer, colours and agents. It counts what the page asks of it.
    await page.evaluate(async () => { const E = window.__ikarus, base = document.querySelector('script[type=module][src]').src, load = name => import(new URL(name, base).href), {makeMix} = await load('./theme.mjs'), {createRenderer} = await load('./gl.mjs');
      const look = makeMix(), asked = window.__asked = {init: 0, made: 0, agents: new Set(), old: E.R.gl}, {init, draw} = look; window.__galaxy = E.THEME;
      E.setLook(window.__other = Object.assign(look, {colors: {...look.colors, files: '#010203'}, renderer: canvas => { asked.made++; return createRenderer(canvas); }, init(E) { asked.init++; init.call(this, E); }, draw: {...draw, agent(E, o) { asked.agents.add(o.name); draw.agent(E, o); }}})); });
    await drawn();
    assert.deepEqual(await seen(), {...galaxy, legend: 'rgb(1, 2, 3)'});
    assert.deepEqual(await page.evaluate(() => ({init: __asked.init, made: __asked.made, agents: [...__asked.agents].sort(), old: __asked.old.isContextLost()})), {init: 1, made: 1, agents: ['w1', 'w2'], old: true});

    // The stream goes on in the other look, and a look that returns is not prepared a second time.
    await publish(1, ['w1', 'w2', 'w3']);
    await page.waitForFunction(() => window.__asked.agents.has('w3'));
    await page.evaluate(() => window.__ikarus.setLook(window.__galaxy)); await drawn();
    const back = await seen(); assert.equal(back.agents.length, 3); assert.deepEqual({...back, agents: galaxy.agents}, galaxy);
    await page.evaluate(() => window.__ikarus.setLook(window.__other)); await drawn();
    assert.equal(await page.evaluate(() => window.__asked.init), 1);
    // The page forgives a lost context in the look it wears.
    await page.evaluate(() => { const E = window.__ikarus; window.__asked.agents.clear(); E.R.gl.getExtension('WEBGL_lose_context').loseContext(); });
    await page.waitForFunction(() => window.__asked.agents.size === 3); assert.equal((await seen()).live, true);
    assert.deepEqual(errors, []);
  } finally { await browser?.close(); await server.stop(); await rm(directory, {recursive: true}); }
});
