import {open, opendir, realpath, rename, stat, unlink} from 'node:fs/promises';
import {constants} from 'node:fs';
import {randomUUID} from 'node:crypto';
import {basename, join, resolve, sep} from 'node:path';
import {homedir} from 'node:os';
import {STAGES, SAMPLE_LIMIT} from './snapshot.mjs';
import {PLOT} from './metadata.mjs';

export const HEAD_LIMIT = 384 * 1024, CACHE_FILE = 'progress-medians.json';
const CHUNK = 16384, TAIL_BYTES = 8192, TIME_LIMIT = 1e11, CACHE_LIMIT = 65536;
const LOOKBACK_MS = 30 * 86400_000, IDLE_MS = 1800_000, MIN_DUR = 60, MAX_DUR = 43200;
const MODE_LINE = /^Mode:\s*(spine|freeform)\s*$/im, UUID = /^[a-f0-9-]{36}$/;
const TS_RE = /"(?:timestamp|created_at)"\s*:\s*"(\d{4}-\d{2}-\d{2}T[^"]{8,40})"/;
const TOOLS = new Set(['claude', 'codex', 'agy']);
const inside = (path, root) => path.startsWith(resolve(root) + sep);
const whole = (v, max) => Number.isSafeInteger(v) && v >= 0 && v <= max ? v : null;
const plain = v => v !== null && typeof v === 'object' && !Array.isArray(v);
const median = arr => { if (!arr.length) return null; const s = [...arr].sort((a, b) => a - b); return Math.round(s[Math.floor(s.length / 2)]); };

function userText(rec) {
  if (rec?.type === 'USER_INPUT' && typeof rec.content === 'string') return {text: rec.content, direct: true};
  if (rec?.type === 'user' && rec.isMeta !== true) {
    const c = rec.message?.content;
    const text = typeof c === 'string' ? c : Array.isArray(c) ? c.filter(b => b?.type === 'text' && typeof b.text === 'string').map(b => b.text).join('\n') : '';
    return {text, direct: true};
  }
  if (rec?.type === 'event_msg' && rec.payload?.type === 'user_message' && typeof rec.payload.message === 'string') return {text: rec.payload.message, direct: false};
  if (rec?.type === 'response_item' && rec.payload?.type === 'message' && rec.payload.role === 'user' && Array.isArray(rec.payload.content))
    return {text: rec.payload.content.filter(b => typeof b?.text === 'string').map(b => b.text).join('\n'), direct: false};
  return null;
}

const isAssistant = rec => rec?.type === 'assistant' || rec?.type === 'PLANNER_RESPONSE' ||
  (rec?.type === 'response_item' && rec.payload?.type === 'message' && rec.payload.role === 'assistant');

