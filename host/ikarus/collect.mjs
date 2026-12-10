import {cpus, freemem, totalmem, loadavg, homedir} from 'node:os';
import {readFile, open, rename, mkdir, realpath,unlink,stat} from 'node:fs/promises';
import {constants} from 'node:fs';
import {randomUUID} from 'node:crypto';
import {join} from 'node:path';
import {setTimeout as delay} from 'node:timers/promises';
import {fileURLToPath} from 'node:url';
import {readHost, sourceReader, dispatcherName} from './source.mjs';
import {validateSnapshot, publishSnapshot, SNAPSHOT_VERSION, SNAPSHOT_LIMIT, SESSION_LIMIT, localHost, hostLabel, hostLabels} from './snapshot.mjs';
import {CURSOR_AGE, EVENT_LIMIT, READ_LIMIT} from './native-reader.mjs';
import {readProgress, readFinished, finishedFor, INTERVAL, RUN_LIMIT, KEEP, HISTORY_INTERVAL} from './progress.mjs';
import {joinProgress, compareInventory} from './facts.mjs';
import {PLOT} from './metadata.mjs';
import {createSender, sending, sendTarget} from './send.mjs';

export function contextObjects(sessions, events, host,vaultObserved=false,labels=hostLabels()) {
  const objects = new Map();
  const add = (id, kind, name, parent, agent) => {
    if (!objects.has(id)) objects.set(id, {id, host, kind, name, parent, agents: []});
    const item = objects.get(id); if (agent && !item.agents.includes(agent)) item.agents.push(agent);
  };
  for (const session of sessions) {
    session.workspaceId = `${session.id}:workspace`;
    if (session.projectKey) { session.projectId = `${host}:project:${session.projectKey}`;
      add(session.projectId, 'project', session.project, host, session.id); }
    for (const repository of session.repositories || []) add(`${host}:project:${repository.key}`, 'project', repository.name, host, session.id);
    if (PLOT.test(session.plot || '') && session.plot !== 'unknown') {
      session.plotId = `${host}:plot:${session.plot}`; add(session.plotId, 'plot', session.plot, host, session.id);
    }
    add(session.workspaceId, 'workspace', session.name, session.projectId || session.plotId || host, session.id);
  }
  add(`${host}:vault`, 'vault', `${hostLabel(host, labels)} vault`, host);
  objects.get(`${host}:vault`).availability=vaultObserved?'observed':'unavailable';
  for (const event of events) if (event.receiver === `${host}:vault`) objects.get(event.receiver).agents.push(event.sender);
  for (const kind of ['web', 'mcp']) {
    const related = events.filter(event => event.receiver === `${host}:tool:${kind}`);
    if (related.length) for (const event of related) add(event.receiver, 'tool', kind === 'web' ? 'Web' : 'External tool service', host, event.sender);
  }
  return [...objects.values()].slice(0, 200).map(item => ({...item, agents: [...new Set(item.agents)].slice(0, 200)}));
}

export function hostResources(previous) {
  const times = cpus().reduce((sum, cpu) => ({idle: sum.idle + cpu.times.idle,
    total: sum.total + Object.values(cpu.times).reduce((a, b) => a + b, 0)}), {idle: 0, total: 0});
  const delta = times.total - (previous?.total ?? times.total);
  return {sample: times, resources: {cpuPercent: delta > 0 ? Math.max(0, Math.min(100,
    100 * (1 - (times.idle - previous.idle) / delta))) : null,
    memoryUsed: totalmem() - freemem(), memoryTotal: totalmem(), load: loadavg()}};
}

