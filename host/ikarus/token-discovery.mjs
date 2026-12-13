import {access, lstat, open, opendir, realpath, stat} from 'node:fs/promises';
import {constants} from 'node:fs';
import {join, resolve, sep} from 'node:path';

const CODEX_HEAD = 4096, CODEX_FILE_LIMIT = 5000, SUBAGENT_LIMIT = 200;
const AGY_ROW_LIMIT = 5000, CHECK_SCAN_LIMIT = 5000, CHECK_LIMIT = 500, CACHE_LIMIT = 5000;
export const UUID = /^[a-f0-9-]{36}$/, BOT_NAME = /^[A-Za-z][A-Za-z0-9_-]{0,63}$/;
const SUBAGENT = /^agent-[\w-]{1,80}\.jsonl$/, CODEX_FILE = /([a-f0-9-]{36})\.jsonl$/, DIGITS = /^\d{2,4}$/;
export const inside = (path, root) => path.startsWith(resolve(root) + sep);
const enc = path => path.replace(/[^A-Za-z0-9-]/g, '-');
export const touch = (map, key, val) => { map.delete(key); map.set(key, val); if (map.size > CACHE_LIMIT) map.delete(map.keys().next().value); return val; };

export async function regular(path, root) {
  const actual = await realpath(path); if (actual !== resolve(path) || !inside(actual, root)) throw Error('outside');
  const file = await open(path, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
  const info = await file.stat();
  if (!info.isFile() || info.uid !== process.getuid?.()) { await file.close(); throw Error('invalid'); }
  return {file, info};
}

export async function safeDir(dir, root = '') {
  const info = await lstat(dir).catch(e => e.code === 'ENOENT' ? null : false);
  if (info === null) return {ok: true, path: '', info: null};
  if (info === false || !info.isDirectory() || info.isSymbolicLink()) return {ok: false, path: '', info: null};
  const actual = await realpath(dir).catch(() => '');
  return actual && (!root || inside(actual, root)) ? {ok: true, path: actual, info} : {ok: false, path: '', info: null};
}

export async function readSpan(file, pos, want, shared, scan) {
  const n = Math.min(want, shared.remaining, scan.remaining);
  if (n <= 0) return {buf: Buffer.alloc(0), bytesRead: 0, cut: want > 0};
  shared.remaining -= n; scan.remaining -= n;
  const buf = Buffer.alloc(n); let bytesRead = 0;
  try { ({bytesRead} = await file.read(buf, 0, n, pos)); }
  finally { shared.remaining += n - bytesRead; scan.remaining += n - bytesRead; }
  return {buf: buf.subarray(0, bytesRead), bytesRead, cut: bytesRead < want};
}

async function readHead(path, root, limit, shared, scan) {
  let opened; try { opened = await regular(path, root); } catch (e) { return {ok: false, missing: e?.code === 'ENOENT', text: ''}; }
  try {
    const want = Math.min(opened.info.size, limit), {buf, bytesRead, cut} = await readSpan(opened.file, 0, want, shared, scan);
    return cut || bytesRead < want ? {ok: false, missing: false, text: ''} : {ok: true, missing: false, text: buf.toString('utf8')};
  } finally { await opened.file.close(); }
}

// Fail-closed cwd extraction from Codex session_meta line 1 (real files have 15-30 KiB line 1 with cwd near byte 350-597).
export function extractCodexCwd(head) {
  if (typeof head !== 'string' || !head.startsWith('{')) return null;
  const nl = head.indexOf('\n'), line = nl >= 0 ? head.slice(0, nl) : head;
  if (nl >= 0) { try { const r = JSON.parse(line); return r?.type === 'session_meta' && typeof r?.payload?.cwd === 'string' && r.payload.cwd.startsWith('/') ? r.payload.cwd : null; } catch { return null; } }
  const tM = /"type"\s*:\s*"([^"\\]*)"/.exec(line), pM = /"payload"\s*:\s*\{/.exec(line);
  if (tM?.[1] !== 'session_meta' || !pM) return null;
  for (let i = pM.index + pM[0].length, depth = 0, inStr = false, esc = false; i < line.length; i++) {
    const ch = line[i];
    if (inStr) { esc ? (esc = false) : ch === '\\' ? (esc = true) : ch === '"' && (inStr = false); continue; }
    if (ch === '{' || ch === '[') { depth++; continue; }
    if (ch === '}' || ch === ']') { if (depth === 0) return null; depth--; continue; }
    if (ch !== '"') continue;
    const m = depth === 0 && line.startsWith('"cwd"', i) ? /^\s*:\s*"/.exec(line.slice(i + 5)) : null;
    if (m) {
      const start = i + 5 + m[0].length - 1;
      for (let j = start + 1, s = false; j < line.length; j++) {
        if (s) s = false; else if (line[j] === '\\') s = true;
        else if (line[j] === '"') { try { const cwd = JSON.parse(line.slice(start, j + 1)); return typeof cwd === 'string' && cwd.startsWith('/') ? cwd : null; } catch { return null; } }
      }
      return null;
    }
    inStr = true;
  }
  return null;
}

