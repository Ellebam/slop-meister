import {isAbsolute} from 'node:path';
import {STAGES} from './snapshot.mjs';
import {PLOT} from './metadata.mjs';
import {INTERVAL, RUN_LIMIT, OUTPUT_LIMIT, DEADLINE, KEEP, runChild, readProgress} from './progress.mjs';
import {scanFreeformMedians, readMedianCache, writeMedianCache} from './progress-history.mjs';
import {DONE, TOOLS, TOOL_KEY, parseRecent, buildFleetMedians, mergeMedians, applyEstimate, mergeRecent} from './progress-merge.mjs';

export {parseRecent};

// Plot medians change slowly, so the full 30-day scan refreshes asynchronously every 30 minutes while 60-second polls read only recent activity.
export const MEDIAN_INTERVAL = 30 * 60 * 1000;
export const FAST_WINDOW = 600;
const FAST_MAX = 3600;

export async function runRecent(program, limit, signal, since) {
  try {
    return (await runChild(program, ['spine-timing', '--since', since], {timeout: limit, maxBuffer: OUTPUT_LIMIT, signal})).stdout;
  } catch {
    return null;
  }
}

// Owns persisted plot/freeform medians, fast 60-second recent polls, and non-blocking background --live refreshes.
export function createProgressPoller(options = {}) {
  const clock = options.clock ?? Date.now;
  const medianInterval = options.medianInterval ?? MEDIAN_INTERVAL;
  const useFast = !options.run || Boolean(options.fast);
  const directory = options.directory ?? '';
  const freeformScan = options.scanFreeform === false
    ? null
    : (options.scanFreeform ?? (!options.run && !options.fast || options.home ? scanFreeformMedians : null));
  let progress = {at: 0, status: 'unavailable', rows: []}, progressIdentity = new Map(), progressAt = -Infinity;
  let mediansAt = -Infinity, freeformAt = -Infinity, diskLoaded = false;
  let bgLive = null, bgRecent = null, bgFreeform = null;
  const meta = {medians: new Map(), fleet: new Map(), plots: new Map(), freeform: {byPlot: {}, byTool: {}, fleet: null}};
  let liveInfo = new Map(), knownPlots = new Set(), inputSig = null, lastRecentSig = null;

  const apply = (reading, key) => {
    if (reading.status === 'unavailable' && ['read', 'kept'].includes(progress.status) && clock() - progress.at < KEEP) {
      progress = {...progress, status: 'kept'};
    } else {
      progress = reading;
      progressIdentity = key;
    }
  };
  const visibleFreeform = () => ({
    byPlot: Object.fromEntries(Object.entries(meta.freeform.byPlot || {}).filter(([p]) => knownPlots.has(p))),
    byTool: meta.freeform.byTool || {},
    fleet: meta.freeform.fleet ?? null,
  });
  const saveCache = () => directory
    ? writeMedianCache(directory, {version: 1, updatedAt: clock(), spine: Object.fromEntries(meta.medians), fleet: Object.fromEntries(meta.fleet), freeform: visibleFreeform()}, knownPlots)
    : Promise.resolve();

  const triggerLive = (program, key, missKey = null) => {
    if (bgLive || options.signal?.aborted) return;
    const nextMeta = {medians: new Map(), plots: new Map()};
    bgLive = (async () => {
      try {
        const reading = await readProgress(null, {...options, program, now: clock(), meta: nextMeta});
        if (reading.status !== 'read') return;
        const now = reading.at;
        for (const p of nextMeta.plots.values()) knownPlots.add(p);
        for (const k of nextMeta.medians.keys()) knownPlots.add(k.slice(0, k.indexOf(':')));
        mergeMedians(meta.medians, nextMeta.medians, now);
        if (missKey && !meta.medians.has(missKey)) meta.medians.set(missKey, null);
        meta.fleet = buildFleetMedians(meta.medians);
        for (const [k, p] of nextMeta.plots) meta.plots.set(k, p);
        mediansAt = now;
        // Merge fresher live rows without regressing any stage already advanced by fast polls or overwriting stronger cached medians.
        const merged = new Map(progress.rows.map(r => [r.tool + ':' + r.name, r]));
        for (const rawRow of reading.rows) {
          const k = rawRow.tool + ':' + rawRow.name, cur = merged.get(k);
          const plot = nextMeta.plots.get(k) || meta.plots.get(k) || null;
          const row = rawRow.state === 'known' && STAGES.includes(rawRow.stage)
            ? applyEstimate(rawRow, rawRow.stage, rawRow.stepStartedAt, plot, meta).row
            : rawRow;
          if (!cur || STAGES.indexOf(row.stage) >= STAGES.indexOf(cur.stage)) merged.set(k, row);
        }
        progress = {at: now, status: 'read', rows: [...merged.values()]};
        progressIdentity = new Map([...key, ...progressIdentity]);
        await saveCache();
      } catch { /* background refresh failures keep existing medians and rows */ } finally { bgLive = null; }
    })();
  };

  return {
    get at() { return progressAt; },
    async flush() { await Promise.all([bgRecent, bgLive, bgFreeform]); },
    async poll(identity) {
      progressAt = clock();
      const key = new Map(identity), live = new Map(liveInfo), program = options.program ?? process.env.IKARUS_SLOPMEISTER ?? '';
      if (!diskLoaded) {
        diskLoaded = true;
        const cached = await readMedianCache(directory, knownPlots);
        if (cached) {
          for (const [k, v] of Object.entries(cached.spine)) meta.medians.set(k, v);
          meta.fleet = buildFleetMedians(meta.medians);
          for (const [st, v] of Object.entries(cached.fleet)) if (!meta.fleet.has(st)) meta.fleet.set(st, v);
          if (cached.freeform) meta.freeform = cached.freeform;
          if (cached.updatedAt > 0 && meta.medians.size) mediansAt = cached.updatedAt;
        }
      }
      if (freeformScan && !bgFreeform && !options.signal?.aborted && (freeformAt === -Infinity || progressAt < freeformAt || progressAt - freeformAt >= medianInterval)) {
        freeformAt = progressAt;
        const activeIds = new Set([...live.values()].map(i => i.nativeId).filter(Boolean));
        const plotsSnap = new Set(knownPlots);
        bgFreeform = (async () => {
          try {
            const scanned = await freeformScan({home: options.home, agyHome: options.agyHome, codexHome: options.codexHome, claudeHome: options.claudeHome, activeIds, knownPlots: plotsSnap, now: progressAt});
            if (scanned && (scanned.fleet || Object.keys(scanned.byTool || {}).length)) { meta.freeform = scanned; await saveCache(); }
          } catch { /* freeform scan failure keeps existing medians */ } finally { bgFreeform = null; }
        })();
      }
      if (!isAbsolute(program)) { progress = {at: progressAt, status: 'off', rows: []}; progressIdentity = key; return; }
      if (!useFast) { apply(await readProgress(null, {...options, now: clock(), meta: null}), key); return; }
      const sameKeys = new Set([...live].filter(([id]) => key.get(id) === progressIdentity.get(id)).map(([, info]) => info.key));
      const kept = progress.rows.filter(r => sameKeys.has(r.tool + ':' + r.name));
      const activeNative = new Map(), liveByKey = new Map();
      for (const info of live.values()) {
        const dup = activeNative.has(info.key);
        activeNative.set(info.key, dup ? null : info.nativeId);
        if (!dup) liveByKey.set(info.key, info);
        else liveByKey.delete(info.key);
      }
      const sig = inputSig;
      const mediansDue = mediansAt === -Infinity || progressAt < mediansAt || progressAt - mediansAt >= medianInterval;
      if (sig !== null && sig === lastRecentSig && progress.status === 'read') {
        progress = {at: clock(), status: 'read', rows: kept};
        progressIdentity = key;
        if (mediansDue) triggerLive(program, key, null);
        return;
      }
      const windowSec = Math.min(FAST_MAX, Math.max(FAST_WINDOW, Math.ceil(Math.max(0, progressAt - (progress.at || progressAt)) / 1000) + 60));
      const sinceIso = new Date(progressAt - windowSec * 1000).toISOString();
      const applyRecent = output => {
        let merged;
        const curKept = progress.rows.filter(r => sameKeys.has(r.tool + ':' + r.name));
        try {
          if (output === null) throw Error('Recent reading failed');
          merged = mergeRecent(curKept, parseRecent(output, activeNative), meta, liveByKey);
        } catch { apply({at: clock(), status: 'unavailable', rows: []}, key); return; }
        progress = {at: clock(), status: 'read', rows: merged.rows};
        progressIdentity = key;
        lastRecentSig = sig;
        const mergedKeys = new Set(merged.rows.map(r => r.tool + ':' + r.name));
        const missingLive = [...liveByKey].some(([k, info]) => !info.freeform && !mergedKeys.has(k));
        if (mediansDue || Boolean(merged.miss) || missingLive) triggerLive(program, key, merged.miss);
      };
      if (options.fast) { applyRecent(await options.fast(program, Math.min(RUN_LIMIT, DEADLINE), options.signal, sinceIso)); return; }
      if (bgRecent || options.signal?.aborted) return;
      bgRecent = (async () => {
        try { applyRecent(await runRecent(program, Math.min(RUN_LIMIT, DEADLINE), options.signal, sinceIso)); }
        catch { /* background recent failure keeps existing rows */ } finally { bgRecent = null; }
      })();
      if (!['read', 'kept'].includes(progress.status)) await bgRecent;
    },
    forResult(result, identity) {
      liveInfo = new Map(result.sessions.filter(s => s.status === 'connected' && identity.has(s.id) && Object.hasOwn(TOOL_KEY, s.tool))
        .map(s => [s.id, {key: TOOL_KEY[s.tool] + ':' + s.name, nativeId: s.nativeId, freeform: s.mode === 'freeform', spine: s.mode === 'spine', plot: PLOT.test(s.plot || '') ? s.plot : null}]));
      for (const info of liveInfo.values()) if (info.plot) knownPlots.add(info.plot);
      const hasOffsets = Boolean(result.cursors && typeof result.cursors === 'object') &&
        result.sessions.some(s => s.status === 'connected' && s.nativeId && Number.isSafeInteger(result.cursors[s.nativeId]?.offset));
      inputSig = hasOffsets ? [...liveInfo].filter(([, info]) => !info.freeform).sort(([a], [b]) => a.localeCompare(b))
        .map(([id, info]) => `${id}|${info.key}|${info.nativeId}|${info.spine ? 1 : 0}|${result.cursors[info.nativeId]?.ino ?? ''}|${result.cursors[info.nativeId]?.offset ?? ''}`).join('\n') : null;
      const stale = clock() < progress.at || clock() - progress.at >= (progress.status === 'kept' ? KEEP : INTERVAL + RUN_LIMIT);
      const matched = stale ? [] : progress.rows.filter(row => result.sessions.some(s => s.status !== 'orphaned' && identity.has(s.id) &&
        identity.get(s.id) === progressIdentity.get(s.id) && s.name === row.name && s.tool === TOOLS[row.tool]));
      const byKey = new Map(matched.map(r => [r.tool + ':' + r.name, r]));
      const out = matched.map(row => {
        const rank = STAGES.indexOf(row.stage);
        const fm = row.state === 'known' && row.expectedFinishAt === null && rank >= 0 && rank < DONE ? meta.fleet.get(row.stage) : null;
        return fm ? {...row, expectedFinishAt: row.stepStartedAt !== null && fm.toFinish !== null ? row.stepStartedAt + fm.toFinish : null,
          estimateSessions: fm.estimateSessions, stepUsualSeconds: fm.stepUsualSeconds, stepUsualSessions: fm.stepUsualSessions} : row;
      });
      // Give newly launched spine sessions (within FAST_WINDOW) an immediate 'frame' bar only on a fresh successful timing reading.
      const nowSec = Math.floor(clock() / 1000);
      if (!stale && progress.status === 'read') for (const s of result.sessions) {
        if (s.status !== 'connected' || s.mode !== 'spine' || !Object.hasOwn(TOOL_KEY, s.tool) || !Number.isSafeInteger(s.startedAt) || s.startedAt <= 0) continue;
        if (nowSec - s.startedAt < 0 || nowSec - s.startedAt > FAST_WINDOW) continue;
        const tool = TOOL_KEY[s.tool], k = tool + ':' + s.name;
        if (byKey.has(k)) continue;
        const plot = PLOT.test(s.plot || '') ? s.plot : null;
        const applied = applyEstimate({name: s.name, tool, state: 'known', stage: 'frame', stepStartedAt: s.startedAt, extraRounds: 0, startedAt: s.startedAt, manager: null, managerHost: null}, 'frame', s.startedAt, plot, meta);
        if (applied.row.expectedFinishAt !== null) { out.push(applied.row); byKey.set(k, applied.row); }
      }
      const freeform = visibleFreeform();
      if (stale) return {at: progressAt, status: progress.status === 'off' ? 'off' : 'unavailable', rows: out, freeform};
      return {...progress, rows: out, freeform};
    },
  };
}