export async function collectOnce(host, previous = {}, options = {}) {
  const budget = options.budget ?? {remaining: READ_LIMIT};
  const started = Date.now(), vault=options.vault||process.env.SLOPMEISTER_VAULT||join(homedir(),'.slopmeister/vault');
  const result = await readHost(host, previous.cursors || {}, {...options,vault,budget,
    metadataCache:Object.hasOwn(options,'metadataCache')?options.metadataCache:previous.metadataCache});
  // A missing or partial inventory cannot discard the reader's place in a native file.
  if (!result.inventoryComplete || result.host.activity.unavailable > 0) {
    const retained = new Map(Object.entries(previous.cursors || {}));
    for (const [id, cursor] of Object.entries(result.cursors)) { retained.delete(id); retained.set(id, cursor); }
    result.cursors = Object.fromEntries([...retained].slice(-200));
  }
  const progress = options.progressFor ? options.progressFor(result) : await readProgress(previous.progress, options.progress);
  joinProgress(result.sessions, progress.rows);
  const history = options.finishedFor ? null : await readFinished(previous.history, {...options.progress, elapsed: Date.now() - started});
  const finished = options.finishedFor ? options.finishedFor(result) : finishedFor(history, result, Date.now());
  const sample = hostResources(previous.cpu), now = Date.now();
  const changes = compareInventory(previous.inventory, result.sessions, result.events, result.inventoryComplete, host, now);
  const reset = !previous.at || now < previous.at || now - previous.at > CURSOR_AGE;
  const vaultObserved=(await stat(vault).catch(()=>null))?.isDirectory()===true;
  const contexts = contextObjects(result.sessions, result.events, host,vaultObserved);
  const revision=(await readFile(new URL('./REVISION',import.meta.url),'utf8').catch(()=>'' )).trim();
  const nativeKinds = new Set(['command', 'vault read', 'vault edit', 'file read', 'file edit', 'external tool', 'model call', 'subagent', 'tool']);
  const messageIds = result.events.filter(event => !nativeKinds.has(event.kind)).map(event => event.id);
  const knownMessages = new Set(previous.messageIds || []);
  const messageGap=messageIds.length===100&&knownMessages.size>0&&!messageIds.some(id=>knownMessages.has(id));
  const freshEvents = result.events.filter(event => nativeKinds.has(event.kind) || !knownMessages.has(event.id));
  // Bots join after the terminal checks. Terminals keep their place under the shared session cap.
  const bots = (result.bots || []).slice(0, Math.max(0, SESSION_LIMIT - result.sessions.length));
  // A pause starts a new epoch and marks a gap. The events it left behind are still sent: the reader kept its place.
  const value = validateSnapshot({version: SNAPSHOT_VERSION, epoch: reset ? randomUUID() : previous.epoch,
    sequence: reset ? 0 : previous.sequence + 1, ...result, sessions: [...result.sessions, ...bots], contexts,
    events: [...freshEvents, ...changes.events], host: {...result.host, truncated: result.host.truncated || bots.length < (result.bots || []).length, resources: sample.resources, progress: {status: progress.status, sessions: progress.rows.length}, finished,revision:/^[a-f0-9]{40}$/.test(revision)?revision:'unreleased',
      gap: reset || messageGap || result.host.activity.gaps > 0 || result.host.activity.dropped > 0}}, host);
  // An icon is decoration. It gives way before any event does.
  if (Buffer.byteLength(JSON.stringify(value)) > SNAPSHOT_LIMIT) for (const session of value.sessions) { delete session.icon; delete session.iconRevision; }
  if (Buffer.byteLength(JSON.stringify(value)) > SNAPSHOT_LIMIT) {
    const limit = options.nativeEvents ?? EVENT_LIMIT;
    if (limit <= 1) throw Error('Snapshot byte limit');
    // Re-read from the committed cursor. Never discard events to make a transport batch fit.
    return collectOnce(host, previous, {...options, budget, nativeEvents: Math.max(1, Math.floor(limit / 2)),
      metadataCache: result.metadataCache, progressFor: options.progressFor ?? (() => progress), finishedFor: options.finishedFor ?? (() => finished)});
  }
  return {snapshot: value, cursor: {at: now, epoch: value.epoch, sequence: value.sequence, cpu: sample.sample,
    messageIds, metadataCache:result.metadataCache, cursors: result.cursors, progress, ...(history && {history}), inventory: changes.inventory}};
}

