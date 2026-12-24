import {viewer} from '../../fixtures/ikarus/viewer.mjs';
import {waitSettled} from './mobile-labels.fixture.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import {mkdtemp, mkdir, writeFile, rm, symlink, utimes, realpath} from 'node:fs/promises';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {chromium} from '../node_modules/@playwright/test/index.mjs';
import {botIcon, botIcons} from './source.mjs';
import {validateSnapshot, publishSnapshot, SNAPSHOT_VERSION, SNAPSHOT_LIMIT, ICON_LIMIT} from './snapshot.mjs';
import {collectOnce} from './collect.mjs';
import {LiveState} from './live-state.mjs';
import {createServer, PORT} from './server.mjs';

// A one-pixel PNG stands for the small icon the Mac makes. The stand-in resizer replaces the sips tool, which only the Mac has.
const PNG = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==', 'base64');
const small = PNG.toString('base64'), other = Buffer.concat([PNG, Buffer.from([0])]).toString('base64');
const PUBLIC = Buffer.concat([PNG.subarray(0, 8), Buffer.from('PRIVATE_CANARY')]);

async function avatars(files) {
  const home = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-icons-')));
  for (const [name, content] of Object.entries(files)) { await mkdir(join(home, name)); await writeFile(join(home, name, 'avatar.png'), content); }
  return home;
}

test('a bot icon is the shrunk avatar of the lowercase folder, made once per file change, and any unusable avatar reads as no icon', async () => {
  const home = await avatars({emery: PNG, large: Buffer.concat([PNG, Buffer.alloc(5 * 1024 * 1024)]), text: 'not a png', beech: PNG, failing: PNG});
  let calls = 0, product = PNG;
  const options = {botHome: home, resize: async bytes => { calls++; assert.ok(bytes.subarray(0, 8).equals(PNG.subarray(0, 8))); return product; }};
  try {
    assert.equal(await botIcon('Emery', options), small);
    assert.equal(await botIcon('Emery', options), small); assert.equal(calls, 1);
    // a changed file is shrunk again and gives other bytes
    await writeFile(join(home, 'emery', 'avatar.png'), Buffer.concat([PNG, Buffer.from([1, 2])])); await utimes(join(home, 'emery', 'avatar.png'), new Date(), new Date(Date.now() + 5000));
    product = Buffer.concat([PNG, Buffer.from([0])]); assert.equal(await botIcon('Emery', options), other); assert.equal(calls, 2);
    // a missing folder, a file that is no PNG, a file over the read limit, a symbolic link and a result over the icon limit read as no icon
    assert.equal(await botIcon('Nobody', options), null);
    assert.equal(await botIcon('text', options), null);
    assert.equal(await botIcon('large', options), null);
    await mkdir(join(home, 'linked')); await symlink(join(home, 'emery', 'avatar.png'), join(home, 'linked', 'avatar.png'));
    assert.equal(await botIcon('Linked', options), null);
    // a bot folder that is a link to a folder elsewhere does not lead out of the bots folder
    const elsewhere = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-icons-outside-'))); await writeFile(join(elsewhere, 'avatar.png'), PNG); await symlink(elsewhere, join(home, 'folderlink'));
    try { assert.equal(await botIcon('FolderLink', options), null); } finally { await rm(elsewhere, {recursive: true}); }
    product = Buffer.concat([PNG, Buffer.alloc(ICON_LIMIT)]); assert.equal(await botIcon('Beech', options), null);
    // a failed resize reads as no icon
    assert.equal(await botIcon('Failing', {botHome: home, resize: async () => { throw Error('sips failed'); }}), null);
    // only local bots with a valid name are read
    const icons = await botIcons({bots: [{name: 'Emery'}, {name: 'Remote', server: 'paired'}, {name: 'bad name'}]}, options);
    assert.deepEqual([...icons.keys()], ['Emery']);
    // a stopped collector starts no resize
    const stopped = new AbortController(); stopped.abort();
    assert.equal((await botIcons({bots: [{name: 'Emery'}]}, {...options, signal: stopped.signal})).size, 0);
  } finally { await rm(home, {recursive: true}); }
});