export async function listClaudeFiles(claudeRoot, ws, extraPath, newestOnly, cache) {
  const realRoot = await realpath(claudeRoot).catch(() => ''), fail = {ok: false, files: []};
  if (!realRoot) return {ok: true, files: [], root: ''};
  const files = [], seen = new Set(), add = p => { if (p && !seen.has(p)) { seen.add(p); files.push(p); } };
  const d = await safeDir(join(realRoot, enc(ws)), realRoot); if (!d.ok) return fail;
  if (d.path) {
    const sig = `${d.info.ino}:${d.info.mtimeMs}`, cached = cache.claudeDirs.get(d.path);
    let items = cached?.sig === sig ? cached.items : null;
    if (!items) {
      items = []; const limit = newestOnly ? 2000 : 256;
      try { for await (const e of await opendir(d.path)) {
        if (!e.name.endsWith('.jsonl') || !UUID.test(e.name.slice(0, -6))) continue;
        if (!e.isFile() || e.isSymbolicLink() || items.length >= limit) return fail;
        items.push({p: join(d.path, e.name), id: e.name.slice(0, -6)});
      } } catch { return fail; }
      touch(cache.claudeDirs, d.path, {sig, items});
    }
    let chosen = items;
    if (newestOnly && items.length) {
      const stats = await Promise.all(items.map(x => stat(x.p).then(st => st.isFile() ? {...x, mtimeMs: st.mtimeMs} : null, () => null)));
      if (stats.some(x => !x)) { cache.claudeDirs.delete(d.path); return fail; }
      stats.sort((a, b) => b.mtimeMs - a.mtimeMs); chosen = stats.slice(0, 1);
    }
    for (const item of chosen) {
      add(item.p);
      const sub = await safeDir(join(d.path, item.id, 'subagents'), d.path); if (!sub.ok) return fail;
      if (sub.path) { let n = 0; try { for await (const e of await opendir(sub.path)) {
        if (!SUBAGENT.test(e.name)) continue;
        if (!e.isFile() || e.isSymbolicLink() || ++n > SUBAGENT_LIMIT) return fail;
        add(join(sub.path, e.name));
      } } catch { return fail; } }
    }
  }
  if (extraPath && inside(extraPath, realRoot)) add(extraPath);
  return {ok: true, files, root: realRoot};
}

export async function readCodexIndex(codexRoot, cache, shared, scan) {
  const root = await safeDir(codexRoot), byCwd = new Map(), fail = {ok: false, byCwd, root: root.path};
  if (!root.ok || !root.path) return {ok: root.ok, byCwd, root: ''};
  let count = 0;
  const walk = async (dir, info, depth) => {
    if (depth === 3) {
      const sig = `${info.ino}:${info.mtimeMs}`, cached = cache.codexDirs.get(dir);
      let list = cached?.sig === sig ? cached.list : null;
      if (!list) { list = []; for await (const e of await opendir(dir)) {
        if (!e.name.endsWith('.jsonl') || !CODEX_FILE.test(e.name)) continue;
        if (!e.isFile() || e.isSymbolicLink()) return false;
        list.push(join(dir, e.name));
      } touch(cache.codexDirs, dir, {sig, list}); }
      for (const p of list) {
        if (++count > CODEX_FILE_LIMIT) return false;
        let entry = cache.codexCwd.get(p);
        if (!entry) { const h = await readHead(p, root.path, CODEX_HEAD, shared, scan); if (!h.ok) return false; const raw = extractCodexCwd(h.text); entry = touch(cache.codexCwd, p, {cwd: raw ? await realpath(raw).catch(() => raw) : null}); }
        if (entry.cwd) { if (!byCwd.has(entry.cwd)) byCwd.set(entry.cwd, []); byCwd.get(entry.cwd).push(p); }
      }
      return true;
    }
    const names = [];
    for await (const e of await opendir(dir)) { if (!DIGITS.test(e.name)) continue; if (!e.isDirectory() || e.isSymbolicLink()) return false; names.push(e.name); }
    for (const name of names.sort((a, b) => b.localeCompare(a))) { const sub = await safeDir(join(dir, name), root.path); if (!sub.ok || !sub.path || !(await walk(sub.path, sub.info, depth + 1))) return false; }
    return true;
  };
  try { return (await walk(root.path, root.info, 0)) ? {ok: true, byCwd, root: root.path} : fail; } catch { return fail; }
}

