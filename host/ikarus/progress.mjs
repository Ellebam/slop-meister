import {spawn} from 'node:child_process';
import {isAbsolute} from 'node:path';
import {STAGES, SAMPLE_LIMIT, isHost} from './snapshot.mjs';
import {PLOT} from './metadata.mjs';

// The Slopmeister timing reading says where each session stands in its task. It only reads, and it is slow, so one reading serves a minute.
export const INTERVAL = 60000, RUN_LIMIT = 20000, OUTPUT_LIMIT = 256 * 1024, ROW_LIMIT = 200;
// The progress and history readings of one collection share this deadline.
export const DEADLINE = 2 * RUN_LIMIT;
// A failed reading keeps the last good rows this long after their reading.
export const KEEP = 300000;
const SHORTEST = 1000, TIME_LIMIT = 1e11;
const name = value => typeof value === 'string' && /^[a-zA-Z0-9][a-zA-Z0-9_.-]{0,127}$/.test(value) ? value : null;
const whole = (value, maximum) => Number.isSafeInteger(value) && value >= 0 && value <= maximum ? value : null;

const sameRow = (a, b) => a.state === b.state && a.stage === b.stage && a.stepStartedAt === b.stepStartedAt &&
  a.expectedFinishAt === b.expectedFinishAt && a.extraRounds === b.extraRounds && a.startedAt === b.startedAt &&
  a.estimateSessions === b.estimateSessions && a.stepUsualSeconds === b.stepUsualSeconds &&
  a.stepUsualSessions === b.stepUsualSessions && a.manager === b.manager && a.managerHost === b.managerHost;

// The timing source can withhold a name. That row cannot bind a stage. A malformed row is left out, so one bad row cannot hide the others.
// Output with rows but none that passes reads unavailable, so it cannot pass for a host without tasks.
export function parseProgress(output, meta = null) {
  const lines = output.split('\n').filter(line => line.trim());
  if (lines.length > ROW_LIMIT) throw Error('Progress row limit');
  const rows = new Map(), twice = new Set(), rowPlots = new Map(); let valid = 0;
  for (const line of lines) {
    let row; try { row = JSON.parse(line); } catch { continue; }
    if (row === null || typeof row !== 'object' || !['claude', 'codex', 'agy'].includes(row.tool)) continue;
    if (row.name === null) { valid++; continue; }
    if (!name(row.name) || (row.stage != null && typeof row.stage !== 'string')) continue;
    valid++;
    const key = row.tool + ':' + row.name, stage = STAGES.includes(row.stage) ? row.stage : null;
    const plot = typeof row.plot === 'string' && PLOT.test(row.plot) ? row.plot : null;
    const entry = {name: row.name, tool: row.tool, state: row.state === 'known' && stage ? 'known' : 'unknown', stage,
      stepStartedAt: whole(row.step_started_at, TIME_LIMIT), expectedFinishAt: whole(row.expected_finish_at, TIME_LIMIT),
      extraRounds: whole(row.extra_rounds, 1000), startedAt: whole(row.started_at, TIME_LIMIT), estimateSessions: whole(row.estimate_sessions, SAMPLE_LIMIT),
      stepUsualSeconds: whole(row.step_usual_seconds, TIME_LIMIT), stepUsualSessions: whole(row.step_usual_sessions, SAMPLE_LIMIT),
      manager: name(row.manager),
      managerHost: isHost(row.manager_host) ? row.manager_host : null};
    // Identical rows (e.g. a second terminal tab open in the same worktree) collapse to one; conflicting rows stay ambiguous.
    if (rows.has(key)) { if (!sameRow(rows.get(key), entry) || (rowPlots.get(key) ?? null) !== plot) twice.add(key); continue; }
    if (plot) rowPlots.set(key, plot);
    rows.set(key, entry);
  }
  if (lines.length && !valid) throw Error('No valid progress row');
  // Two rows with one name cannot be told apart. Both read unknown.
  for (const key of twice) { rows.delete(key); rowPlots.delete(key); }
  if (meta) for (const [key, entry] of rows) if (rowPlots.has(key)) {
    const plot = rowPlots.get(key); meta.plots.set(key, plot);
    if (entry.state === 'known') meta.medians.set(plot + ':' + entry.stage, {toFinish: entry.expectedFinishAt !== null && entry.stepStartedAt !== null ? entry.expectedFinishAt - entry.stepStartedAt : null,
      estimateSessions: entry.estimateSessions, stepUsualSeconds: entry.stepUsualSeconds, stepUsualSessions: entry.stepUsualSessions});
  }
  return [...rows.values()];
}

// A killed child normally closes at once. Its close can still fail to come, when its exit report is lost or a process outside the group holds its pipe.
const GRACE = 1000;