// Stream up to HEAD_LIMIT (384 KiB) in 16 KiB chunks to extract declared mode and first-record startedAt without exporting text.
export async function readTranscriptHead(path, root, budget, maxBytes = HEAD_LIMIT) {
  if (budget && budget.remaining <= 0) return {ok: false, mode: '', startedAt: null};
  let file;
  try {
    const actual = await realpath(path);
    if (actual !== resolve(path) || !inside(actual, root)) return {ok: true, mode: '', startedAt: null};
    file = await open(path, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
    const info = await file.stat();
    if (!info.isFile() || info.uid !== process.getuid?.()) return {ok: true, mode: '', startedAt: null};
    const cap = Math.min(info.size, maxBytes), buf = Buffer.alloc(CHUNK);
    let pos = 0, carry = '', startedAt = null, mode = '', users = 0, done = false, budgetCut = false;
    const inspect = line => {
      if (!line.trim()) return;
      if (startedAt === null) { const m = TS_RE.exec(line); if (m) { const t = Date.parse(m[1]); if (Number.isFinite(t)) startedAt = whole(Math.round(t / 1000), TIME_LIMIT); } }
      let rec; try { rec = JSON.parse(line); } catch { return; }
      if (isAssistant(rec)) { done = true; return; }
      const u = userText(rec);
      if (!u || !u.text.trim()) return;
      users++;
      const mm = u.text.slice(0, 4096).match(MODE_LINE);
      if (mm) { mode = mm[1].toLowerCase(); done = true; }
      else if (u.direct || users >= 4) done = true;
    };
    while (pos < cap && !done) {
      const avail = budget ? Math.min(CHUNK, cap - pos, budget.remaining) : Math.min(CHUNK, cap - pos);
      if (avail <= 0) { budgetCut = true; break; }
      if (budget) budget.remaining -= avail;
      let bytesRead = 0;
      try { ({bytesRead} = await file.read(buf, 0, avail, pos)); }
      finally { if (budget) budget.remaining += avail - bytesRead; }
      if (!bytesRead) break;
      pos += bytesRead;
      const lines = (carry + buf.subarray(0, bytesRead).toString('utf8')).split('\n');
      carry = lines.pop();
      for (const line of lines) { inspect(line); if (done) break; }
    }
    if (!done && !budgetCut && pos === info.size && carry.trim()) inspect(carry);
    return {ok: done || (!budgetCut && pos >= maxBytes), mode, startedAt};
  } catch { return {ok: true, mode: '', startedAt: null}; } finally { await file?.close(); }
}

export async function readTranscriptMode(path, root, budget) { const {ok, mode} = await readTranscriptHead(path, root, budget); return {ok, mode}; }

// Read bounded head + 8 KiB tail of one finished transcript to measure freeform duration (seconds) with zero text exported.
async function sampleFreeform(path, root, maxHead, budget) {
  let file;
  try {
    const actual = await realpath(path);
    if (actual !== resolve(path) || !inside(actual, root)) return null;
    file = await open(path, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
    const info = await file.stat();
    if (!info.isFile() || info.uid !== process.getuid?.() || info.size < 500) return null;
    const headLen = Math.min(info.size, maxHead, budget.remaining);
    if (headLen <= 0) return null;
    const buf = Buffer.alloc(headLen); budget.remaining -= headLen; let bytesRead = 0;
    try { ({bytesRead} = await file.read(buf, 0, headLen, 0)); } finally { budget.remaining += headLen - bytesRead; }
    const raw = buf.subarray(0, bytesRead).toString('utf8');
    if (raw.slice(0, 4096).includes('"codex_exec"') || raw.slice(0, 4096).includes('"guardian_review"')) return null;
    let startedAt = null, mode = '', cwd = '', users = 0;
    for (const line of raw.split('\n')) {
      if (!line.trim()) continue;
      if (startedAt === null) { const m = TS_RE.exec(line); if (m) { const t = Date.parse(m[1]); if (Number.isFinite(t)) startedAt = whole(Math.round(t / 1000), TIME_LIMIT); } }
      if (!cwd && line.includes('"cwd"')) { const cm = /"cwd"\s*:\s*"([^"\\]{1,512})"/.exec(line); if (cm) cwd = cm[1]; }
      let rec; try { rec = JSON.parse(line); } catch { continue; }
      if (isAssistant(rec)) break;
      const u = userText(rec);
      if (!u || !u.text.trim()) continue;
      users++;
      const mm = u.text.slice(0, 4096).match(MODE_LINE);
      if (mm) { mode = mm[1].toLowerCase(); break; }
      if (u.direct || users >= 4) break;
    }
    if (mode !== 'freeform' || startedAt === null || cwd.includes('/slopmeister/checks/')) return null;
    const tailLen = Math.min(info.size, TAIL_BYTES, budget.remaining);
    if (tailLen <= 0) return null;
    const tBuf = Buffer.alloc(tailLen); budget.remaining -= tailLen; let tailRead = 0;
    try { ({bytesRead: tailRead} = await file.read(tBuf, 0, tailLen, info.size - tailLen)); } finally { budget.remaining += tailLen - tailRead; }
    let endedAt = null;
    for (const line of tBuf.subarray(0, tailRead).toString('utf8').split('\n').reverse()) {
      const m = TS_RE.exec(line);
      if (m) { const t = Date.parse(m[1]); if (Number.isFinite(t)) { endedAt = whole(Math.round(t / 1000), TIME_LIMIT); break; } }
    }
    if (endedAt === null) return null;
    const dur = endedAt - startedAt;
    return dur >= MIN_DUR && dur <= MAX_DUR ? {dur, wsName: basename(cwd || '')} : null;
  } catch { return null; } finally { await file?.close(); }
}

const eligible = (st, cutoff, idleFloor, minSize = 500) => st?.isFile() && st.size >= minSize &&
  st.mtimeMs >= cutoff && st.mtimeMs <= idleFloor && (!(st.birthtimeMs > 0) || st.mtimeMs < st.birthtimeMs || st.mtimeMs - st.birthtimeMs >= MIN_DUR * 1000);

// Scan bounded recent finished freeform transcripts off the scan path to seed plot, tool and fleet median durations.
export async function scanFreeformMedians(options = {}) {
  const home = options.home ?? homedir(), now = options.now ?? Date.now();
  const cutoff = now - LOOKBACK_MS, idleFloor = now - (options.idleMs ?? IDLE_MS);
  const active = options.activeIds instanceof Set ? options.activeIds : new Set();
  const knownPlots = options.knownPlots instanceof Set ? options.knownPlots : new Set();
  const cRoot = join(options.claudeHome ?? join(home, '.claude'), 'projects');
  const xRoot = join(options.codexHome ?? join(home, '.codex'), 'sessions');
  const aRoot = join(options.agyHome ?? join(home, '.gemini/antigravity-cli'), 'brain');
  const cFiles = [], xFiles = [], aFiles = [];
  try {
    let dirs = 0;
    for await (const d of await opendir(cRoot)) {
      if (++dirs > 300 || !d.isDirectory() || d.name.includes('-slopmeister-checks-')) continue;
      let files = 0;
      try {
        for await (const f of await opendir(join(cRoot, d.name))) {
          if (++files > 100 || !f.isFile() || !f.name.endsWith('.jsonl')) continue;
          const sid = f.name.slice(0, -6);
          if (!UUID.test(sid) || active.has(sid)) continue;
          const p = join(cRoot, d.name, f.name), st = await stat(p).catch(() => null);
          if (eligible(st, cutoff, idleFloor)) cFiles.push({p, m: st.mtimeMs});
        }
      } catch { /* unreadable project dir */ }
    }
  } catch { /* claude store absent */ }
  for (let day = 0; day < 30 && xFiles.length < 100; day++) {
    const dt = new Date(now - day * 86400_000), dir = join(xRoot, String(dt.getUTCFullYear()), String(dt.getUTCMonth() + 1).padStart(2, '0'), String(dt.getUTCDate()).padStart(2, '0'));
    try { for await (const e of await opendir(dir)) {
      if (!e.isFile() || !e.name.endsWith('.jsonl')) continue;
      const m = /([a-f0-9-]{36})\.jsonl$/.exec(e.name); if (m && active.has(m[1])) continue;
      const p = join(dir, e.name), st = await stat(p).catch(() => null);
      if (eligible(st, cutoff, idleFloor, 500)) xFiles.push({p, m: st.mtimeMs});
    } } catch { /* date dir absent */ }
  }
  try { let dirs = 0; for await (const e of await opendir(aRoot)) {
    if (++dirs > 500 || !e.isDirectory() || !UUID.test(e.name) || active.has(e.name)) continue;
    const p = join(aRoot, e.name, '.system_generated/logs/transcript.jsonl'), st = await stat(p).catch(() => null);
    if (eligible(st, cutoff, idleFloor)) aFiles.push({p, m: st.mtimeMs});
  } } catch { /* agy store absent */ }
  for (const list of [cFiles, xFiles, aFiles]) list.sort((a, b) => b.m - a.m);
  const byPlot = new Map(), byTool = new Map(), all = [];
  const specs = [['claude', cRoot, cFiles.slice(0, 50), 32768, 1.5 * 1024 * 1024],
    ['codex', xRoot, xFiles.slice(0, 20), 320 * 1024, 2.0 * 1024 * 1024],
    ['agy', aRoot, aFiles.slice(0, 40), 32768, 1.0 * 1024 * 1024]];
  for (const [tool, root, list, maxHead, maxBytes] of specs) {
    const budget = {remaining: maxBytes}, toolDurs = [];
    for (const item of list) {
      if (budget.remaining <= 0) break;
      const s = await sampleFreeform(item.p, root, maxHead, budget);
      if (!s) continue;
      toolDurs.push(s.dur); all.push(s.dur);
      const prefix = s.wsName.split('-')[0];
      if (PLOT.test(prefix) && knownPlots.has(prefix)) {
        if (!byPlot.has(prefix)) byPlot.set(prefix, []);
        byPlot.get(prefix).push(s.dur);
      }
    }
    if (toolDurs.length) byTool.set(tool, {medianSeconds: median(toolDurs), sessions: Math.min(toolDurs.length, SAMPLE_LIMIT)});
  }
  const plotOut = Object.fromEntries([...byPlot].map(([p, arr]) => [p, {medianSeconds: median(arr), sessions: Math.min(arr.length, SAMPLE_LIMIT)}]));
  return {byPlot: plotOut, byTool: Object.fromEntries(byTool), fleet: all.length ? {medianSeconds: median(all), sessions: Math.min(all.length, SAMPLE_LIMIT)} : null};
}

const validSpine = m => m === null ? null : plain(m) ? {
  toFinish: whole(m.toFinish, TIME_LIMIT), estimateSessions: whole(m.estimateSessions, SAMPLE_LIMIT),
  stepUsualSeconds: whole(m.stepUsualSeconds, TIME_LIMIT), stepUsualSessions: whole(m.stepUsualSessions, SAMPLE_LIMIT),
  updatedAt: whole(m.updatedAt, TIME_LIMIT * 1000) ?? 0} : undefined;
const validFree = m => plain(m) && whole(m.medianSeconds, MAX_DUR) >= MIN_DUR && whole(m.sessions, SAMPLE_LIMIT) > 0
  ? {medianSeconds: m.medianSeconds, sessions: m.sessions} : null;

export function sanitizeMedianCache(raw, allowedPlots = null) {
  if (!plain(raw) || raw.version !== 1) return null;
  const allow = allowedPlots instanceof Set ? allowedPlots : null;
  const spine = {}, fleet = {}, freePlot = {}, freeTool = {};
  if (plain(raw.spine)) for (const [k, v] of Object.entries(raw.spine).slice(0, 400)) {
    const parts = k.split(':');
    if (parts.length === 2 && PLOT.test(parts[0]) && STAGES.includes(parts[1]) && (!allow || allow.has(parts[0]))) {
      const ok = validSpine(v); if (ok !== undefined) spine[k] = ok;
    }
  }
  if (plain(raw.fleet)) for (const [stage, v] of Object.entries(raw.fleet).slice(0, 32)) {
    if (STAGES.includes(stage)) { const ok = validSpine(v); if (ok) fleet[stage] = ok; }
  }
  if (plain(raw.freeform?.byPlot)) for (const [plot, v] of Object.entries(raw.freeform.byPlot).slice(0, 100)) {
    const ok = PLOT.test(plot) && (!allow || allow.has(plot)) ? validFree(v) : null; if (ok) freePlot[plot] = ok;
  }
  if (plain(raw.freeform?.byTool)) for (const [tool, v] of Object.entries(raw.freeform.byTool).slice(0, 10)) {
    const ok = TOOLS.has(tool) ? validFree(v) : null; if (ok) freeTool[tool] = ok;
  }
  return {version: 1, updatedAt: whole(raw.updatedAt, TIME_LIMIT * 1000) ?? 0, spine, fleet,
    freeform: {byPlot: freePlot, byTool: freeTool, fleet: validFree(raw.freeform?.fleet)}};
}

export async function readMedianCache(directory, allowedPlots = null) {
  if (typeof directory !== 'string' || !directory) return null;
  let file;
  try {
    file = await open(join(directory, CACHE_FILE), constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
    const info = await file.stat();
    if (!info.isFile() || info.uid !== process.getuid?.() || info.mode & 0o077 || info.size > CACHE_LIMIT) return null;
    return sanitizeMedianCache(JSON.parse(await file.readFile('utf8')), allowedPlots);
  } catch { return null; } finally { await file?.close(); }
}

export async function writeMedianCache(directory, data, allowedPlots = null) {
  if (typeof directory !== 'string' || !directory) return;
  const clean = sanitizeMedianCache(data, allowedPlots);
  if (!clean) return;
  const body = JSON.stringify(clean);
  if (Buffer.byteLength(body) > CACHE_LIMIT) return;
  const temporary = join(directory, `.medians-${randomUUID()}`);
  let file;
  try {
    file = await open(temporary, constants.O_WRONLY | constants.O_CREAT | constants.O_EXCL | constants.O_NOFOLLOW, 0o600);
    await file.writeFile(body); await file.close(); await rename(temporary, join(directory, CACHE_FILE));
  } catch { await file?.close().catch(() => {}); await unlink(temporary).catch(() => {}); }
}
