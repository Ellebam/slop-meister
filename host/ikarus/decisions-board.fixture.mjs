// Test only, never in the release list: a stand-in for the decision board and one Ikarus page beside it.
// The stand-in speaks the data routes of Slopmeister's docs/board-data.md. It can drift from the real board, so decisions-real-board.test.mjs runs the real one.
import assert from 'node:assert/strict';
import http from 'node:http';
import {copyFile, mkdir, mkdtemp, rm, realpath, writeFile} from 'node:fs/promises';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {fileURLToPath, pathToFileURL} from 'node:url';
import {chromium} from '../node_modules/@playwright/test/index.mjs';
import {publish as publishState, viewer} from '../../fixtures/ikarus/viewer.mjs';
import {LiveState} from './live-state.mjs';
import {publishSnapshot, SNAPSHOT_VERSION} from './snapshot.mjs';
import {releaseManifest, runtimeFiles} from './release.mjs';

// One open question in the shape the board sends. All data is invented.
export const question = (number, extra = {}) => ({number, token: 'token-' + number, run: 'run_' + String(number).padStart(6, '0'), environment: 'mac', plot: 'fixture', title: 'Question ' + number,
  context: '', recommendation: '', options: [], input: {type: 'single'}, table: null, actions: null, approve_all: false, images: [], posted: 1796342400 + number, ...extra});

const listen = (server, port = 0) => new Promise(resolve => server.listen(port, '127.0.0.1', resolve));
const shut = server => { server.closeAllConnections(); return new Promise(resolve => server.close(resolve)); };

// `origins` are the Ikarus addresses that may read and send. `requests` holds every request the board saw, `answers` the stored form body of each answered question.
// `open` holds the open questions by number, and `closed` the outcome that the board gives for a question that left them: taken or removed. Without one it says gone. `refuse` holds the reason of one 400 reply for a question.
export async function standInBoard(questions, origins = []) {
  const open = new Map(questions.map(q => [q.number, q])), closed = new Map(), refuse = new Map(), requests = [], answers = new Map();
  const server = http.createServer(async (req, res) => {
    let body = ''; for await (const chunk of req) body += chunk;
    requests.push({method: req.method, path: req.url, type: req.headers['content-type'] ?? '', body});
    const reply = (status, value, allow = true) => { res.writeHead(status, {'Content-Type': 'application/json', 'Cache-Control': 'no-store', ...(allow && {'Access-Control-Allow-Origin': req.headers.origin})}); res.end(JSON.stringify(value)); };
    // a refused origin learns nothing: no allow header, so the page sees a network error
    if (!origins.includes(req.headers.origin)) return reply(403, {error: 'this board answers its operator only'}, false);
    // The list names each screenshot without its data, and the image route gives one data at a time, as the real board does.
    if (req.method === 'GET' && req.url === '/api/questions') return reply(200, {device: 'mac', questions: [...open.values()].sort((a, b) => b.posted - a.posted).map(q => ({...q, images: (q.images ?? []).map(({data, ...shown}) => shown)}))});
    const shot = /^\/api\/image\/(\d+)\/(\d+)$/.exec(req.url), image = shot && open.get(Number(shot[1]))?.images?.find(i => i.position === Number(shot[2]));
    if (req.method === 'GET' && shot) return image ? reply(200, {number: Number(shot[1]), position: image.position, type: image.type, data: image.data}) : reply(404, {error: 'no such image on an open question'});
    const match = /^\/api\/(answer|remove)\/(\d+)$/.exec(req.url);
    if (req.method !== 'POST' || !match) return reply(404, {error: 'not found'});
    const number = Number(match[2]), asked = open.get(number);
    if (!asked) return reply(200, {number, outcome: closed.get(number) ?? 'gone'});
    if (refuse.has(number)) { const error = refuse.get(number); refuse.delete(number); return reply(400, {number, error}); }
    if (new URLSearchParams(body).get('token') !== asked.token) return reply(400, {number, error: 'this form is out of date, reload the board'});
    open.delete(number); answers.set(number, match[1] === 'remove' ? 'removed' : body);
    reply(200, {number, outcome: 'stored'});
  });
  await listen(server);
  return {origin: `http://127.0.0.1:${server.address().port}`, origins, requests, answers, open, closed, refuse, stop: () => shut(server)};
}

// One installed release of this checkout for each revision. `servers` has the createServer of each one, which serves the files and the version of its own directory.
export async function installReleases(...revisions) {
  const parent = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-releases-'))), servers = [];
  for (const revision of revisions) {
    const directory = join(parent, revision); await mkdir(directory);
    for (const name of runtimeFiles) await copyFile(fileURLToPath(new URL(name, import.meta.url)), join(directory, name));
    await writeFile(join(directory, 'REVISION'), revision + '\n'); await writeFile(join(directory, 'MANIFEST.json'), JSON.stringify(await releaseManifest(directory, revision)));
    servers.push((await import(pathToFileURL(join(directory, 'server.mjs')).href)).createServer);
  }
  return {servers, remove: () => rm(parent, {recursive: true})};
}

