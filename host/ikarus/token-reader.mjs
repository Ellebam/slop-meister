import {realpath, stat} from 'node:fs/promises';
import {join, sep} from 'node:path';
import {homedir} from 'node:os';
import {fileURLToPath} from 'node:url';
import {TOKEN_TOTAL_LIMIT} from './snapshot.mjs';
import {AGENT_TOOLS} from './source-bots.mjs';
import {UUID, BOT_NAME, inside, touch, regular, readSpan, extractCodexCwd, listClaudeFiles, readCodexIndex, readAgyIndex, readCheckOwners} from './token-discovery.mjs';

export {extractCodexCwd};
export const TOKEN_SCAN_BUDGET = 2 * 1024 * 1024;
const CHUNK = 16384, RECORD_LIMIT = 1024 * 1024, CODEX_TAIL = 256 * 1024, AGY_CHILD_LIMIT = 50;
const tok = v => Number.isSafeInteger(v) && v >= 0 && v <= TOKEN_TOTAL_LIMIT ? v : 0;
const posInt = v => Number.isSafeInteger(v) && v > 0 && v <= TOKEN_TOTAL_LIMIT ? v : null;
const maybeUsage = text => text.includes('"assistant"') || text.includes('"usage"') || text.includes('PLANNER_RESPONSE');
let sqliteMod;
const defaultSqlite = () => (sqliteMod ??= import('node:sqlite').catch(() => null));

export const createTokenCache = () => ({files: new Map(), claudeDirs: new Map(), codexDirs: new Map(), codexCwd: new Map(), agyDb: null, checkOwners: new Map(), pendingChecks: new Set(), checksSig: ''});

async function streamFile(path, root, cache, shared, scan, kind, onLine) {
  let opened; try { opened = await regular(path, root); } catch { return {ok: false}; }
  const {file, info} = opened;
  try {
    const old = cache.files.get(path), same = old && old.kind === kind && old.ino === info.ino && old.dev === info.dev && old.offset <= info.size;
    const st = touch(cache.files, path, same ? old : {kind, ino: info.ino, dev: info.dev, offset: 0, skip: false, bad: false, partial: Buffer.alloc(0), entries: new Map(), noIdTotal: 0, seenSteps: new Set(), total: 0});
    let pos = st.offset + st.partial.length;
    while (pos < info.size && shared.remaining > 0 && scan.remaining > 0) {
      const {buf, bytesRead} = await readSpan(file, pos, Math.min(CHUNK, info.size - pos), shared, scan);
      if (!bytesRead) break;
      let begin = 0;
      for (let i = 0; i < bytesRead; i++) {
        if (buf[i] !== 10) continue;
        const part = buf.subarray(begin, i);
        if (!st.skip) {
          if (st.partial.length + part.length > RECORD_LIMIT) { if (maybeUsage(st.partial.toString('utf8') + part.subarray(0, 4096).toString('utf8'))) st.bad = true; }
          else if (!onLine((st.partial.length ? Buffer.concat([st.partial, part]) : part).toString('utf8'), st)) st.bad = true;
        }
        st.partial = Buffer.alloc(0); st.skip = false; st.offset = pos + i + 1; begin = i + 1;
      }
      if (begin < bytesRead) {
        const tail = buf.subarray(begin, bytesRead);
        if (!st.skip && st.partial.length + tail.length > RECORD_LIMIT) {
          if (maybeUsage(st.partial.toString('utf8') + tail.subarray(0, 4096).toString('utf8'))) st.bad = true;
          st.skip = true; st.partial = Buffer.alloc(0);
        }
        if (!st.skip) st.partial = st.partial.length ? Buffer.concat([st.partial, tail]) : Buffer.from(tail);
      }
      pos += bytesRead; if (st.skip) st.offset = pos;
    }
    return {ok: !st.bad && pos === info.size && !st.partial.length, st};
  } catch { return {ok: false}; } finally { await file.close(); }
}

const onClaudeLine = (line, st) => {
  if (!line.includes('"usage"')) return true;
  let rec; try { rec = JSON.parse(line); } catch { return false; }
  const u = rec?.type === 'assistant' ? rec.message?.usage : null; if (!u || typeof u !== 'object') return true;
  const sum = tok(u.input_tokens) + tok(u.output_tokens) + tok(u.cache_creation_input_tokens) + tok(u.cache_read_input_tokens); if (sum <= 0) return true;
  const id = typeof rec.message?.id === 'string' && rec.message.id ? rec.message.id : '';
  if (id) { if (!st.entries.has(id)) st.entries.set(id, sum); } else if (!(rec.apiBlockIndex > 0)) st.noIdTotal += sum;
  return true;
};