test('the snapshot keeps an icon only on a bot session, as a small PNG, with a revision from its bytes', () => {
  const bot = {id: 'mac:bot:Emery', host: 'mac', name: 'Emery', tool: 'Codex', role: 'bot', status: 'connected', plot: 'bots'};
  const input = icons => ({version: SNAPSHOT_VERSION, epoch: 'e', sequence: 0, aliases: {}, contexts: [], events: [],
    sessions: [{...bot, icon: icons[0]}, {id: 'mac:term-1', host: 'mac', name: 'Worker', tool: 'Claude Code', status: 'connected', icon: small}, {...bot, id: 'mac:bot:Arlo', name: 'Arlo', icon: icons[1]}],
    host: {id: 'mac', status: 'live', sampledAt: new Date().toISOString(), sources: {terminals: true, runs: true, inbox: true}}});
  const [emery, worker, arlo] = validateSnapshot(input([small, other]), 'mac').sessions;
  assert.match(emery.iconRevision, /^[a-f0-9]{12}$/); assert.equal(emery.icon, small); assert.notEqual(arlo.iconRevision, emery.iconRevision);
  assert.equal(worker.icon, undefined); assert.equal(worker.iconRevision, undefined);
  // text that is no PNG, a PNG that claims a huge picture, a value over the limit and a value with markup read as no icon
  const wide = Buffer.from(PNG); wide.writeUInt32BE(40000, 16);
  for (const bad of [wide.toString('base64'), '<svg onload=1>', Buffer.from('plain text').toString('base64'), PUBLIC.toString('base64') + 'A'.repeat(ICON_LIMIT), 7]) {
    const [value] = validateSnapshot(input([bad, small]), 'mac').sessions;
    assert.equal(value.icon, undefined, String(bad).slice(0, 20)); assert.equal(value.iconRevision, undefined);
  }
});

test('a bot carries its icon in the snapshot, and the icons give way when 50 bots push it over the size limit', async () => {
  const home = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-icons-collect-'))), botHome = join(home, 'bots'), names = Array.from({length: 50}, (_, n) => 'Bot' + n);
  for (const name of names) { await mkdir(join(botHome, name.toLowerCase()), {recursive: true}); await writeFile(join(botHome, name.toLowerCase(), 'avatar.png'), PNG); }
  let product = PNG;
  const query = async (_host, source) => source === 'terminals' ? {terminals: []} : source === 'runs' ? {runs: []} : source === 'messages' ? {messages: []} : {bots: names.slice(0, count).map(name => ({name, agent: 'codex'}))};
  let count = 1;
  const options = () => ({query, home, botHome, resize: async () => product, vault: join(home, 'vault'), metadataCache: null, progress: {program: '/fixture/slopmeister', run: async () => ''}});
  try {
    const one = (await collectOnce('mac', {}, options())).snapshot, [bot] = one.sessions.filter(s => s.plot === 'bots');
    assert.equal(bot.icon, small); assert.match(bot.iconRevision, /^[a-f0-9]{12}$/);
    // 50 icons of 20 KB are 1.3 MB: all icons go, and the bots stay
    count = 50; product = Buffer.concat([PNG, Buffer.alloc(20 * 1024)]); {
      const many = (await collectOnce('mac', {}, options())).snapshot, bots = many.sessions.filter(s => s.plot === 'bots');
      assert.equal(bots.length, 50); assert.ok(bots.every(s => s.icon === undefined && s.iconRevision === undefined));
      assert.ok(Buffer.byteLength(JSON.stringify(many)) < SNAPSHOT_LIMIT);
    }
  } finally { await rm(home, {recursive: true}); }
});

