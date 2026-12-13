import {STAGES, SAMPLE_LIMIT} from './snapshot.mjs';
import {PLOT} from './metadata.mjs';
import {ROW_LIMIT} from './progress.mjs';

export const DONE = STAGES.indexOf('accept');
export const TOOLS = {claude: 'Claude Code', codex: 'Codex', agy: 'Antigravity'};
export const TOOL_KEY = {'Claude Code': 'claude', Codex: 'codex', Antigravity: 'agy'};

const TIME_LIMIT = 1e11;
const STALE_SAMPLE_MS = 2 * 3600_000;
const SESSION = /^[\w.-]{1,128}$/;
const name = value => typeof value === 'string' && /^[a-zA-Z0-9][a-zA-Z0-9_.-]{0,127}$/.test(value) ? value : null;
const whole = (value, maximum) => Number.isSafeInteger(value) && value >= 0 && value <= maximum ? value : null;
const plain = value => value !== null && typeof value === 'object' && !Array.isArray(value);
const medianOf = arr => {
  if (!arr.length) return null;
  const s = [...arr].sort((a, b) => a - b);
  return Math.round(s[Math.floor(s.length / 2)]);
};

// Parse `spine-timing --since` lines over recent activity, matching exact active native sessions when provided.
export function parseRecent(output, activeNative = null) {
  const lines = output.split('\n').filter(line => line.trim());
  if (lines.length > ROW_LIMIT) throw Error('Recent row limit');
  const rows = new Map();
  let valid = 0;
  for (const line of lines) {
    let row;
    try { row = JSON.parse(line); } catch { continue; }
    if (!plain(row) || !Object.hasOwn(TOOLS, row.tool) || !plain(row.entered) || whole(row.start, TIME_LIMIT) === null) continue;
    if (row.name === null || row.name === 'private session') { valid++; continue; }
    if (!name(row.name)) continue;
    const session = typeof row.session === 'string' && SESSION.test(row.session) ? row.session : null;
    if (activeNative && !session) continue;
    valid++;
    const key = row.tool + ':' + row.name;
    if (activeNative && activeNative.get(key) !== session) continue;
    let rank = -1, stepStartedAt = null;
    for (const [stage, at] of Object.entries(row.entered)) {
      const r = STAGES.indexOf(stage), w = whole(at, TIME_LIMIT);
      if (r > rank && w !== null) { rank = r; stepStartedAt = w; }
    }
    if (rank < 0) continue;
    const prev = rows.get(key);
    const plot = typeof row.plot === 'string' && PLOT.test(row.plot) ? row.plot : prev?.plot ?? null;
    const startedAt = prev ? Math.min(prev.startedAt, row.start) : row.start;
    if (!prev || rank > prev.rank || (rank === prev.rank && stepStartedAt < prev.stepStartedAt)) {
      rows.set(key, {name: row.name, tool: row.tool, stage: STAGES[rank], rank, stepStartedAt, startedAt, plot});
    } else prev.startedAt = startedAt;
  }
  if (lines.length && !valid) throw Error('No valid recent row');
  return rows;
}

export function buildFleetMedians(medians) {
  const byStage = new Map();
  for (const [key, m] of medians) {
    if (!m) continue;
    const stage = key.slice(key.indexOf(':') + 1);
    if (!STAGES.includes(stage)) continue;
    const list = byStage.get(stage) ?? [];
    list.push(m);
    byStage.set(stage, list);
  }
  const fleet = new Map();
  for (const [stage, list] of byStage) {
    const fins = list.filter(m => m.toFinish !== null && m.estimateSessions > 0);
    const steps = list.filter(m => m.stepUsualSeconds !== null && m.stepUsualSessions > 0);
    if (!fins.length && !steps.length) continue;
    fleet.set(stage, {
      toFinish: medianOf(fins.map(m => m.toFinish)),
      estimateSessions: Math.min(SAMPLE_LIMIT, fins.reduce((sum, m) => sum + m.estimateSessions, 0)),
      stepUsualSeconds: medianOf(steps.map(m => m.stepUsualSeconds)),
      stepUsualSessions: Math.min(SAMPLE_LIMIT, steps.reduce((sum, m) => sum + m.stepUsualSessions, 0)),
    });
  }
  // Backfill earlier open stages lacking direct samples from the nearest cached later stage.
  for (let i = DONE - 1; i >= 0; i--) {
    if (fleet.has(STAGES[i])) continue;
    for (let j = i + 1; j < DONE; j++) {
      const later = fleet.get(STAGES[j]);
      if (later?.toFinish !== null && later?.estimateSessions > 0) {
        fleet.set(STAGES[i], {toFinish: later.toFinish, estimateSessions: later.estimateSessions, stepUsualSeconds: null, stepUsualSessions: 0});
        break;
      }
    }
  }
  return fleet;
}