export async function readCursor(path) {
  let file;
  try {
    file = await open(path, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
    const info = await file.stat();
    if (!info.isFile() || info.uid !== process.getuid?.() || info.mode & 0o077 || info.size > 1024 * 1024) return {};
    return JSON.parse(await file.readFile('utf8'));
  } catch { return {}; } finally { await file?.close(); }
}

export async function writeCursor(directory, cursor) {
  const body = JSON.stringify(cursor);
  if (Buffer.byteLength(body) > 1024 * 1024) throw Error('Cursor byte limit');
  const temporary = join(directory, `.cursor-${randomUUID()}`);
  const file = await open(temporary, constants.O_WRONLY | constants.O_CREAT | constants.O_EXCL | constants.O_NOFOLLOW, 0o600);
  try { await file.writeFile(body); await file.close(); await rename(temporary, join(directory, 'cursor.json')); }
  catch (error) { await file.close().catch(() => {}); await unlink(temporary).catch(() => {}); throw error; }
}

const ERROR_LOG_INTERVAL = 60000;
export const SCAN = 2000, IDLE = 10000;
// A turn takes seconds even with a slow send. A turn that never ends would freeze the feed in a live process, which launchd and systemd do not restart.
export const STALL = 120000;
const binding = result => new Map(result.sessions.filter(s => s.nativeId).map(s => [s.id, JSON.stringify([s.workspace, s.tool, s.nativeId])]));
const signature = snapshot => JSON.stringify([snapshot.sessions, snapshot.contexts, snapshot.aliases,
  snapshot.host.sources, snapshot.host.status, snapshot.host.progress, snapshot.host.finished, snapshot.host.activity.unavailable,
  snapshot.host.truncated, snapshot.host.gap]);
const sleep = (ms, signal) => delay(ms, undefined, {signal}).catch(error => { if (error.name !== 'AbortError') throw error; });

// The scan loop is the only publisher and cursor writer. Slow reads only replace bounded, sanitized in-memory inputs.
export async function runCollector(host, previous = {}, options = {}) {
  const controller = new AbortController(), signal = controller.signal, stop = () => controller.abort();
  options.signal?.addEventListener('abort', stop, {once: true});
  if (options.signal?.aborted) stop();
  const clock = options.clock ?? Date.now, pause = options.pause ?? sleep;
  const sources = options.sources ?? sourceReader(host, {...options, signal});
  // A host with a send target sends each snapshot before it publishes its own copy.
  const sends = Boolean(options.send) || sending(), sender = sends && !options.send ? createSender() : null;
  const workspaceMetadataCache = new Map();
  let identity = new Map(), inventoryReady = false, progressIdentity = new Map(), progress = {at: 0, status: 'unavailable', rows: []}, progressAt = -Infinity;
  let history = {at: 0, status: 'unavailable', tasks: []}, historyAt = -Infinity;
  let cursor = {...previous, at: 0}, pending = null, publishedAt = -Infinity, published = '';
  let lastFailedStage = null, lastLoggedAt = 0, stage = 'collect', watchdog;
  const log = line => process.stderr.write(`${new Date(clock()).toISOString()} ${line}\n`);
  // process.exit can wait for good in libuv's thread pool teardown, and a live process is never restarted. A kill cannot hang.
  const stalled = options.onStall ?? (at => { log(`Snapshot stalled: ${at}`); process.kill(process.pid, 'SIGKILL'); });
  // Cancel first: readers run in their own process groups, which an exit alone would leave behind.
  const watch = () => { clearTimeout(watchdog); watchdog = setTimeout(() => { stop(); stalled(stage); }, options.stall ?? STALL); };
  // Core Orca inventory/inbox, bot/chat reads, and Slopmeister timing/history run in independent loops so none can starve the others.
  const sourceLoop = (async () => {
    const step = sources.refreshCore ? () => sources.refreshCore() : () => sources.refresh();
    while (!signal.aborted) {
      if (await step()) continue;
      await sleep(100, signal);
    }
  })();
  const botLoop = sources.refreshBots ? (async () => {
    while (!signal.aborted) {
      if (await sources.refreshBots()) continue;
      await sleep(100, signal);
    }
  })() : Promise.resolve();
  const progressLoop = (async () => {
    while (!signal.aborted) {
      if (sources.initialized && inventoryReady && clock() - progressAt >= INTERVAL) {
        progressAt = clock(); const key = new Map(identity);
        const reading = await readProgress(null, {...options.progress, now: clock(), signal});
        // A failed reading keeps the last good rows with their own time and identity, so a rebound terminal cannot take an older session's stage. An orphan takes no row, so it cannot pass one to its replacement.
        if (reading.status === 'unavailable' && ['read', 'kept'].includes(progress.status) && clock() - progress.at < KEEP) progress = {...progress, status: 'kept'};
        else { progress = reading; progressIdentity = key; }
        // The history read follows a progress read and ends inside the shared deadline, long before the next progress read is due.
        if (!signal.aborted && clock() - historyAt >= HISTORY_INTERVAL) {
          historyAt = clock(); history = await readFinished(null, {...options.progress, now: clock(), elapsed: clock() - progressAt, signal});
        }
      }
      await sleep(100, signal);
    }
  })();
  const progressFor = result => {
    identity = binding(result);
    inventoryReady = result.host.sources.terminals;
    if (clock() < progress.at || clock() - progress.at >= (progress.status === 'kept' ? KEEP : INTERVAL + RUN_LIMIT))
      return {at: progressAt, status: progress.status === 'off' ? 'off' : 'unavailable', rows: []};
    return {...progress, rows: progress.rows.filter(row => result.sessions.some(s => s.status !== 'orphaned' && identity.has(s.id) &&
      identity.get(s.id) === progressIdentity.get(s.id) && s.name === row.name && s.tool === {claude: 'Claude Code', codex: 'Codex'}[row.tool]))};
  };
  const finishedNow = result => finishedFor(history, result, clock());
  try {
    while (!signal.aborted) {
      stage = 'collect'; watch();
      try {
        pending ??= await (options.collect ?? collectOnce)(host, cursor, {...options, ...sources.inputs(), workspaceMetadataCache, progressFor, finishedFor: finishedNow});
        if (signal.aborted) break;
        const next = signature(pending.snapshot);
        if (pending.snapshot.events.length || next !== published || clock() - publishedAt >= IDLE) {
          if (sends) {
            stage = 'send';
            await (options.send ?? sender.send)(pending.snapshot, signal);
          }
          stage = 'publish';
          await publishSnapshot(options.directory, pending.snapshot);
          stage = 'cursor';
          await writeCursor(options.directory, pending.cursor);
          cursor = pending.cursor; publishedAt = clock(); published = next;
          options.onSnapshot?.(pending.snapshot);
        } else cursor = {...pending.cursor, epoch: cursor.epoch, sequence: cursor.sequence};
        pending = null;
        if (lastFailedStage !== null) {
          log('Snapshot recovered');
          lastFailedStage = null;
        }
      } catch (error) {
        if (signal.aborted) break;
        if (options.onError) options.onError();
        else {
          const now = clock();
          if (stage !== lastFailedStage || now - lastLoggedAt >= ERROR_LOG_INTERVAL) {
            log(`Snapshot failed: ${stage}${stage === 'send' ? ` (${error?.sendCause ?? 'local'})` : ''}`);
            lastLoggedAt = now;
            lastFailedStage = stage;
          }
        }
      }
      // Include slow sends and retries: never overwrite a batch before the viewer's one-second read.
      await pause(SCAN, signal);
    }
  } finally {
    clearTimeout(watchdog); stop(); sender?.close(); await Promise.all([sourceLoop, botLoop, progressLoop]);
    options.signal?.removeEventListener('abort', stop);
  }
}

const entry = process.argv[1] ? await realpath(process.argv[1]).catch(() => '') : '';
if (entry === fileURLToPath(import.meta.url)) {
  try {
  const host = localHost();
  // Every setting is read at start, so a wrong one stops the collector before its first reading.
  hostLabels(); dispatcherName(); if (sending()) sendTarget();
  const directory = process.env.IKARUS_PUBLISH_DIR || join(homedir(), '.local/state/ikarus');
  const cursorPath = join(directory, 'cursor.json');
  await mkdir(directory, {recursive: true, mode: sending() ? 0o700 : 0o2750});
  if (process.argv.includes('--continuous')) {
    const controller = new AbortController(), stop = () => controller.abort();
    process.once('SIGTERM', stop); process.once('SIGINT', stop);
    try { await runCollector(host, await readCursor(cursorPath), {directory, signal: controller.signal}); }
    finally { process.removeListener('SIGTERM', stop); process.removeListener('SIGINT', stop); }
  } else {
  const result = await collectOnce(host, await readCursor(cursorPath));
  await publishSnapshot(directory, result.snapshot);
  await writeCursor(directory, result.cursor);
  if (sending()) process.stdout.write(JSON.stringify(result.snapshot));
  }
  } catch { process.stderr.write('Local collection unavailable\n'); process.exitCode=1; }
}