const onAgyLine = (line, st) => {
  if (!line.includes('PLANNER_RESPONSE')) return true;
  let rec; try { rec = JSON.parse(line); } catch { return false; }
  if (rec?.type !== 'PLANNER_RESPONSE') return true;
  const step = Number.isSafeInteger(rec.step_index) && rec.step_index >= 0 ? rec.step_index : null;
  if (step !== null) { if (st.seenSteps.has(step)) return true; st.seenSteps.add(step); }
  st.total += tok(rec.input_tokens) + tok(rec.cache_read_tokens) + tok(rec.output_tokens);
  return true;
};

async function readCodexFile(path, root, cache, shared, scan) {
  let opened; try { opened = await regular(path, root); } catch { return {ok: false, total: 0}; }
  const {file, info} = opened;
  try {
    const old = cache.files.get(path);
    if (old?.kind === 'codex' && old.ino === info.ino && old.dev === info.dev && old.size === info.size && old.mtimeMs === info.mtimeMs) { touch(cache.files, path, old); return {ok: old.ok, total: old.total}; }
    if (info.size === 0) { touch(cache.files, path, {kind: 'codex', ino: info.ino, dev: info.dev, size: 0, mtimeMs: info.mtimeMs, ok: false, total: 0}); return {ok: false, total: 0}; }
    const want = Math.min(info.size, CODEX_TAIL), {buf, bytesRead, cut} = await readSpan(file, info.size - want, want, shared, scan);
    if (cut || bytesRead < want) return {ok: false, total: 0};
    const text = buf.toString('utf8'), lines = text.split('\n'), whole = info.size <= want, usable = whole ? lines : lines.slice(1);
    let total = null, allValid = whole && text.endsWith('\n');
    for (let i = usable.length - 1; i >= 0; i--) {
      const line = usable[i]; if (!line) continue;
      if (!allValid && !line.includes('total_token_usage')) continue;
      let rec; try { rec = JSON.parse(line); } catch { allValid = false; continue; }
      if (total !== null) continue;
      const u = rec?.type === 'event_msg' && rec.payload?.type === 'token_count' ? rec.payload.info?.total_token_usage : null;
      if (u && typeof u === 'object') total = posInt(u.total_tokens) ?? posInt(tok(u.input_tokens) + tok(u.output_tokens));
    }
    const ok = total !== null || allValid, out = total ?? 0;
    touch(cache.files, path, {kind: 'codex', ino: info.ino, dev: info.dev, size: info.size, mtimeMs: info.mtimeMs, ok, total: ok ? out : 0});
    return {ok, total: ok ? out : 0};
  } catch { return {ok: false, total: 0}; } finally { await file.close(); }
}

function agyIdsFor(ws, nativeId, rows, checkOwners, newestOnly) {
  const byParent = new Map(), seeds = [];
  for (const r of rows) {
    const id = r?.conversation_id, parent = r?.parent_conversation_id;
    if (typeof id !== 'string' || !UUID.test(id)) continue;
    if (typeof parent === 'string' && UUID.test(parent)) { if (!byParent.has(parent)) byParent.set(parent, []); byParent.get(parent).push(id); }
    let uris; try { uris = JSON.parse(r.workspace_uris || '[]'); } catch { continue; }
    if (!Array.isArray(uris)) continue;
    for (const u of uris) {
      if (typeof u !== 'string' || !u.startsWith('file://')) continue;
      let p; try { p = fileURLToPath(u); } catch { continue; }
      if (p === ws || p.startsWith(ws + sep) || [...checkOwners].some(([cd, o]) => o === ws && (p === cd || p.startsWith(cd + sep)))) { seeds.push(id); break; }
    }
  }
  const ids = new Set(newestOnly ? seeds.slice(0, 1) : [...(nativeId && UUID.test(nativeId) ? [nativeId] : []), ...seeds]);
  for (const queue = [...ids].map(id => [id, 0]); queue.length;) {
    const [cur, depth] = queue.shift(); if (depth >= 4) continue;
    for (const child of byParent.get(cur) || []) {
      if (ids.has(child)) continue;
      if (ids.size >= AGY_CHILD_LIMIT) return {ok: false, ids: []};
      ids.add(child); queue.push([child, depth + 1]);
    }
  }
  return {ok: true, ids: [...ids]};
}