// Reap the whole owned group before releasing the single external-reader slot, but wait at most the grace after a kill.
export function runChild(program, args, {timeout, maxBuffer, signal, input = ''}) {
  if (signal?.aborted) return Promise.reject(Error('Read cancelled'));
  return new Promise((resolve, reject) => {
    // A negative code tells the send that the child never ran.
    const unstarted = error => reject(Object.assign(Error('Source process did not start'), {stdout: '', stderr: '', exitCode: error.errno ?? -1}));
    let child;
    try { child = spawn(program, args, {detached: true, stdio: [input ? 'pipe' : 'ignore', 'pipe', 'pipe']}); } catch (error) { return unstarted(error); }
    const out = [], err = []; let bytes = 0, failed = false, grace;
    const finish = code => {
      clearTimeout(timer); clearTimeout(grace); signal?.removeEventListener('abort', stop);
      const result = {stdout: Buffer.concat(out).toString('utf8'), stderr: Buffer.concat(err).toString('utf8')};
      if (failed || code !== 0) reject(Object.assign(Error('Source process unavailable'), result, {exitCode: code})); else resolve(result);
    };
    // Release the handles too, so a process that outlives the kill cannot keep the collector from ending.
    const abandon = () => { for (const stream of child.stdio) stream?.destroy(); child.unref(); finish(); };
    const stop = () => { failed = true; grace ??= setTimeout(abandon, GRACE);
      if (child.pid) try { process.kill(-child.pid, 'SIGKILL'); } catch { /* Already reaped. */ } };
    const timer = setTimeout(stop, timeout);
    signal?.addEventListener('abort', stop, {once: true});
    for (const [stream, parts] of [[child.stdout, out], [child.stderr, err]]) stream?.on('data', part => {
      bytes += part.length; if (bytes > maxBuffer) stop(); else parts.push(part);
    });
    if (child.stdin) { child.stdin.on('error', stop); child.stdin.end(input); }
    // A spawn that fails leaves no process ID, also with its pipes in place, such as for a missing program. A close may never follow, so it ends here.
    child.on('error', error => { failed = true; if (child.pid !== undefined) return;
      clearTimeout(timer); signal?.removeEventListener('abort', stop); for (const stream of child.stdio ?? []) stream?.destroy(); unstarted(error); });
    child.on('close', finish);
  });
}

// The reading runs in its own process group. On a timeout or too much output the whole group is killed, and the call returns when the program is reaped or at most the grace later.
export async function runProgress(program, limit, signal) {
  try { return (await runChild(program, ['spine-timing', '--live'], {timeout: limit, maxBuffer: OUTPUT_LIMIT, signal})).stdout; }
  catch { return null; }
}

export async function readProgress(previous, options = {}) {
  const now = options.now ?? Date.now(), program = options.program ?? process.env.IKARUS_SLOPMEISTER ?? '';
  if (!isAbsolute(program)) return {at: now, status: 'off', rows: []};
  if (previous && Number.isFinite(previous.at) && now >= previous.at && now - previous.at < INTERVAL && Array.isArray(previous.rows) &&
    ['read', 'unavailable'].includes(previous.status)) return previous;
  const limit = Math.min(RUN_LIMIT, DEADLINE - (options.elapsed ?? 0));
  // Too little time is left in this collection. The next one tries again.
  if (limit < SHORTEST) return {at: previous?.at ?? 0, status: 'unavailable', rows: []};
  const output = await (options.run ?? runProgress)(program, limit, options.signal);
  try { if (output === null) throw Error('Progress reading failed'); return {at: now, status: 'read', rows: parseProgress(output, options.meta)}; }
  catch { return {at: now, status: 'unavailable', rows: []}; }
}

// The Slopmeister history says which tasks reached harvest. It changes rarely and is slower than the timing reading, so one reading serves five minutes.
// It lists records that started in the last two days. The Board shows the tasks that ended on the viewer's day, so a day's start is always inside.
// A local day lasts up to 25 hours at a clock change, so the collector keeps 26 hours of harvests.
export const HISTORY_INTERVAL = 300000, HISTORY_OUTPUT_LIMIT = 1024 * 1024, HISTORY_WINDOW = 48 * 3600, DONE_WINDOW = 26 * 3600;
// The next reading waits for the first progress read after the interval and then runs for at most the run limit.
export const HISTORY_AGE = HISTORY_INTERVAL + INTERVAL + 2 * RUN_LIMIT;
// Slopmeister's own working time: the operator's waits are left out.
const WORKING = ['model', 'tool', 'gate', 'wait_process', 'approval'], TOOLS = {claude: 'Claude Code', codex: 'Codex', agy: 'Antigravity'};
const plain = value => value !== null && typeof value === 'object' && !Array.isArray(value);