export async function readAgyIndex(agyHome, cache, loadSqlite) {
  const dbPath = join(agyHome, 'conversation_summaries.db'), fail = () => { cache.agyDb = null; return {ok: false, rows: []}; };
  const ls = await lstat(dbPath).catch(e => e.code === 'ENOENT' ? null : false);
  if (ls === null) { cache.agyDb = null; return {ok: true, rows: []}; }
  if (ls === false || !ls.isFile() || ls.isSymbolicLink() || ls.uid !== process.getuid?.()) return fail();
  const [realHome, realDb, wal] = await Promise.all([realpath(agyHome).catch(() => ''), realpath(dbPath).catch(() => ''), stat(dbPath + '-wal').catch(() => null)]);
  if (!realHome || !realDb || !inside(realDb, realHome) || !(await access(realDb, constants.R_OK).then(() => true, () => false))) return fail();
  const sig = `${ls.ino}:${ls.mtimeMs}:${ls.size}:${ls.mode}:${wal?.mtimeMs ?? 0}:${wal?.size ?? 0}`;
  if (cache.agyDb?.sig === sig) return {ok: true, rows: cache.agyDb.rows};
  const sqlite = await loadSqlite(); if (!sqlite?.DatabaseSync) return fail();
  let db;
  try {
    db = new sqlite.DatabaseSync(realDb, {readOnly: true});
    const rows = db.prepare(`SELECT conversation_id, parent_conversation_id, workspace_uris FROM conversation_summaries ORDER BY last_modified_time DESC LIMIT ${AGY_ROW_LIMIT + 1}`).all();
    if (rows.length > AGY_ROW_LIMIT) return fail();
    cache.agyDb = {sig, rows}; return {ok: true, rows};
  } catch { return fail(); } finally { try { db?.close(); } catch { /* ignore */ } }
}

export async function readCheckOwners(home, cache, shared, scan) {
  const d = await safeDir(join(home, '.local/state/slopmeister/checks'), home), fail = {ok: false, owners: cache.checkOwners};
  if (!d.ok || !d.path) return {ok: d.ok, owners: cache.checkOwners};
  const sig = `${d.info.ino}:${d.info.mtimeMs}`, resolveOne = async dir => {
    const h = await readHead(join(dir, 'owner'), d.path, 4096, shared, scan);
    if (!h.ok) { if (h.missing) { cache.pendingChecks.add(dir); return true; } return false; }
    cache.pendingChecks.delete(dir);
    const raw = h.text.trim(), ws = raw && !raw.includes('\n') ? await realpath(raw).catch(() => '') : '';
    if (ws && inside(ws, home)) touch(cache.checkOwners, dir, ws);
    return true;
  };
  if (cache.checksSig === sig) {
    for (const dir of [...cache.pendingChecks]) { if (!(await lstat(dir).then(st => st.isDirectory(), () => false))) cache.pendingChecks.delete(dir); else if (!(await resolveOne(dir))) return fail; }
    return {ok: true, owners: cache.checkOwners};
  }
  let scanned = 0, count = 0;
  try { for await (const e of await opendir(d.path)) {
    if (++scanned > CHECK_SCAN_LIMIT) return fail;
    if (!e.isDirectory() || (!e.name.startsWith('run-') && !e.name.startsWith('read-'))) continue;
    if (++count > CHECK_LIMIT) return fail;
    const dir = join(d.path, e.name); if (!cache.checkOwners.has(dir) && !(await resolveOne(dir))) return fail;
  } } catch { return fail; }
  cache.checksSig = sig; return {ok: true, owners: cache.checkOwners};
}