async function get(root, path) {
  return new Promise((resolve, reject) => http.get(root + path, {headers: {Host: `127.0.0.1:${PORT}`}}, res => {
    const chunks = []; res.on('data', chunk => chunks.push(chunk)); res.on('end', () => resolve({status: res.statusCode, type: res.headers['content-type'], body: Buffer.concat(chunks)}));
  }).on('error', reject));
}

test('the viewer serves a bot icon at its own address, keeps the bytes out of the state and says not found for every other id', async () => {
  const directory = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-icons-route-'))), live = new LiveState({host: 'spruce', senders: ['mac'], labels: {mac: 'Mac'}}), now = Date.now();
  const session = (id, name, extra) => ({id, host: 'mac', name, tool: 'Codex', status: 'connected', plot: 'bots', role: 'bot', ...extra});
  await publishSnapshot(directory, {version: SNAPSHOT_VERSION, epoch: 'icons', sequence: 0, aliases: {}, contexts: [], events: [],
    sessions: [session('mac:bot:Emery', 'Emery', {icon: small}), session('mac:bot:Arlo', 'Arlo'), session('mac:term-1', 'Worker', {plot: 'fixture', role: 'worker', icon: small})],
    host: {id: 'mac', status: 'live', sampledAt: new Date(now).toISOString(), sources: {terminals: true, runs: true, inbox: true}}});
  await new Promise(resolve => setTimeout(resolve, 2)); await live.read(directory);
  const server = createServer(() => live.value(), undefined, id => live.icon(id));
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  const root = `http://127.0.0.1:${server.address().port}`;
  try {
    const state = JSON.stringify(live.value());
    assert.ok(!state.includes(small) && !state.includes('"icon"') && state.includes('iconRevision'));
    const found = await get(root, '/api/icon?id=mac:bot:Emery');
    assert.deepEqual([found.status, found.type], [200, 'image/png']); assert.ok(found.body.equals(PNG));
    for (const id of ['mac:bot:Arlo', 'mac:term-1', 'mac:bot:Nobody', '', '../../etc/passwd', 'x'.repeat(300)]) assert.equal((await get(root, '/api/icon?id=' + encodeURIComponent(id))).status, 404, id);
    assert.equal((await get(root, '/api/icon')).status, 404);
  } finally { server.closeAllConnections(); await new Promise(resolve => server.close(resolve)); await rm(directory, {recursive: true}); }
});