export function mergeMedians(target, incoming, now) {
  for (const [k, m] of incoming) {
    const prev = target.get(k);
    if (prev && prev.estimateSessions > (m?.estimateSessions ?? 0) && now - (prev.updatedAt ?? 0) < STALE_SAMPLE_MS) continue;
    target.set(k, m ? {...m, updatedAt: now} : null);
  }
}

export function applyEstimate(base, stage, stepStartedAt, plot, meta) {
  const rank = STAGES.indexOf(stage), cacheKey = plot ? plot + ':' + stage : null;
  const hasCache = cacheKey !== null && meta.medians.has(cacheKey);
  const plotMed = hasCache ? meta.medians.get(cacheKey) : null;
  if (rank >= DONE) {
    return {row: {...base, expectedFinishAt: null, estimateSessions: 0, stepUsualSeconds: plotMed?.stepUsualSeconds ?? null, stepUsualSessions: plotMed?.stepUsualSessions ?? 0}, miss: null};
  }
  const m = plotMed && plotMed.toFinish !== null && plotMed.estimateSessions > 0 ? plotMed : meta.fleet.get(stage) ?? plotMed;
  const miss = cacheKey && !hasCache ? cacheKey : null;
  if (!m) {
    return {row: {...base, expectedFinishAt: null, estimateSessions: null, stepUsualSeconds: null, stepUsualSessions: null}, miss};
  }
  return {
    row: {
      ...base,
      expectedFinishAt: m.toFinish !== null && stepStartedAt !== null ? stepStartedAt + m.toFinish : null,
      estimateSessions: m.estimateSessions,
      stepUsualSeconds: m.stepUsualSeconds,
      stepUsualSessions: m.stepUsualSessions,
    },
    miss,
  };
}

export function mergeRecent(kept, recent, meta, liveByKey) {
  const merged = new Map(kept.map(r => [r.tool + ':' + r.name, r]));
  let miss = null;
  for (const [key, rec] of recent) {
    const prev = merged.get(key), live = liveByKey.get(key);
    if (!prev && !live) continue;
    const plot = rec.plot || live?.plot || meta.plots.get(key) || null;
    if (plot) meta.plots.set(key, plot);
    if (!prev) {
      const applied = applyEstimate({name: rec.name, tool: rec.tool, state: 'known', stage: rec.stage, stepStartedAt: rec.stepStartedAt,
        extraRounds: 0, startedAt: rec.startedAt, manager: null, managerHost: null}, rec.stage, rec.stepStartedAt, plot, meta);
      if (applied.miss) miss ??= applied.miss;
      merged.set(key, applied.row);
      continue;
    }
    const prevRank = STAGES.indexOf(prev.stage);
    const startedAt = prev.startedAt !== null ? Math.min(prev.startedAt, rec.startedAt) : rec.startedAt;
    // Never let a resumed fragment move a merged stage backward.
    if (!(rec.rank > prevRank && (prev.stepStartedAt === null || rec.stepStartedAt >= prev.stepStartedAt))) {
      merged.set(key, prev.state === 'known' && prev.expectedFinishAt === null && prevRank >= 0 && prevRank < DONE
        ? applyEstimate({...prev, startedAt}, prev.stage, prev.stepStartedAt, plot, meta).row
        : {...prev, startedAt});
      continue;
    }
    const applied = applyEstimate({...prev, state: 'known', stage: rec.stage, stepStartedAt: rec.stepStartedAt, startedAt}, rec.stage, rec.stepStartedAt, plot, meta);
    if (applied.miss) miss ??= applied.miss;
    merged.set(key, applied.row);
  }
  return {miss, rows: [...merged.values()]};
}