export const launchBrowser = () => chromium.launch({headless: true});

// The real Ikarus server with one synthetic session on `host` (plus optional `sessions` and `extraHosts`), and the Run `aliases` of the feed. Set `config.board` before `open`. `asked` holds every request the page sent to the Ikarus address. `create` is the createServer of an installed release, and `swap` puts the server of another one on the same address. `publish` replaces the sessions on `host`.
export async function startIkarus({host = 'mac', aliases = {}, sessions = [], contexts = [], extraHosts = [], browser = null, create = null} = {}) {
  const directory = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-decisions-'))), live = new LiveState({host: 'spruce', senders: ['mac'], labels: {mac: 'Mac'}}), config = {host: '', origin: '', board: ''}, asked = [], errors = [];
  const make = from => from(() => live.value(), config, id => live.icon(id)); let server, board = '';
  if (create) {
    server = make(create);
    await listen(server);
    config.host = `127.0.0.1:${server.address().port}`; config.origin = `http://${config.host}`;
  } else server = await viewer(directory, live, config);
  const close = async () => {
    if (!create) return server.stop();
    server.closeStreams(); await shut(server);
  };
  const restart = async () => {
    await close();
    board = config.board;
    await publish();
    server = await viewer(directory, live, config, Number(new URL(config.origin).port));
  };
  let sequence = 0, fleet = [{id: host + ':term-fixture', host, name: 'fixture', tool: 'Claude Code', status: 'connected', plot: 'fixture', turn: 'asks'}, ...sessions];
  async function publish() {
    await publishState(directory, {version: SNAPSHOT_VERSION, epoch: 'decisions', sequence, aliases, contexts, events: [],
      sessions: fleet,
      host: {id: host, status: 'live', sampledAt: new Date().toISOString(), sources: {terminals: true, runs: true, inbox: true}}});
    for (const extra of extraHosts) {
      await publishSnapshot(directory, {version: SNAPSHOT_VERSION, epoch: 'decisions-' + extra.host, sequence, aliases: extra.aliases ?? {}, contexts: [], events: [],
        sessions: extra.sessions ?? [],
        host: {id: extra.host, status: 'live', sampledAt: new Date().toISOString(), sources: {terminals: true, runs: true, inbox: true}}});
    }
    sequence++;
  }
  const read = async () => { await new Promise(resolve => setTimeout(resolve, 2)); if (create) { await live.read(directory); server.broadcast(); } else await server.sync(); };
  const change = async next => { fleet = next; await publish(); await read(); };
  await change(fleet);
  const swap = async from => { server.closeStreams(); await shut(server); server = make(from); await listen(server, Number(new URL(config.origin).port)); };
  let owned; const browserContexts = [];
  async function open(viewport = {width: 1440, height: 900}) {
    if (!create && board !== config.board) await restart();
    if (!browser) owned = browser = await launchBrowser();
    const context = await browser.newContext({viewport, hasTouch: viewport.width < 720, reducedMotion: 'reduce'}); browserContexts.push(context);
    const page = await context.newPage(); page.setDefaultTimeout(60000);
    page.on('pageerror', error => errors.push(error.message)); page.on('console', message => { if (message.type() === 'error') errors.push(message.text()); });
    page.on('request', request => { if (request.url().startsWith(config.origin)) asked.push({method: request.method(), url: request.url(), body: request.postData() ?? ''}); });
    await page.goto(config.origin + '/');
    await page.waitForFunction(() => window.__ikarus?.frames > 10);
    await clearSoftware3d(page);
    return page;
  }
  const stop = async () => { for (const c of browserContexts) await c.close(); await owned?.close(); await close(); await rm(directory, {recursive: true}); };
  return {origin: config.origin, config, asked, errors, open, stop, swap, restart, publish: change, get server() { return server; }};
}

// A small fleet with four bots, and the waits for a page that draws it.
const BOT_PNG = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==';
const bot = (host, name, extra = {}) => ({id: `${host}:bot:${name}`, host, name, tool: 'Claude Code', role: 'bot', status: 'connected', plot: 'bots', turn: 'open', manager: 'Bobbin', managerHost: host, icon: BOT_PNG, ...extra});
const worker = (host, name, plot, manager, extra = {}) => ({id: `${host}:term-${name}`, host, name, tool: 'Claude Code', status: 'connected', plot, turn: 'open', manager, managerHost: host, ...extra});

export const FLEET = [
  bot('mac', 'Bobbin', {role: 'dispatcher', manager: undefined, managerHost: undefined}),
  bot('mac', 'Arlo'), bot('mac', 'Emery'), bot('mac', 'Kim'),
  worker('mac', 'hs-0', 'hollow', 'Arlo'), worker('mac', 'sm-0', 'hazel', 'Arlo'),
  worker('mac', 'em-0', 'self', 'Emery'), worker('mac', 'ask-0', 'kelp', undefined, {turn: 'approval'}),
  worker('mac', 'ag-free', 'garden', undefined, {tool: 'Antigravity', projectId: 'mac:project:garden', turn: 'quiet'}),
];
export const CONTEXTS = [{id: 'mac:project:garden', kind: 'project', name: 'garden', parent: 'mac', agents: ['mac:term-ag-free']}];
export const BOTS = ['Bobbin', 'Arlo', 'Emery', 'Kim'];