test('the page draws a round icon for a bot with an image, keeps the cloud of a bot without one or with an image that fails, loads each image once, and draws white tool outlines only on workers', {timeout: 240000}, async () => {
  const directory = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-icons-page-'))), live = new LiveState({host: 'spruce', senders: ['mac'], labels: {mac: 'Mac'}}), config = {host: '', origin: ''}, now = Date.now();
  const bot = (name, extra) => ({id: 'mac:bot:' + name, host: 'mac', name, tool: 'Codex', role: 'bot', status: 'connected', plot: 'bots', ...extra});
  const worker = (tool, i) => ({id: 'mac:term-' + i, host: 'mac', name: tool, tool, status: 'connected', plot: 'fixture'});
  const server = await viewer(directory, live, config);
  let browser;
  try {
    await publishSnapshot(directory, {version: SNAPSHOT_VERSION, epoch: 'icons', sequence: 0, aliases: {}, contexts: [], events: [],
      sessions: [bot('Shown', {icon: small, tool: 'Claude Code'}), bot('Broken', {icon: other, tool: 'Antigravity'}), bot('Plain'), ...['Codex', 'Claude Code', 'Antigravity'].map(worker)],
      host: {id: 'mac', status: 'live', sampledAt: new Date(now).toISOString(), sources: {terminals: true, runs: true, inbox: true}}});
    await new Promise(resolve => setTimeout(resolve, 2)); await server.sync();
    browser = await chromium.launch({headless: true});
    const page = await browser.newPage({viewport: {width: 1280, height: 800}, reducedMotion: 'reduce'}), errors = [], requests = [];
    // The image of Broken fails to load, as an image the viewer lost would.
    await page.route(url => url.pathname === '/api/icon' && url.searchParams.get('id') === 'mac:bot:Broken', route => route.abort());
    await page.addInitScript(() => { const draw = CanvasRenderingContext2D.prototype.drawImage; window.__images = new Set(); window.__marks = [];
      const clear = CanvasRenderingContext2D.prototype.clearRect;
      CanvasRenderingContext2D.prototype.clearRect = function (...args) {
        if (this.canvas.id === 'ov') window.__marks.length = 0;
        return clear.apply(this, args);
      };
      CanvasRenderingContext2D.prototype.drawImage = function (image, ...rest) {
        if (image.src) window.__images.add(new URL(image.src).search);
        if (this.canvas.id === 'ov') window.__marks.push([image, ...rest]);
        return draw.call(this, image, ...rest);
      }; });
    page.on('pageerror', error => errors.push(error.message)); page.on('request', request => requests.push(new URL(request.url()).pathname + new URL(request.url()).search));
    await page.goto(config.origin + '/');
    const shown = live.value().sessions.find(s => s.name === 'Shown').iconRevision;
    await page.waitForFunction(search => window.__images.has(search), `?id=mac%3Abot%3AShown&v=${shown}`);
    const icons = await page.evaluate(() => window.__ikarus.W.agents.map(a => [a.name, a.icon]));
    assert.deepEqual(icons.map(([name, rev]) => [name, /^[a-f0-9]{12}$/.test(rev)]).sort(), [['Antigravity', false], ['Broken', true], ['Claude Code', false], ['Codex', false], ['Plain', false], ['Shown', true]]);
    await page.waitForFunction(() => window.__ikarus.cs.rest && window.__ikarus.W.agents.every(a => a.vis > .95 && (a.name !== 'Shown' || a.drawn)));
    // only a loaded image is drawn in place of the cloud
    assert.deepEqual(await page.evaluate(() => window.__ikarus.W.agents.filter(a => a.drawn).map(a => a.name)), ['Shown']);
    // Count one frame, including any extra badge, and check the actual bitmaps before scaling.
    const marks = await page.evaluate(() => {
      const {W, cam} = window.__ikarus;
      const portrait = W.agents.find(a => a.name === 'Shown').drawn;
      return window.__marks.map(([mark, left, top, size]) => {
        const agent = W.agents.find(a => {
          const p = a.drawn || cam.project(a.x, a.y, a.z);
          return Math.hypot(left + size / 2 - p.x, top + size / 2 - p.y) < .1;
        });
        if (agent?.bot) return agent.name;
        const ratio = size / (2 * portrait.r);
        const data = mark.getContext('2d').getImageData(0, 0, 96, 96).data;
        const pixel = (x, y) => 4 * (96 * Math.floor(y) + Math.floor(x));
        if (data[pixel(48, 48) + 3] > 40 || data[pixel(18, 18) + 3] > 40) return 'filled background';
        let white = false;
        for (let i = 0; i < data.length; i += 4) {
          const r = data[i], g = data[i + 1], b = data[i + 2];
          if (data[i + 3] < 200 || Math.max(r, g, b) < 180) continue;
          if (Math.max(r, g, b) - Math.min(r, g, b) > 5) return agent?.name + ' coloured at ' + ratio;
          if (Math.min(r, g, b) > 245) white = true;
        }
        if (!white) return 'missing white outline';
        if (Math.abs(ratio - .78) > .001) return 'wrong worker size ' + ratio;
        // Near the tips each ray of the star crosses once. Closer in, its two edges separate.
        const ring = Array.from({length: 180}, (_, i) => {
          const angle = i * Math.PI / 90;
          const j = pixel(48 + 31 * Math.cos(angle), 48 + 31 * Math.sin(angle));
          return data[j + 2] * data[j + 3] / 255 > 150;
        });
        const arms = ring.filter((lit, i) => lit && !ring.at(i - 1)).length;
        const shape = arms === 4 ? 'Gemini' : arms >= 6 && arms <= 9 ? 'OpenAI' : arms > 15 ? 'Claude' : 'unknown';
        return agent?.name + ' ' + shape;
      }).sort();
    });
    assert.deepEqual(marks, ['Antigravity Gemini', 'Claude Code Claude', 'Codex OpenAI', 'Shown']);
    assert.deepEqual([...await page.evaluate(() => [...window.__images])], [`?id=mac%3Abot%3AShown&v=${shown}`]);
    // each image is asked for once, and only for a bot that has one
    assert.deepEqual(requests.filter(url => url.startsWith('/api/icon')).sort(), [`/api/icon?id=mac%3Abot%3ABroken&v=${live.value().sessions.find(s => s.name === 'Broken').iconRevision}`, `/api/icon?id=mac%3Abot%3AShown&v=${shown}`]);
    assert.deepEqual(errors.filter(text => !text.includes('net::ERR_FAILED')), []);
  } finally { await browser?.close(); await server.stop(); await rm(directory, {recursive: true}); }
});

