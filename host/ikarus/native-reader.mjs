import {open, opendir, realpath} from 'node:fs/promises';
import {constants} from 'node:fs';
import {join, resolve, sep} from 'node:path';
import {createHash} from 'node:crypto';
import {homedir} from 'node:os';
import {projectActivity} from './activity.mjs';
import {noteRecord, turnWord, liveTasks} from './facts.mjs';

export const RECORD_LIMIT = 1024 * 1024;
export const READ_LIMIT = 8 * 1024 * 1024;
export const CURSOR_AGE = 20000;
// After a pause the reader goes back at most this far in a file. A file that was quiet for RECENT holds nothing the page still shows.
export const TAIL = 512 * 1024, RECENT = 180000;
// One collection sends at most this many events. When it is used up, the cursor waits at the next record.
export const EVENT_LIMIT = 700, EVENT_BYTES = 256 * 1024;
const DISCOVERY_LIMIT=5000, SUBAGENT_LIMIT = 200, FACT_TAIL = 256 * 1024;
// Saved facts without this mark come from a collector that could not tell a question, so they are read again once from the end of the file.
const FACTS_VERSION = 3;
const uuid = value => typeof value === 'string' && /^[a-f0-9-]{36}$/.test(value);
const inside = (path, root) => path.startsWith(resolve(root) + sep);