export async function clearSoftware3d(page) {
  await page.waitForFunction(() => window.__ikarus?.frames > 2, null, {timeout: 60000});
  // Software WebGL at 3x DPR slows headless CI; clear 3D pass after proving WebGL boot while keeping 2D labels/icons/layout live.
  await page.evaluate(() => { const {R} = window.__ikarus, {gl} = R; R.end = () => { gl.bindFramebuffer(gl.FRAMEBUFFER, null); gl.clear(gl.COLOR_BUFFER_BIT); }; });
}

export async function waitSettled(page, minBots = BOTS.length) {
  await page.waitForFunction(n => {
    const E = window.__ikarus;
    return E && E.frames > 5 && E.W.agents.filter(a => a.bot && a.vis > 0.5 && a.drawn).length >= n && !E.cs.home;
  }, minBots, {timeout: 60000});
}

// A tap of the test browser returns before the page has handled the click that follows it. This waits for that click.
export async function tapped(page, tap) {
  await page.evaluate(() => { window.clicked = new Promise(done => { addEventListener('click', () => setTimeout(done, 0, true), {once: true, capture: true}); setTimeout(done, 10000, false); }); });
  await tap(); if (!await page.evaluate(() => window.clicked)) throw Error('The tap was no click');
}

// The camera has taken the shift of the open panels and has drawn ten more frames without a move. It starts to count after the call, so an input just before it counts too.
// With an agent in focus the camera goes along with its orbit, so there only the turn, the zoom and the shift stand still.
export async function cameraStill(page) {
  await page.evaluate(() => { window.still = null; });
  await page.waitForFunction(() => {
    const E = window.__ikarus, {cam, cs, W} = E, view = ['yaw', 'pitch', 'dist', 'ox', 'oy', ...(W.sel && !cs.free ? [] : ['tx', 'ty', 'tz'])].map(k => cam[k].toFixed(3)).join(' ');
    if (window.still?.view !== view) window.still = {view, frame: E.frames};
    return !cs.home && Math.abs(cam.ox - (cs.m.l - cs.m.r) / cam.w) < 1e-3 && Math.abs(cam.oy - (cs.m.b - cs.m.t) / cam.h) < 1e-3 && E.frames >= window.still.frame + 10;
  });
}

// For decisions-reload.test.mjs and decisions-release.test.mjs, which are two files so that each stays far below the limit of the runner.
export const QUESTIONS = [question(7, {title: 'Which day for the release?', options: ['Tuesday', 'Thursday']}), question(9, {title: 'Keep the old route?', options: ['Keep', 'Drop']})];

// The page reads the release of the server on each new connection. `mode` decides one reply: 'abort' fails it, 'broken' sends each of the WRONG replies in turn,
// 'once' lets one reply through and fails the next ones, 'gate' holds it until `release` is called, 'late' lets one reply come while the page is busy for 7 s, and '' lets it through.
export const NEW = 'a'.repeat(40), NEXT = 'b'.repeat(40);
// files that do not match the release, a release that is no text, and an error with a good body
const content = 'b'.repeat(64);
export const WRONG = [{json: {revision: NEXT, content, integrity: false}}, {json: {revision: [NEXT], content, integrity: true}}, {status: 503, json: {revision: NEXT, content, integrity: true}}];
export async function releasePage(ikarus, page) {
  const V = {mode: '', failed: 0, read: 0, gated: 0, loads: 0, busy: null, release: () => {}};
  page.on('load', () => { V.loads += 1; });
  await page.route('**/api/version', async route => {
    if (V.mode === 'abort') { V.failed += 1; return route.abort(); }
    if (V.mode === 'broken') return route.fulfill(WRONG[V.failed++ % WRONG.length]);
    if (V.mode === 'once') V.mode = 'abort';
    if (V.mode === 'late') { V.mode = ''; V.busy = page.evaluate(() => { for (const end = performance.now() + 7000; performance.now() < end;); }); await page.waitForTimeout(1000); }
    if (V.mode === 'gate') { V.gated += 1; await new Promise(resolve => { V.release = resolve; }); }
    await route.continue(); V.read += 1;
  });
  // the server cycle of a busy fleet: each message of the feed lets the page read again
  const beat = setInterval(() => ikarus.server.broadcast(), 300);
  V.until = async (check, label) => { for (const end = Date.now() + 40000; !check();) { assert.ok(Date.now() < end, label); await page.waitForTimeout(100); } };
  V.settled = () => page.waitForTimeout(3500); // longer than the wait for a pause in typing and one more look
  V.stop = () => clearInterval(beat);
  return V;
}