test('the images of eight bots never cover each other and stay readable, on a phone and on a desktop, in every grouping and after a turn', {timeout: 600000}, async () => {
  const directory = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-icons-space-'))), live = new LiveState({host: 'spruce', senders: ['mac'], labels: {mac: 'Mac'}}), config = {host: '', origin: ''}, now = Date.now();
  // Like the collector, list the bots after the workers. The dispatcher has seven bots that report to it.
  const bots = ['Bobbin', 'Emery', 'Beech', 'BIRCH', 'HAZEL', 'OAK', 'KELP', 'Arlo'].map(name => ({id: 'mac:bot:' + name, host: 'mac', name, tool: 'Codex', role: name === 'Bobbin' ? 'dispatcher' : 'bot', status: 'connected', plot: 'bots', icon: small,
    ...(name === 'Bobbin' ? {} : {manager: 'Bobbin', managerHost: 'mac'})}));
  const worker = (host, i) => ({id: `${host}:term-${i}`, host, name: 'w' + i, tool: 'Claude Code', status: 'connected', plot: ['hollow', 'dune', 'oak'][i % 3]});
  // Emery has a crew, so she sits with its plot and leads it.
  const crew = [8, 10].map(i => ({...worker('mac', i), plot: 'hollow', manager: 'Emery', managerHost: 'mac', turn: 'open'}));
  const server = await viewer(directory, live, config);
  let browser;
  try {
    for (const host of ['mac', 'spruce']) await publishSnapshot(directory, {version: SNAPSHOT_VERSION, epoch: host, sequence: 0, aliases: {}, contexts: [], events: [],
      sessions: host === 'mac' ? [...[0, 2, 4, 6].map(i => worker('mac', i)), ...crew, ...bots] : [1, 3, 5].map(i => worker('spruce', i)),
      host: {id: host, status: 'live', sampledAt: new Date(now).toISOString(), sources: {terminals: true, runs: true, inbox: true}}});
    await new Promise(resolve => setTimeout(resolve, 2)); await server.sync();
    browser = await chromium.launch({headless: true});
    for (const [layout, viewport] of [['phone', {width: 390, height: 844}], ['desktop', {width: 1280, height: 800}]]) {
      const page = await browser.newPage({viewport, hasTouch: layout === 'phone'});
      // The page records the circle of each image it draws. The last circle of an image is the one on screen.
      await page.addInitScript(() => { const draw = CanvasRenderingContext2D.prototype.drawImage, text = CanvasRenderingContext2D.prototype.fillText; window.__circles = new Map(); window.__tags = new Map();
        // The page clears its label canvas at the start of each frame, so the tags held are the ones of the last frame.
        const clear = CanvasRenderingContext2D.prototype.clearRect; CanvasRenderingContext2D.prototype.clearRect = function () { window.__tags.clear(); return clear.apply(this, arguments); };
        CanvasRenderingContext2D.prototype.fillText = function (words, x, y) { window.__tags.set(words, [x, y]); return text.apply(this, arguments); };
        // The page softens the rim of each image on a canvas of its own, so the canvas leads back to the loaded image.
        const sources = new Map(); CanvasRenderingContext2D.prototype.drawImage = function (image, x, y, side) { if (image.src) sources.set(this.canvas, image.src); else if (sources.has(image)) window.__circles.set(sources.get(image), [x + side / 2, y + side / 2, side / 2]); return draw.apply(this, arguments); }; });
      await page.goto(config.origin + '/');
      // Software rendering is slow; clear the 3D layer after boot so the 2D icon layout checks run smoothly.
      await page.waitForFunction(() => window.__ikarus?.frames > 0 && window.__ikarus?.R?.gl);
      await page.evaluate(() => { const {R} = window.__ikarus, {gl} = R; R.end = () => { gl.bindFramebuffer(gl.FRAMEBUFFER, null); gl.clear(gl.COLOR_BUFFER_BIT); }; });
      let moved = 0, tagged = 0;
      const check = async where => { let frames = 0; await waitSettled(page, `${layout} ${where}`);
        // Every one of several frames must hold, so one good frame cannot hide a later collision.
        for (let tries = 0; frames < 4; tries++) { assert.ok(tries < 60, `${layout} ${where}: fewer than eight images drawn`);
          await page.evaluate(() => { window.__circles.clear(); window.__tags.clear(); }); await page.waitForTimeout(300);
          // For each image: its circle, where its marker is and where its name tag was drawn.
          const seen = await page.evaluate(() => { const E = window.__ikarus, plots = new Set(E.W.objs.filter(o => o.type === 'project').map(o => o.name.toUpperCase())); return [...window.__circles].map(([src, c]) => { const a = E.W.agents.find(x => x.id === new URL(src).searchParams.get('id')), p = E.cam.project(a.x, a.y, a.z); return {c, marker: [p.x, p.y], below: a.r * p.s * 2 + 6, // a plot label of the same text would hide the tag
            tag: plots.has(a.name) ? null : window.__tags.get(a.name) || null}; }); });
          // The image fills its circle, which is the circle the page keeps apart.
          const circles = seen.map(item => [item.c[0], item.c[1], item.c[2]]); if (circles.length < 8) continue; frames++;
          assert.equal(circles.length, 8, `${layout} ${where}`);
          for (const {c, marker, tag, below} of seen) { moved = Math.max(moved, Math.hypot(c[0] - marker[0], c[1] - marker[1]));
            if (tag) { tagged++; // The tag sits under the image with a dot before the name, or above it when the place under it is taken. Near the screen edge the page shifts it.
              const edge = tag[0] < 60 || tag[0] > viewport.width - 60;
              assert.ok((edge || Math.abs(tag[0] - c[0] - 5) <= 1.5) && (Math.abs(tag[1] - c[1] - below) <= 1.5 || Math.abs(tag[1] - c[1] + below + 10) <= 1.5), `${layout} ${where}: a name tag sits beside the marker, not beside its image`); } }
          for (let i = 0; i < circles.length; i++) for (let j = i + 1; j < circles.length; j++) assert.ok(Math.hypot(circles[i][0] - circles[j][0], circles[i][1] - circles[j][1]) >= circles[i][2] + circles[j][2], `${layout} ${where}: images ${i} and ${j} cover each other`);
          // All images have one size in a frame, and the image is at least 22 px across.
          const sizes = seen.map(item => item.c[2]); assert.ok(Math.max(...sizes) - Math.min(...sizes) < .01, `${layout} ${where}: the images differ in size, ${sizes.map(n => n.toFixed(1))}`);
          assert.ok(Math.min(...sizes) >= 11 - 1e-6, `${layout} ${where}: an image is smaller than 22 px`); } };
      await page.waitForTimeout(2000); await check('Plot');
      for (const grouping of ['Boss', 'Machine', 'Planet']) { await page.getByRole('button', {name: grouping}).click(); await page.waitForTimeout(2000); await check(grouping); }
      // A turned view squeezes the scene, so images that were apart come close.
      const turn = async () => { await page.mouse.move(viewport.width / 2, viewport.height / 2); await page.mouse.down(); await page.mouse.move(viewport.width / 2, viewport.height / 2 - 150, {steps: 10}); await page.mouse.up(); await page.waitForTimeout(1500); };
      await turn(); await check('Plot after a turn');
      // On a phone, zooming out packs the scene further. The phone is the crowded screen, so it gets the extra steps.
      if (layout === 'phone') { await page.mouse.wheel(0, 700); await page.waitForTimeout(1500); await check('Plot after a zoom out'); await page.mouse.wheel(0, -700); await page.waitForTimeout(1500); }
      assert.ok(tagged > 0, `${layout}: no name tag was drawn`);
      // A tap lands on an image where it is drawn. The test holds each image in turn at the emptiest place on the screen, far from every marker, so only the drawn place can answer the tap.
      // The drawing must leave the bar's own progress memory alone, which the world keeps in another field of the same bot.
      const progress = await page.evaluate(() => { const E = window.__ikarus, a = E.W.agents.find(x => x.icon); a.shown = .5; return a.id; });
      await page.waitForTimeout(300);
      assert.equal(await page.evaluate(id => window.__ikarus.W.agents.find(x => x.id === id).shown, progress), .5, `${layout}: the drawing overwrote the progress a bot holds`);
      await page.evaluate(() => { window.__ikarus.cs.auto = false; });
      for (const bot of bots) {
        assert.ok(await page.evaluate(id => Number.isFinite(window.__ikarus.W.agents.find(x => x.id === id).drawn?.x), bot.id), `${layout}: ${bot.name} has no drawn place`);
        const at = await page.evaluate(id => { const E = window.__ikarus, a = E.W.agents.find(x => x.id === id), marks = E.W.objs.filter(o => o.vis > .5).map(o => ({p: E.cam.project(o.x, o.y, o.z), r: o.r})).filter(m => m.p);
          const y0 = Math.max(120, Math.ceil(document.getElementById('top').getBoundingClientRect().bottom) + 8), y1 = Math.min(innerHeight - 140, Math.floor(document.getElementById('bottom').getBoundingClientRect().top) - 8);
          let best = null; for (let x = 30; x < innerWidth - 30; x += 15) for (let y = y0; y < y1; y += 15) {
            const room = Math.min(...marks.map(m => Math.hypot(m.p.x - x, m.p.y - y) / Math.max(26, m.r * m.p.s * 1.2))); if (!best || room > best.room) best = {x, y, room}; }
          Object.defineProperty(a, 'drawn', {get: () => ({x: best.x, y: best.y}), set() {}, configurable: true}); return best; }, bot.id);
        assert.ok(at.room > 1.5, `${layout}: no empty place for the tap on ${bot.name}`);
        await page.mouse.click(at.x, at.y); await page.waitForTimeout(100);
        const picked = await page.evaluate(id => { delete window.__ikarus.W.agents.find(x => x.id === id).drawn; return window.__ikarus.W.sel?.id; }, bot.id);
        assert.equal(picked, bot.id, `${layout}: a tap on the drawn image of ${bot.name} picked another bot`);
        await page.keyboard.press('Escape'); await page.waitForTimeout(300);
      }
      assert.ok(moved < 60, `${layout}: an image moved ${moved.toFixed(1)} px off its marker`);
      await page.close();
    }
  } finally { await browser?.close(); await server.stop(); await rm(directory, {recursive: true}); }
});
