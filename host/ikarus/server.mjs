import http from 'node:http';
import {readFile, realpath} from 'node:fs/promises';
import {fileURLToPath} from 'node:url';
import {LiveState} from './live-state.mjs';
import {isHost, localHost, hostLabels} from './snapshot.mjs';
import {join} from 'node:path';
import {homedir} from 'node:os';
import {releaseVersion} from './release.mjs';
import {PALETTE} from './frames.mjs';

export const PORT = 8790;
const root = new URL('./', import.meta.url);
export const assets = new Map([['/', ['index.html', 'text/html']], ...['app.mjs','camera.mjs','cloud.mjs','fling.mjs','routes.mjs','ui.mjs','ui-state.mjs','card.mjs','sheets.mjs','board.mjs','labels.mjs','pick.mjs','platform.mjs','rings.mjs','draw.mjs','icons.mjs','frames.mjs','gl.mjs','theme.mjs','sim.mjs','world.mjs','world-text.mjs','demo.mjs','decisions.mjs','decisions-api.mjs','decisions-form.mjs','decisions-keys.mjs','decisions-md.mjs','decisions-view.mjs'].map(f => [`/${f}`, [f,'text/javascript']]), ...['style.css','decisions.css'].map(f => [`/${f}`, [f,'text/css']])]);
function site(origin, hosted) {
  const url = new URL(origin);
  if (url.origin !== origin || url.username || url.password) throw Error('Invalid origin');
  if (hosted && url.protocol !== 'https:') throw Error('Hosting requires HTTPS');
  return {origin, host: url.host};
}
function configuredPort(env = process.env) {
  if (env.IKARUS_PORT === undefined || env.IKARUS_PORT === '') return PORT;
  const port = Number(env.IKARUS_PORT);
  if (!Number.isInteger(port) || port < 1 || port > 65535) throw Error('Invalid port');
  return port;
}
export function senderList(env = process.env) {
  const senders = env.IKARUS_SENDERS ? env.IKARUS_SENDERS.split(',') : [];
  if (!senders.every(isHost)) throw Error('Invalid IKARUS_SENDERS');
  return senders;
}
const record = value => value !== null && typeof value === 'object' && !Array.isArray(value);
const BOT = /^[A-Za-z][A-Za-z0-9_-]{0,63}$/, PROJECT = /^[a-z0-9][a-z0-9._-]{0,63}$/;
// IKARUS_COLOURS gives a bot its own palette slot, by lowercase name. IKARUS_OVERSEES lists the two or more different projects a bot holds together, by bot name. Both are compact JSON, and without them the page has neither.
export function botTables(env = process.env) {
  const colours = env.IKARUS_COLOURS ? JSON.parse(env.IKARUS_COLOURS) : {}, oversees = env.IKARUS_OVERSEES ? JSON.parse(env.IKARUS_OVERSEES) : {};
  if (!record(colours) || !Object.entries(colours).every(([name, slot]) => BOT.test(name) && name === name.toLowerCase() && Number.isInteger(slot) && slot >= 0 && slot < PALETTE.length)) throw Error('Invalid IKARUS_COLOURS');
  if (!record(oversees) || !Object.entries(oversees).every(([name, projects]) => BOT.test(name) && Array.isArray(projects) && projects.length >= 2 && projects.length <= 20 && new Set(projects).size === projects.length && projects.every(item => typeof item === 'string' && PROJECT.test(item)))) throw Error('Invalid IKARUS_OVERSEES');
  return {colours, oversees};
}
// IKARUS_PLANETS gives a planet the name that a person reads, by its key. The key stays the name in every other place. Two planets that read the same are refused, in capitals too, because the map writes capitals.
export function planetNames(env = process.env) {
  const wrong = why => Error('Invalid IKARUS_PLANETS: ' + why);
  let names; try { names = JSON.parse(env.IKARUS_PLANETS || '{}'); } catch { names = null; }
  if (!record(names)) throw wrong('it is no JSON object from planet key to display name.');
  const seen = new Map(), all = Object.entries(names).sort(([a], [b]) => a < b ? -1 : 1);
  for (const [key, name] of all) {
    if (!PROJECT.test(key)) throw wrong(`${JSON.stringify(key)} is no planet key.`);
    if (typeof name !== 'string' || name !== name.trim() || !/^\P{C}{1,40}$/u.test(name)) throw wrong(`the display name of planet "${key}" must have 1 to 40 visible characters and no space at its ends.`);
    const same = name.toLowerCase().toUpperCase().toLowerCase(), first = seen.get(same);
    if (first) throw wrong(`the planets "${first}" and "${key}" have the same display name "${name}".`);
    if (same !== key && Object.hasOwn(names, same)) throw wrong(`the display name "${name}" of planet "${key}" is the key of the planet "${same}".`);
    seen.set(same, key);
  }
  return names;
}
// The service name is a second variable, not a list in IKARUS_ORIGIN, so a prior release still starts after a rollback.
export function configuration(env = process.env) {
  const port = configuredPort(env);
  const aliases = env.IKARUS_SERVICE_ORIGIN ? [site(env.IKARUS_SERVICE_ORIGIN, true)] : [], hosted = Boolean(env.IKARUS_ORIGIN);
  // IKARUS_BOARD_ORIGIN names the decision board. Without it the page has no Decisions, so a prior release still starts after a rollback.
  return {...site(env.IKARUS_ORIGIN || `http://127.0.0.1:${port}`, hosted), port, aliases, board: env.IKARUS_BOARD_ORIGIN ? site(env.IKARUS_BOARD_ORIGIN, hosted).origin : '', ...botTables(env), planets: planetNames(env)};
}
// Funnel can be switched on after the deploy checked for it, so every request refuses its marker too.
export function allowed(req, config = configuration({})) {
  const sites = [config, ...(config.aliases ?? [])], port = config.port ?? PORT;
  return !req.headers['tailscale-funnel-request'] && [...sites.map(entry => entry.host), `127.0.0.1:${port}`].includes(req.headers.host) &&
    (!req.headers.origin || sites.some(entry => entry.origin === req.headers.origin)) &&
    (!['cross-site','same-site'].includes(req.headers['sec-fetch-site']) ||
      req.headers['sec-fetch-mode'] === 'navigate' && req.headers['sec-fetch-dest'] === 'document' && req.url.split('?')[0] === '/');
}

