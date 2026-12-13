import {open, opendir, realpath, stat} from 'node:fs/promises';
import {constants} from 'node:fs';
import {join, resolve, sep} from 'node:path';
import {fileURLToPath} from 'node:url';
import {readTranscriptHead, readTranscriptMode} from './progress-history.mjs';

export {readTranscriptHead, readTranscriptMode};

const UUID = /^[a-f0-9-]{36}$/, FORK_HEAD = 16384, FORK_FILES = 64, CHECK_LIMIT = 100, CHECK_SCAN_LIMIT = 5000, CHECK_AGE = 86400000, CHECK_CACHE_TTL = 30000, AGY_CHILD_LIMIT = 50, SUBAGENT_LIMIT = 200;
const inside = (path, root) => path.startsWith(resolve(root) + sep);
const agyCache = new Map(), checksCache = new Map();
let sqliteMod;
// Lazy-load node:sqlite so a runtime or permission environment without it degrades cleanly to skipping SQLite child discovery.
const defaultSqlite = () => (sqliteMod ??= import('node:sqlite').catch(() => null));

async function readHead(path, root, limit, budget) {
  let file;
  try {
    const actual = await realpath(path);
    if (actual !== resolve(path) || !inside(actual, root)) return '';
    file = await open(path, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
    const info = await file.stat(), want = Math.min(limit, info.size, budget?.remaining ?? limit);
    if (!info.isFile() || info.uid !== process.getuid?.() || want <= 0) return '';
    const buf = Buffer.alloc(want);
    if (budget) budget.remaining -= want;
    let bytesRead = 0;
    try { ({bytesRead} = await file.read(buf, 0, want, 0)); }
    finally { if (budget) budget.remaining += want - bytesRead; }
    return buf.subarray(0, bytesRead).toString('utf8');
  } catch { return ''; } finally { await file?.close(); }
}

// Resolve a Claude session in O(1) via its project dir and follow forkedFrom chains (re-checked when dir mtime changes).
export async function resolveClaudeSession(claudeRoot, workspace, sessionId, previous, budget) {
  let realRoot, realDir, dirInfo;
  try {
    realRoot = await realpath(claudeRoot);
    const dir = join(realRoot, workspace.replace(/[^A-Za-z0-9-]/g, '-'));
    realDir = await realpath(dir);
    if (!inside(realDir, realRoot)) return null;
    dirInfo = await stat(realDir);
    if (!dirInfo.isDirectory()) return null;
  } catch { return null; }
  if (previous?.path && previous.dirMtime === dirInfo.mtimeMs && inside(previous.path, realDir)) {
    const pending = Array.isArray(previous.pendingForks) ? previous.pendingForks.slice(0, 8) : [];
    const grew = pending.length > 0 && (await Promise.all(pending.map(([p, sz]) => typeof p === 'string' && stat(p).then(i => i.size > sz).catch(() => false)))).some(Boolean);
    if (!grew) return {path: previous.path, dirMtime: dirInfo.mtimeMs, pendingForks: pending};
  }
  const files = [];
  try {
    for await (const entry of await opendir(realDir)) {
      if (!entry.isFile() || !entry.name.endsWith('.jsonl')) continue;
      const id = entry.name.slice(0, -6);
      if (!UUID.test(id)) continue;
      const info = await stat(join(realDir, entry.name)).catch(() => null);
      if (info?.isFile()) files.push({id, path: join(realDir, entry.name), mtimeMs: info.mtimeMs, size: info.size});
    }
  } catch { return null; }
  files.sort((a, b) => b.mtimeMs - a.mtimeMs);
  const childOf = new Map(), byId = new Map(files.map(f => [f.id, f]));
  const pendingForks = files.slice(0, FORK_FILES).filter(f => f.id !== sessionId && f.size < FORK_HEAD).slice(0, 8).map(f => [f.path, f.size]);
  let complete = true;
  for (const item of files.slice(0, FORK_FILES)) {
    if (item.id === sessionId) continue;
    if (budget && item.size > 0 && budget.remaining < Math.min(FORK_HEAD, item.size)) { complete = false; if (budget.remaining <= 0) break; }
    const text = await readHead(item.path, realRoot, FORK_HEAD, budget);
    if (!text.includes('"forkedFrom"')) continue;
    for (const line of text.split('\n')) {
      if (!line.includes('"forkedFrom"')) continue;
      try {
        const parent = JSON.parse(line)?.forkedFrom?.sessionId;
        if (typeof parent === 'string' && UUID.test(parent)) {
          const best = childOf.get(parent);
          if (!best || item.mtimeMs > best.mtimeMs) childOf.set(parent, item);
          break;
        }
      } catch { /* cut or non-json line */ }
    }
  }
  let active = sessionId;
  const seen = new Set([active]);
  for (let hop = 0; hop < 10 && childOf.has(active); hop++) {
    const next = childOf.get(active), cur = byId.get(active);
    if (seen.has(next.id) || (cur && next.mtimeMs < cur.mtimeMs)) break;
    seen.add(next.id); active = next.id;
  }
  const chosen = byId.get(active);
  return chosen ? {path: chosen.path, ...(complete ? {dirMtime: dirInfo.mtimeMs, pendingForks} : {})} : null;
}

// Map recent ~/.local/state/slopmeister/checks/{run,read}-* directories to their owning resolved workspace, cached by directory mtime.
export async function readCheckOwners(home, now = Date.now()) {
  const owners = new Map(), root = join(home, '.local/state/slopmeister/checks');
  let realRoot, rootInfo;
  try { realRoot = await realpath(root); if (!inside(realRoot, home)) return owners; rootInfo = await stat(realRoot); } catch { return owners; }
  const sig = `${rootInfo.ino}:${rootInfo.mtimeMs}`;
  const cached = checksCache.get(realRoot);
  if (cached && cached.sig === sig && now >= cached.at && now - cached.at < CHECK_CACHE_TTL) return cached.owners;
  let scanned = 0, count = 0;
  try {
    for await (const entry of await opendir(realRoot)) {
      if (++scanned > CHECK_SCAN_LIMIT) break;
      if (!entry.isDirectory() || (!entry.name.startsWith('run-') && !entry.name.startsWith('read-'))) continue;
      const dir = join(realRoot, entry.name), info = await stat(dir).catch(() => null);
      if (!info || now - info.mtimeMs > CHECK_AGE) continue;
      if (++count > CHECK_LIMIT) break;
      const raw = (await readHead(join(dir, 'owner'), realRoot, 4096)).trim();
      if (!raw || raw.includes('\n')) continue;
      const ws = await realpath(raw).catch(() => '');
      if (ws && inside(ws, home)) owners.set(dir, ws);
    }
  } catch { /* checks directory optional */ }
  checksCache.set(realRoot, {sig, at: now, owners});
  if (checksCache.size > 16) checksCache.delete(checksCache.keys().next().value);
  return owners;
}

async function readAgySummaries(agyHome, loadSqlite) {
  const dbPath = join(agyHome, 'conversation_summaries.db');
  const [realHome, realDb, dbInfo, walInfo] = await Promise.all([
    realpath(agyHome).catch(() => ''), realpath(dbPath).catch(() => ''),
    stat(dbPath).catch(() => null), stat(dbPath + '-wal').catch(() => null)]);
  if (!realHome || !realDb || !inside(realDb, realHome) || !dbInfo?.isFile() || dbInfo.uid !== process.getuid?.()) return [];
  const sig = `${dbInfo.ino}:${dbInfo.mtimeMs}:${dbInfo.size}:${walInfo?.mtimeMs ?? 0}:${walInfo?.size ?? 0}`;
  const cached = agyCache.get(realDb);
  if (cached?.sig === sig) return cached.rows;
  const sqlite = await loadSqlite();
  if (!sqlite?.DatabaseSync) return [];
  let db;
  try {
    db = new sqlite.DatabaseSync(realDb, {readOnly: true});
    const rows = db.prepare('SELECT conversation_id, parent_conversation_id, workspace_uris, last_modified_time FROM conversation_summaries ORDER BY last_modified_time DESC LIMIT 200').all();
    agyCache.set(realDb, {sig, rows});
    if (agyCache.size > 16) agyCache.delete(agyCache.keys().next().value);
    return rows;
  } catch { return []; } finally { try { db?.close(); } catch { /* ignore */ } }
}

function uriPaths(raw) {
  let list; try { list = JSON.parse(raw || '[]'); } catch { return []; }
  if (!Array.isArray(list)) return [];
  const out = [];
  for (const item of list) {
    if (typeof item !== 'string' || !item.startsWith('file://')) continue;
    try { out.push(fileURLToPath(item)); } catch { /* ignore invalid uri */ }
  }
  return out;
}

// Discover Antigravity subagents (parent_conversation_id) and agy --print reviewers (workspace_uris / check owners).
export async function discoverAgyChildren(agyHome, checkOwners, items, recentMs, now = Date.now(), loadSqlite = defaultSqlite) {
  const result = new Map();
  if (!items.length) return result;
  const rows = await readAgySummaries(agyHome, loadSqlite);
  if (!rows.length) return result;
  const brain = join(agyHome, 'brain'), byParent = new Map(), byWs = new Map();
  for (const row of rows) {
    const id = row?.conversation_id, parent = row?.parent_conversation_id;
    if (typeof id !== 'string' || !UUID.test(id)) continue;
    const at = Date.parse(String(row.last_modified_time ?? '').replace(' ', 'T'));
    if (typeof parent === 'string' && UUID.test(parent)) {
      if (!byParent.has(parent)) byParent.set(parent, []);
      byParent.get(parent).push({id, at});
    }
    for (const p of uriPaths(row.workspace_uris)) {
      for (const [checkDir, ws] of checkOwners) {
        if (p !== checkDir && !p.startsWith(checkDir + sep)) continue;
        if (!byWs.has(ws)) byWs.set(ws, []);
        byWs.get(ws).push({id, at});
        break;
      }
    }
  }
  for (const {binding, workspace, old} of items) {
    const found = new Map(), kept = old?.agents || {};
    if (binding.tool === 'agy') {
      const queue = [[binding.session_id, 0]], visited = new Set([binding.session_id]);
      while (queue.length && found.size < AGY_CHILD_LIMIT) {
        const [cur, depth] = queue.shift();
        if (depth >= 4) continue;
        for (const child of byParent.get(cur) || []) {
          if (visited.has(child.id)) continue;
          visited.add(child.id);
          if (kept[child.id] || (Number.isFinite(child.at) && now - child.at <= recentMs))
            found.set(child.id, {id: child.id, path: join(brain, child.id, '.system_generated/logs/transcript.jsonl')});
          queue.push([child.id, depth + 1]);
        }
      }
    }
    for (const rev of byWs.get(workspace) || []) {
      if (found.size >= AGY_CHILD_LIMIT) break;
      if (rev.id === binding.session_id || found.has(rev.id)) continue;
      if (kept[rev.id] || (Number.isFinite(rev.at) && now - rev.at <= recentMs))
        found.set(rev.id, {id: rev.id, path: join(brain, rev.id, '.system_generated/logs/transcript.jsonl')});
    }
    if (found.size) result.set(binding.session_id, [...found.values()]);
  }
  return result;
}

export async function readAgyChildren(list, brainRoot, oldAgents, readFileFn, project, budget) {
  const result = {events: [], cursors: {}, gaps: 0, dropped: 0};
  for (const child of list || []) {
    try {
      const sub = await readFileFn(child.path, brainRoot, oldAgents?.[child.id], r => project(r, false, child.id.slice(0, 8)), {budget});
      const {path: _, ...cursor} = sub.cursor;
      result.events.push(...sub.events); result.cursors[child.id] = cursor;
      result.gaps += Number(sub.gap); result.dropped += sub.dropped;
    } catch { result.gaps++; }
  }
  return result;
}

// The subagents of a Claude Code session write their own files beside the session file.
export async function readSubagents(path, root, previous, readFileFn, project, budget) {
  const directory = join(path.slice(0, -'.jsonl'.length), 'subagents'), result = {events: [], cursors: {}, gaps: 0, dropped: 0}, names = [];
  try { for await (const entry of await opendir(directory)) {
    if (names.length === SUBAGENT_LIMIT) { result.gaps++; break; }
    if (entry.isFile() && /^agent-[\w-]{1,80}\.jsonl$/.test(entry.name)) names.push(entry.name);
  } } catch { return result; }
  for (const name of names) {
    try { const {events, cursor: {path: _, ...cursor}, gap, dropped} = await readFileFn(join(directory, name), root, previous?.[name], project, {budget});
      result.events.push(...events); result.cursors[name] = cursor; result.gaps += Number(gap); result.dropped += dropped;
    } catch { result.gaps++; }
  }
  return result;
}