// Fragments of one task share its tool and folder name. Slopmeister withholds a private name or repository as null; a name it cannot prove safe stays withheld here too.
// A task without a name cannot be joined across fragments, so each fragment is its own task. Malformed rows and too many rows invalidate the reading.
export function parseFinished(output, now) {
  const lines = output.split('\n').filter(line => line.trim());
  if (lines.length > ROW_LIMIT) throw Error('History row limit');
  const tasks = new Map();
  for (const line of lines) {
    const row = JSON.parse(line);
    if (!plain(row) || !Object.hasOwn(TOOLS, row.tool) || typeof row.session !== 'string' || !/^[\w.-]{1,128}$/.test(row.session) || whole(row.start, TIME_LIMIT) === null ||
      whole(row.end, TIME_LIMIT) === null || row.end < row.start || !plain(row.stages) || !plain(row.entered) ||
      (row.entered.finalize !== undefined && whole(row.entered.finalize, TIME_LIMIT) === null)) throw Error('Invalid history row');
    let seconds = 0;
    for (const spent of Object.values(row.stages)) {
      if (!plain(spent)) throw Error('Invalid history row');
      for (const category of WORKING) { const value = spent[category] ?? 0; if (whole(value, TIME_LIMIT) === null) throw Error('Invalid history row'); seconds += value; }
    }
    const label = name(row.name), project = row.repo === '' ? '' : name(row.repo), key = label ? row.tool + ':' + label : 'private:' + row.session;
    const task = tasks.get(key) ?? {name: label, tool: row.tool, project, start: row.start, end: row.end, seconds: 0, earlier: row.resumed === true, harvest: false, sessions: []};
    // A first fragment that resumes an earlier one says the task started before the window.
    if (row.start < task.start) Object.assign(task, {start: row.start, earlier: row.resumed === true});
    if (task.project !== project) task.project = null;
    task.end = Math.max(task.end, row.end); task.seconds += seconds; task.sessions.push(row.session);
    task.harvest ||= whole(row.entered.finalize, TIME_LIMIT) !== null;
    tasks.set(key, task);
  }
  const since = now / 1000 - DONE_WINDOW;
  return [...tasks.values()].filter(task => task.harvest && task.end >= since).map(({harvest, ...task}) => task).sort((a, b) => a.end - b.end);
}

export async function runHistory(program, limit, signal, since) {
  try { return (await runChild(program, ['spine-timing', '--since', since], {timeout: limit, maxBuffer: HISTORY_OUTPUT_LIMIT, signal})).stdout; }
  catch { return null; }
}

export async function readFinished(previous, options = {}) {
  const now = options.now ?? Date.now(), program = options.program ?? process.env.IKARUS_SLOPMEISTER ?? '';
  if (!isAbsolute(program)) return {at: now, status: 'off', tasks: []};
  if (previous && Number.isFinite(previous.at) && now >= previous.at && now - previous.at < HISTORY_INTERVAL && Array.isArray(previous.tasks) &&
    ['read', 'unavailable'].includes(previous.status)) return previous;
  const limit = Math.min(RUN_LIMIT, DEADLINE - (options.elapsed ?? 0));
  if (limit < SHORTEST) return {at: previous?.at ?? 0, status: 'unavailable', tasks: []};
  const output = await (options.history ?? runHistory)(program, limit, options.signal, new Date(now - HISTORY_WINDOW * 1000).toISOString());
  try { if (output === null) throw Error('History reading failed'); return {at: now, status: 'read', tasks: parseFinished(output, now)}; }
  catch { return {at: now, status: 'unavailable', tasks: []}; }
}

// A task is finished only when no current session is it. That needs a complete inventory, and for a task without a name a native ID on every current session.
// The native session IDs stay on the host.
export function finishedFor(reading, result, now) {
  const unavailable = {status: reading?.status === 'off' ? 'off' : 'unavailable', tasks: []};
  if (reading?.status !== 'read' || now < reading.at || now - reading.at >= HISTORY_AGE || !result.inventoryComplete) return unavailable;
  if (reading.tasks.some(task => !task.name) && result.sessions.some(session => session.status !== 'orphaned' && !session.nativeId)) return unavailable;
  const ids = new Set(result.sessions.map(session => session.nativeId)), names = new Set(result.sessions.map(session => session.tool + ':' + session.name));
  return {status: 'read', tasks: reading.tasks.filter(task => !task.sessions.some(id => ids.has(id)) && !(task.name && names.has(TOOLS[task.tool] + ':' + task.name)))
    .map(({sessions, tool, ...task}) => ({...task, tool: TOOLS[tool]}))};
}