// One frame of the stream: full state on connect/structural changes, or lightweight event deltas for ?delta=1 clients.
const frame = (state, last) => `event: state\ndata: ${JSON.stringify(last === null ? state : {...state, events: state.events.filter(event => !(event.sequence <= last))})}\n\n`;
const deltaFrame = (state, last) => {
  const events = state.events.filter(event => !(event.sequence <= last));
  return events.length ? `event: events\ndata: ${JSON.stringify({events, sequence: state.sequence, sampledAt: state.sampledAt})}\n\n` : 'event: ping\ndata: {}\n\n';
};
// Structural state signature ignores timestamps, resources and read counters so normal event-bearing snapshots qualify for delta frames.
const structureOf = state => JSON.stringify([state.sessions, state.contexts, state.aliases, state.gap,
  Array.isArray(state.hosts) ? state.hosts.map(({sampledAt: _s, inventoryAt: _i, resources: _r, activity: _a, ...rest}) => rest) : []]);
const top = state => Number.isSafeInteger(state.sequence) ? state.sequence : 0;

export function createServer(snapshot, config = configuration({}), icon = () => null) {
  const streams = new Map();
  let version=null,versionAt=0;
  const server = http.createServer(async (req, res) => {
    res.setHeader('Cache-Control', 'no-store');
    res.setHeader('X-Content-Type-Options', 'nosniff');
    res.setHeader('Referrer-Policy', 'no-referrer');
    res.setHeader('Cross-Origin-Resource-Policy', 'same-origin');
    // The page itself reads and answers the decision board, so the board is the one other address it may connect to. This server stays read-only.
    res.setHeader('Content-Security-Policy', `default-src 'self'; script-src 'self'; style-src 'self'; connect-src 'self'${config.board ? ' ' + config.board : ''}; img-src 'self' data:; frame-ancestors 'none'; base-uri 'none'; form-action 'none'`);
    if (!allowed(req, config)) { res.writeHead(403); res.end('Same-origin access only'); return; }
    if (req.method !== 'GET') { res.writeHead(405); res.end('Read only'); return; }
    const [path, query = ''] = req.url.split('?');
    if (path === '/api/icon') {
      // The revision in the address makes a changed image a new address. Only a bot session has an icon.
      const found = icon(new URLSearchParams(query).get('id') ?? '');
      if (!found) { res.writeHead(404); res.end('Not found'); return; }
      res.setHeader('Content-Type', 'image/png'); res.end(found.png); return;
    }
    if (path === '/api/version') {
      if(!version||Date.now()-versionAt>5000){versionAt=Date.now();version=releaseVersion(fileURLToPath(root)).then(value=>({...value,checkedAt:new Date(versionAt).toISOString()}));}
      res.setHeader('Content-Type', 'application/json');
      res.end(JSON.stringify(await version)); return;
    }
    if (path === '/api/config') {
      res.setHeader('Content-Type', 'application/json'); res.end(JSON.stringify({board: config.board || null, colours: config.colours ?? {}, oversees: config.oversees ?? {}, ...Object.keys(config.planets ?? {}).length && {planets: config.planets}})); return;
    }
    if (path === '/api/events') {
      if (streams.size >= 10) { res.writeHead(503, {'Retry-After': '5'}); res.end('Stream capacity'); return; }
      res.writeHead(200, {'Content-Type': 'text/event-stream', Connection: 'keep-alive', 'X-Accel-Buffering': 'no'});
      const state = snapshot(), delta = new URLSearchParams(query).get('delta') === '1';
      const entry = {blocked: 0, last: top(state), delta, struct: delta ? structureOf(state) : ''};
      streams.set(res, entry); req.on('close', () => streams.delete(res));
      res.on('drain', () => { entry.blocked = 0; });
      if(!res.write(frame(state, null)))entry.blocked = Date.now(); return;
    }
    if (path === '/api/state') {
      res.setHeader('Content-Type','application/json'); res.end(JSON.stringify(snapshot())); return;
    }
    const asset = assets.get(path);
    if (!asset) { res.writeHead(404); res.end('Not found'); return; }
    try {
      const content = await readFile(new URL(asset[0], root));
      res.setHeader('Content-Type', `${asset[1]}; charset=utf-8`); res.end(content);
    } catch { res.writeHead(500); res.end('Asset unavailable'); }
  });
  server.broadcast = () => {
    const state = snapshot(), frames = new Map(), deltas = new Map();
    let struct = null;
    for (const [stream, entry] of streams) {
      // A blocked stream keeps its place. It gets what it missed when it drains.
      if (stream.writableNeedDrain) {
        if (entry.blocked && Date.now()-entry.blocked>2000) {streams.delete(stream);stream.destroy();}
        continue;
      }
      let body;
      if (entry.delta) {
        struct ??= structureOf(state);
        if (entry.struct === struct) {
          if (!deltas.has(entry.last)) deltas.set(entry.last, deltaFrame(state, entry.last));
          body = deltas.get(entry.last);
        } else {
          if (!frames.has(entry.last)) frames.set(entry.last, frame(state, entry.last));
          body = frames.get(entry.last);
          entry.struct = struct;
        }
      } else {
        if (!frames.has(entry.last)) frames.set(entry.last, frame(state, entry.last));
        body = frames.get(entry.last);
      }
      entry.last = top(state);
      if(!stream.write(body))entry.blocked = Date.now();
    }
  };
  server.heartbeat = () => {for(const [stream] of streams)if(!stream.writableNeedDrain)stream.write('event: ping\ndata: {}\n\n');};
  server.closeStreams = () => { for (const [stream] of streams) stream.end(); streams.clear(); };
  return server;
}

const entry = process.argv[1] ? await realpath(process.argv[1]).catch(() => '') : '';
if (entry === await realpath(fileURLToPath(import.meta.url))) {
  // IKARUS_SENDERS names every host that may send, as the deploy admits them. Empty means this host alone.
  const live = new LiveState({host: localHost(), senders: senderList(), labels: hostLabels()});
  const directory = process.env.IKARUS_STATE_DIR || join(homedir(), '.local/state/ikarus');
  const config = configuration();
  const server = createServer(() => live.value(), config, id => live.icon(id));
  let version=-1,lastSent=0;
  const cycle = async () => {await live.read(directory);
    if(live.version!==version){server.broadcast();version=live.version;lastSent=Date.now();}
    else if(Date.now()-lastSent>15000){server.heartbeat();lastSent=Date.now();}
    setTimeout(cycle,1000).unref();};
  server.requestTimeout = 5000; server.headersTimeout = 5000; server.maxConnections = 20;
  server.listen(config.port, '127.0.0.1', () => {
    console.log('Ikarus viewer started on loopback');
    cycle();
  });
}