async function regular(path, root) {
  const actual = await realpath(path);
  if (actual !== resolve(path) || !inside(actual, root)) throw Error('Source outside native store');
  const file = await open(path, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
  const info = await file.stat();
  if (!info.isFile() || info.uid !== process.getuid?.()) { await file.close(); throw Error('Invalid native source'); }
  return {file, info};
}

async function identity(workspace, home,budget) {
  const key = createHash('sha256').update(workspace).digest('hex');
  const root = join(home, '.local/state/slopmeister/launch');
  const {file, info} = await regular(join(root, key + '.json'), root);
  try {
    const limit=Math.min(16384,budget.remaining);
    if (info.size > limit || info.mode & 0o077) throw Error('Invalid identity permissions or limit');
    const buffer = Buffer.alloc(Math.min(limit + 1, budget.remaining));
    budget.remaining -= buffer.length;
    let bytesRead = 0;
    try { ({bytesRead} = await file.read(buffer, 0, buffer.length, 0)); }
    finally { budget.remaining += buffer.length - bytesRead; }
    if(bytesRead>limit)throw Error('Identity byte limit');
    const value = JSON.parse(buffer.subarray(0,bytesRead).toString('utf8'));
    if (value.state !== 'confirmed' || value.workspace !== workspace || !uuid(value.session_id) ||
      !['codex', 'claude'].includes(value.tool)) throw Error('Unconfirmed native session');
    return value;
  } finally { await file.close(); }
}

// The Claude permission hook writes one small private file per session. Only its wait state leaves the host.
const SIGNAL_LIMIT = 1024, SIGNAL_KEYS = ['session_id', 'since', 'state', 'tool'];
export async function permissionWaiting(sessionId, home, budget) {
  const root = join(home, '.local/state/slopmeister/prompt-signals');
  let opened;
  try { opened = await regular(join(root, `claude-${sessionId}.json`), root); } catch { return false; }
  const {file, info} = opened;
  try {
    const limit = Math.min(SIGNAL_LIMIT, budget.remaining);
    if (info.size > limit || info.mode & 0o077 || info.nlink !== 1) return false;
    const buffer = Buffer.alloc(Math.min(limit + 1, budget.remaining));
    budget.remaining -= buffer.length;
    let bytesRead = 0;
    try { ({bytesRead} = await file.read(buffer, 0, buffer.length, 0)); }
    finally { budget.remaining += buffer.length - bytesRead; }
    if (bytesRead > limit) return false;
    const value = JSON.parse(buffer.subarray(0, bytesRead).toString('utf8'));
    return !!value && typeof value === 'object' && !Array.isArray(value) && Object.keys(value).sort().join() === SIGNAL_KEYS.join() &&
      value.session_id === sessionId && value.tool === 'claude' && typeof value.since === 'string' && value.state === 'waiting';
  } catch { return false; } finally { await file.close(); }
}

const SESSION_SUFFIX = /([a-f0-9-]{36})\.jsonl$/;
async function indexSessions(root) {
  const index = new Map(), pending = [[root, 0]]; let entries = 0;
  while (pending.length && entries < DISCOVERY_LIMIT) {
    const [directory, depth] = pending.pop();
    let stream; try { stream = await opendir(directory); } catch { continue; }
    for await (const entry of stream) {
      if (++entries > DISCOVERY_LIMIT) break;
      const path = join(directory, entry.name);
      if (entry.isFile()) { const m = SESSION_SUFFIX.exec(entry.name); if (m) index.set(m[1], path); }
      else if (entry.isDirectory() && depth < 4) pending.push([path, depth + 1]);
    }
  }
  return index;
}

export async function readNativeFile(path, root, previous, project, options = {}) {
  const now = options.now ?? Date.now(), budget = options.budget ?? {remaining: READ_LIMIT};
  budget.events ??= EVENT_LIMIT; budget.eventBytes ??= EVENT_BYTES;
  const {file, info} = await regular(path, root);
  const events = []; let dropped = 0;
  try {
    const known = Boolean(previous) && previous.ino === info.ino && previous.dev === info.dev && previous.offset <= info.size;
    const stale = !known || now - previous.at > CURSOR_AGE || now < previous.at;
    let offset = known ? previous.offset : now - info.mtimeMs > RECENT ? info.size : 0, skip = known && previous.skip === true;
    // A backlog is read, never skipped. Only a backlog above the tail limit loses its oldest part, and that is a gap.
    const jumped = stale && info.size - offset > TAIL;
    if (jumped) { offset = info.size - TAIL; skip = true; }
    const cursor = {path, ino: info.ino, dev: info.dev, offset, at: now, skip};
    let position = offset, fragments = [], length = 0;
    const buffer = Buffer.alloc(16384);
    scan: while (position < info.size && budget.remaining > 0) {
      const requested = Math.min(buffer.length, info.size - position, budget.remaining);
      if (requested <= 0) break;
      // Reserve before awaiting so concurrent workers cannot overshoot the shared 8 MiB read budget.
      budget.remaining -= requested;
      let bytesRead = 0;
      try { ({bytesRead} = await file.read(buffer, 0, requested, position)); }
      finally { budget.remaining += requested - bytesRead; }
      if (!bytesRead) break;
      let begin = 0;
      for (let i = 0; i < bytesRead; i++) {
        if (buffer[i] !== 10) continue;
        const part = buffer.subarray(begin, i); length += part.length;
        if (!skip && length <= RECORD_LIMIT) {
          if (budget.events <= 0 || budget.eventBytes <= 0) break scan;
          fragments.push(Buffer.from(part));
          try { const found = project(JSON.parse(Buffer.concat(fragments).toString('utf8')));
            if (found.length) { events.push(...found); budget.events -= found.length; budget.eventBytes -= Buffer.byteLength(JSON.stringify(found)); } }
          catch { dropped++; }
        } else if (!skip) dropped++;
        fragments = []; length = 0; skip = false;
        cursor.offset = position + i + 1; begin = i + 1;
      }
      if (begin < bytesRead) {
        const part = buffer.subarray(begin, bytesRead); length += part.length;
        if (!skip && length > RECORD_LIMIT) { skip = true; dropped++; fragments = []; }
        if (!skip) fragments.push(Buffer.from(part));
      }
      position += bytesRead;
      if (skip) cursor.offset = position;
    }
    cursor.skip = skip;
    // A bounded scan can lose or delay observations. Never claim a quiet or complete feed after it.
    return {events, cursor, gap: jumped || Boolean(previous) && !known || dropped > 0 || position < info.size || skip, dropped};
  } finally { await file.close(); }
}

// A session that is new to the reader may wait since long before. The end of its file says which model it runs and whether its turn is open.
// It returns false when the scan budget cut the read, so the facts stay unmarked and the next scan reads them again.
async function tailFacts(path, root, facts, budget) {
  const {file, info} = await regular(path, root);
  try {
    const requested = Math.min(info.size, FACT_TAIL, budget.remaining);
    if (requested <= 0) return false;
    budget.remaining -= requested;
    const buffer = Buffer.alloc(requested);
    let bytesRead = 0;
    try { ({bytesRead} = await file.read(buffer, 0, requested, info.size - requested)); }
    finally { budget.remaining += requested - bytesRead; }
    // The first line may be cut. A line that is no record is skipped.
    for (const line of buffer.subarray(0, bytesRead).toString('utf8').split('\n').slice(1)) try { noteRecord(JSON.parse(line), facts); } catch { /* not a record */ }
    return bytesRead === Math.min(info.size, FACT_TAIL);
  } finally { await file.close(); }
}

// The subagents of a Claude Code session write their own files beside the session file.
async function readSubagents(path, root, previous, project, budget) {
  const directory = join(path.slice(0, -'.jsonl'.length), 'subagents'), result = {events: [], cursors: {}, gaps: 0, dropped: 0}, names = [];
  try { for await (const entry of await opendir(directory)) {
    if (names.length === SUBAGENT_LIMIT) { result.gaps++; break; }
    if (entry.isFile() && /^agent-[\w-]{1,80}\.jsonl$/.test(entry.name)) names.push(entry.name);
  } } catch { return result; }
  for (const name of names) {
    try { const {events, cursor: {path: _, ...cursor}, gap, dropped} = await readNativeFile(join(directory, name), root, previous?.[name], project, {budget});
      result.events.push(...events); result.cursors[name] = cursor; result.gaps += Number(gap); result.dropped += dropped;
    } catch { result.gaps++; }
  }
  return result;
}

export async function readActivities(sessions, previous = {}, options = {}) {
  const home = options.home ?? homedir(), vault = options.vault ?? join(home, '.slopmeister/vault');
  const budget = options.budget||{remaining: READ_LIMIT}, cursors = {}, events = [], initial = budget.remaining, facts = {};
  const list = sessions.slice(0, 200), indexes = new Map(), outcomes = new Array(list.length);
  const lookup = async (root, sessionId) => {
    let promise = indexes.get(root);
    if (!promise) { promise = indexSessions(root); indexes.set(root, promise); }
    const found = (await promise).get(sessionId);
    if (!found) throw Error('Native session not found within discovery limit');
    return found;
  };
  // Bound concurrent session file scans so cold starts and loaded disks finish faster without exhausting descriptors.
  let next = 0;
  const worker = async () => {
    while (next < list.length) {
      const i = next++, session = list[i];
      try {
        const workspace = await realpath(session.workspace);
        if (!inside(workspace, home)) throw Error('Workspace outside home');
        const binding = await identity(workspace, home, budget), old = previous[binding.session_id];
        const root = binding.tool === 'codex' ? join(options.codexHome ?? join(home, '.codex'), 'sessions') :
          join(options.claudeHome ?? join(home, '.claude'), 'projects');
        const path = old?.path || await lookup(root, binding.session_id);
        const pending = new Map(Array.isArray(old?.pending) ? old.pending.slice(-100) : []);
        const known = old?.facts && typeof old.facts === 'object' && old.facts.version === FACTS_VERSION ?
          {version: FACTS_VERSION, model: old.facts.model, turn: old.facts.turn, at: old.facts.at, main: old.facts.main, bg: liveTasks(old.facts.bg, Date.now())} : null, fact = known || {};
        if (!known && await tailFacts(path, root, fact, budget)) fact.version = FACTS_VERSION;
        const project = (record, main) => { noteRecord(record, fact, main); return projectActivity(record, {...session, workspace}, vault, pending); };
        const result = await readNativeFile(path, root, old, record => project(record, true), {budget});
        const agents = binding.tool === 'claude' ? await readSubagents(path, root, old?.agents, record => project(record, false), budget) : {events: [], cursors: {}, gaps: 0, dropped: 0};
        const waiting = binding.tool === 'claude' && await permissionWaiting(binding.session_id, home, budget);
        outcomes[i] = {ok: true, session, binding, fact, waiting, pending, result, agents};
      } catch { outcomes[i] = {ok: false}; }
    }
  };
  await Promise.all(Array.from({length: Math.min(4, list.length)}, worker));
  let gaps = 0, unavailable = 0, dropped = 0, pendingRemaining = 100;
  for (const item of outcomes) {
    if (!item?.ok) { unavailable++; continue; }
    const {session, binding, fact, waiting, pending, result, agents} = item;
    facts[session.id] = {nativeId: binding.session_id, model: fact.model || '', turn: waiting ? 'approval' : turnWord(fact, pending.size > 0)};
    const retained = pendingRemaining === 0 ? [] : [...pending].slice(-pendingRemaining);
    dropped += Math.max(0, pending.size - retained.length); pendingRemaining -= retained.length;
    cursors[binding.session_id] = {...result.cursor, pending: retained, agents: agents.cursors, facts: fact}; events.push(...result.events, ...agents.events);
    gaps += Number(result.gap) + agents.gaps; dropped += result.dropped + agents.dropped;
  }
  return {events, cursors, facts, coverage: {gaps, unavailable, dropped,
    bytesRead: initial - budget.remaining, supported: 'Typed native events only; arbitrary shell effects unavailable'}};
}