async function sumTarget(ws, tool, nativeId, activePath, newestOnly, onlyTool, ctx) {
  const {claudeRoot, codexIdx, agyIdx, agyBrain, checkOwners, cache, shared, scan} = ctx, want = t => !onlyTool || onlyTool === t, out = {};
  if ((want('Codex') && !codexIdx.ok) || (want('Antigravity') && (!agyIdx.ok || !checkOwners.ok))) return null;
  if (want('Claude Code')) {
    const cf = await listClaudeFiles(claudeRoot, ws, tool === 'Claude Code' ? activePath : '', newestOnly, cache); if (!cf.ok) return null;
    if (cf.files.length) {
      const seenIds = new Set(); let total = 0;
      for (const p of cf.files) { const r = await streamFile(p, cf.root, cache, shared, scan, 'claude', onClaudeLine); if (!r.ok) return null; total += r.st.noIdTotal; for (const [id, n] of r.st.entries) if (!seenIds.has(id)) { seenIds.add(id); total += n; } }
      const clamped = posInt(Math.min(total, TOKEN_TOTAL_LIMIT)); if (clamped) out.claude = clamped;
    }
  }
  if (want('Codex')) {
    const list = [...(codexIdx.byCwd.get(ws) || [])];
    if (tool === 'Codex' && activePath && codexIdx.root && inside(activePath, codexIdx.root) && !list.includes(activePath)) list.unshift(activePath);
    let picked = list;
    if (newestOnly && list.length > 1) {
      const stats = await Promise.all(list.map(p => stat(p).then(st => ({p, m: st.mtimeMs}), () => null)));
      if (stats.some(x => !x)) return null;
      stats.sort((a, b) => b.m - a.m); picked = [stats[0].p];
    }
    let total = 0;
    for (const p of picked) { const r = await readCodexFile(p, codexIdx.root, cache, shared, scan); if (!r.ok) return null; total += r.total; }
    const clamped = picked.length ? posInt(Math.min(total, TOKEN_TOTAL_LIMIT)) : null; if (clamped) out.codex = clamped;
  }
  if (want('Antigravity')) {
    const agy = agyIdsFor(ws, tool === 'Antigravity' ? nativeId : '', agyIdx.rows, checkOwners.owners, newestOnly); if (!agy.ok) return null;
    if (agy.ids.length) {
      const realBrain = await realpath(agyBrain).catch(() => ''); if (!realBrain) return null;
      let total = 0;
      for (const id of agy.ids) { const r = await streamFile(join(realBrain, id, '.system_generated/logs/transcript.jsonl'), realBrain, cache, shared, scan, 'agy', onAgyLine); if (!r.ok) return null; total += r.st.total; }
      const clamped = posInt(Math.min(total, TOKEN_TOTAL_LIMIT)); if (clamped) out.antigravity = clamped;
    }
  }
  return Object.keys(out).length ? out : null;
}

export async function readSessionTokens(sessions, botValue, options = {}) {
  const home = options.home ?? homedir(), shared = options.budget ?? {remaining: 8 * 1024 * 1024}, before = shared.remaining;
  const scan = {remaining: Math.min(options.tokenScanBudget ?? TOKEN_SCAN_BUDGET, shared.remaining)}, cache = options.tokenCache ?? createTokenCache(), cursors = options.cursors || {};
  const claudeRoot = join(options.claudeHome ?? join(home, '.claude'), 'projects'), codexRoot = join(options.codexHome ?? join(home, '.codex'), 'sessions');
  const agyHome = options.agyHome ?? join(home, '.gemini/antigravity-cli'), agyBrain = join(agyHome, 'brain'), botHome = options.botHome ?? join(home, '.orca/bots');
  const activeWorkers = (sessions || []).filter(s => s?.status !== 'orphaned' && s?.nativeId && typeof s.workspace === 'string');
  const localBots = (Array.isArray(botValue?.bots) ? botValue.bots : []).filter(b => b && !b.server && typeof b.name === 'string' && BOT_NAME.test(b.name)).slice(0, 50);
  const outSessions = new Map(), outBots = new Map();
  if (!activeWorkers.length && !localBots.length) return {sessions: outSessions, bots: outBots, bytesRead: 0};
  const [codexIdx, agyIdx, checkOwners] = await Promise.all([
    readCodexIndex(codexRoot, cache, shared, scan), readAgyIndex(agyHome, cache, options.loadSqlite ?? defaultSqlite), readCheckOwners(home, cache, shared, scan),
  ]);
  const ctx = {claudeRoot, codexIdx, agyIdx, agyBrain, checkOwners, cache, shared, scan};
  for (const s of activeWorkers) {
    const ws = await realpath(s.workspace).catch(() => ''); if (!ws || !inside(ws, home)) continue;
    const u = await sumTarget(ws, s.tool, s.nativeId, cursors[s.nativeId]?.path || '', false, '', ctx); if (u) outSessions.set(s.id, u);
  }
  const realBotHome = localBots.length ? await realpath(botHome).catch(() => '') : '';
  if (realBotHome) for (const b of localBots) {
    const dir = join(realBotHome, b.name.toLowerCase()), realDir = await realpath(dir).catch(() => ''), onlyTool = Object.hasOwn(AGENT_TOOLS, b.agent) ? AGENT_TOOLS[b.agent] : '';
    if (!realDir || realDir !== dir || !inside(realDir, realBotHome) || !onlyTool) continue;
    const u = await sumTarget(realDir, onlyTool, '', '', true, onlyTool, ctx); if (u) outBots.set(b.name, u);
  }
  return {sessions: outSessions, bots: outBots, bytesRead: before - shared.remaining};
}
