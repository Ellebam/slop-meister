import {createHash} from 'node:crypto';
import {open} from 'node:fs/promises';
import {constants, readdirSync, statSync, readFileSync} from 'node:fs';
import {basename} from 'node:path';
import {runChild} from './progress.mjs';
import {programNames} from './snapshot.mjs';

const PROC_LIMIT = 64, PS_TIMEOUT = 2000, PS_BUFFER = 2 * 1024 * 1024, CMDLINE_LIMIT = 8192;
const PS_LINE = /^\s*(\d+)\s+(\d+)\s+(\d+)\s+([A-Z][a-z]{2}\s+[A-Z][a-z]{2}\s+\d+\s+\d{2}:\d{2}:\d{2}\s+\d{4})\s+(\S+)\s+(.*)$/;
const SHELLS = new Set(['sh', 'bash', 'zsh']);
const REV_COMMS = new Set(['claude', 'codex', 'agy', 'python', 'python3', 'slopmeister']);
const WS_FLAGS = new Set(['--cwd', '--add-dir', '--cd', '--workspace', '--workdir', '--directory', '-C']);
const VALUE_FLAGS = new Set([...WS_FLAGS, '--model', '--effort', '--direction', '--mode', '--guide', '--prompt-file', '--slot-target', '--output-schema', '--output-format', '--config', '--profile', '--disable', '--read-dir', '--subject-manifest', '--exempt-reason', '--sandbox', '--ask-for-approval', '--output-last-message', '--image', '--color', '-m', '-c', '-p', '-s', '-a', '-o', '-i']);
const SINGLE_FLAGS = new Set(['-p', '--print', '--ephemeral', '--no-session-persistence', '--dangerously-bypass-approvals-and-sandbox', '--candidate', '--json']);

export function parsePsLines(output, uid = process.getuid?.()) {
  if (typeof output !== 'string' || !output.trim()) return [];
  const procs = [];
  for (const line of output.split('\n')) {
    const m = PS_LINE.exec(line);
    if (!m || Number(m[1]) !== uid) continue;
    const pid = Number(m[2]), ppid = Number(m[3]);
    if (!Number.isSafeInteger(pid) || !Number.isSafeInteger(ppid)) continue;
    const startKey = createHash('sha256').update(m[4]).digest('hex').slice(0, 8);
    const rawComm = basename(m[5]).replace(/-MainThread$/, ''), arg0 = basename(m[6].trimStart().split(/\s+/, 1)[0] || '');
    const comm = programNames.has(rawComm) ? rawComm : programNames.has(arg0) ? arg0 : rawComm;
    procs.push({pid, ppid, startKey, comm, args: m[6]});
  }
  return procs;
}

function reviewerKind(proc) {
  const a = proc.args, c = proc.comm;
  if (/(?:^|\s|\S\/)claude(?:\s|$)/.test(a) && /(?:^|\s)(?:-p|--print)(?:\s|$)/.test(a)) return 'claude';
  if ((c === 'codex' || /(?:^|\s|\S\/)codex(?:\s|$)/.test(a)) && /(?:^|\s)exec(?:\s|$)/.test(a)) return 'codex';
  if ((c === 'agy' || /(?:^|\s|\S\/)agy(?:\s|$)/.test(a)) && /(?:^|\s)--print(?:\s|$)/.test(a)) return 'agy';
  if (/(?:^|\s|\/)slopmeister\s+review(?:\s|$)/.test(a)) return 'slopmeister';
  return null;
}

const matchTarget = (val, target) => {
  if (val !== target && !val.startsWith(target + '/')) return false;
  const rest = val.slice(target.length);
  // Never attribute a nested worktree (such as <repo>/.worktrees/other-task) to the parent repository session.
  return !rest.startsWith('/.worktrees/') && rest !== '/.worktrees';
};

// Extract workspace flag values only from verified argv tokens (stopping at -- or the first positional prompt argument).
export function optionPaths(argv) {
  const paths = [];
  let i = 0;
  // Skip interpreter/binary and known subcommands (e.g. `python3 /path/slopmeister review review`, `codex exec`).
  while (i < argv.length && i < 4 && !argv[i].startsWith('-')) i++;
  for (; i < argv.length; i++) {
    const tok = argv[i];
    if (tok === '--' || !tok.startsWith('-')) break;
    const eq = tok.indexOf('=');
    if (eq > 0) {
      if (WS_FLAGS.has(tok.slice(0, eq))) paths.push(tok.slice(eq + 1));
      continue;
    }
    if (WS_FLAGS.has(tok)) { if (i + 1 < argv.length) paths.push(argv[++i]); continue; }
    if (SINGLE_FLAGS.has(tok)) continue;
    if (VALUE_FLAGS.has(tok)) { i++; continue; }
  }
  return paths;
}

function splitPsArgs(args) {
  const out = [];
  for (const m of args.matchAll(/"([^"]*)"|'([^']*)'|(\S+)/g)) out.push(m[1] ?? m[2] ?? m[3]);
  return out;
}

async function readProcArgv(pid, uid) {
  let file;
  try {
    file = await open(`/proc/${pid}/cmdline`, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
    const info = await file.stat();
    if (info.uid !== uid) return null;
    const buf = Buffer.alloc(CMDLINE_LIMIT), {bytesRead} = await file.read(buf, 0, CMDLINE_LIMIT, 0);
    return bytesRead > 0 ? buf.subarray(0, bytesRead).toString('utf8').split('\0').filter(Boolean) : null;
  } catch { return null; } finally { await file?.close(); }
}

// Read same-UID process table directly from Linux /proc without spawning /bin/ps or saturating libuv's threadpool.
function readProcTableLinux(uid, argvCache) {
  const procs = [];
  for (const name of readdirSync('/proc')) {
    if (name.charCodeAt(0) < 48 || name.charCodeAt(0) > 57) continue;
    const pid = Number(name);
    if (!Number.isSafeInteger(pid)) continue;
    try {
      const st = statSync(`/proc/${pid}`);
      if (st.uid !== uid) continue;
      const line = readFileSync(`/proc/${pid}/stat`, 'utf8');
      const l = line.indexOf('('), r = line.lastIndexOf(')');
      if (l < 0 || r <= l) continue;
      const rawComm = line.slice(l + 1, r).replace(/-MainThread$/, ''), rest = line.slice(r + 2).split(' ');
      const ppid = Number(rest[1]), startTicks = rest[19] || '0';
      if (!Number.isSafeInteger(ppid)) continue;
      let argv = null;
      if (REV_COMMS.has(rawComm)) {
        try {
          const raw = readFileSync(`/proc/${pid}/cmdline`, 'utf8');
          if (raw) { argv = raw.slice(0, CMDLINE_LIMIT).split('\0').filter(Boolean); argvCache.set(pid, argv); }
        } catch { /* process exited */ }
      }
      const arg0 = argv?.[0] ? basename(argv[0]) : '';
      const comm = programNames.has(rawComm) ? rawComm : programNames.has(arg0) ? arg0 : rawComm;
      const startKey = /^\d{1,20}$/.test(startTicks) ? startTicks : createHash('sha256').update(startTicks).digest('hex').slice(0, 8);
      procs.push({pid, ppid, startKey, comm, args: argv ? argv.join(' ') : rawComm});
    } catch { /* process exited or unreadable */ }
  }
  return procs;
}

// Observe live child reviewer/tester PIDs and allowlisted commands under claude/codex reviewers via Linux /proc or bounded /bin/ps scan.
export async function observeChildProcesses(items, checkOwners, previousBySid, options = {}) {
  const procsBySid = new Map(), eventsBySid = new Map();
  for (const {binding} of items) {
    const prev = previousBySid[binding.session_id]?.procs;
    procsBySid.set(binding.session_id, prev && typeof prev === 'object' && !Array.isArray(prev) ? {...prev} : {});
  }
  if (!items.length) return {eventsBySid, procsBySid, gap: false};
  const uid = options.uid ?? process.getuid?.(), argvCache = new Map();
  const useProcfs = !options.runPs && process.platform === 'linux';
  let procs;
  if (useProcfs) {
    try { procs = readProcTableLinux(uid, argvCache); } catch { procs = null; }
  }
  if (!procs) {
    let stdout;
    try {
      stdout = options.runPs ? await options.runPs() :
        (await runChild('/bin/ps', ['-axo', 'uid=,pid=,ppid=,lstart=,comm=,args='], {timeout: PS_TIMEOUT, maxBuffer: PS_BUFFER, signal: options.signal})).stdout;
    } catch { return {eventsBySid, procsBySid, gap: true}; }
    procs = parsePsLines(stdout, uid);
  }
  const byPid = new Map(procs.map(p => [p.pid, p]));
  const argvOf = async proc => {
    if (argvCache.has(proc.pid)) return argvCache.get(proc.pid);
    const argv = options.readArgv ? await options.readArgv(proc.pid) : useProcfs ? await readProcArgv(proc.pid, uid) : null;
    const resolved = Array.isArray(argv) ? argv : splitPsArgs(proc.args);
    argvCache.set(proc.pid, resolved);
    return resolved;
  };
  const targets = [];
  for (const item of items) targets.push({path: item.workspace, item});
  for (const [checkDir, ws] of checkOwners) {
    const owner = items.find(i => i.workspace === ws);
    if (owner) targets.push({path: checkDir, item: owner});
  }
  targets.sort((a, b) => b.path.length - a.path.length);
  const ownerOf = async proc => {
    let cur = proc;
    for (let depth = 0; cur && depth < 10; depth++, cur = byPid.get(cur.ppid)) {
      const vals = optionPaths(await argvOf(cur));
      const hit = targets.find(t => vals.some(v => matchTarget(v, t.path)));
      if (hit) return hit.item;
    }
    return null;
  };
  const reviewers = new Map(), wrappedCliPids = new Set();
  for (const proc of procs) {
    const rKind = reviewerKind(proc);
    if (!rKind) continue;
    const owner = await ownerOf(proc);
    if (!owner) continue;
    reviewers.set(proc.pid, {proc, rKind, owner});
  }
  // Keep a slopmeister review wrapper's event identity for the whole review; track its child CLI separately for tester commands.
  for (const [pid, {proc, rKind}] of reviewers) {
    if (rKind === 'slopmeister') continue;
    let p = byPid.get(proc.ppid);
    for (let d = 0; p && d < 6; d++, p = byPid.get(p.ppid)) if (reviewers.get(p.pid)?.rKind === 'slopmeister') { wrappedCliPids.add(pid); break; }
  }
  const activeBySid = new Map(items.map(i => [i.binding.session_id, new Map()]));
  const cliReviewerPids = new Map();
  for (const [pid, entry] of reviewers) {
    const {proc, rKind, owner} = entry, key = `${proc.pid}-${proc.startKey}`;
    if (!wrappedCliPids.has(pid)) activeBySid.get(owner.binding.session_id).set(key, {kind: 'subagent', program: null});
    if (rKind === 'claude' || rKind === 'codex') cliReviewerPids.set(pid, owner);
  }
  // Emit allowlisted child commands spawned under claude/codex child reviewers (skipping agy whose native transcript is tailed).
  const hasAllowlistedChild = new Set();
  for (const proc of procs) if (programNames.has(proc.comm) && !SHELLS.has(proc.comm)) hasAllowlistedChild.add(proc.ppid);
  for (const proc of procs) {
    if (reviewers.has(proc.pid) || !programNames.has(proc.comm)) continue;
    if (SHELLS.has(proc.comm) && hasAllowlistedChild.has(proc.pid)) continue;
    let p = byPid.get(proc.ppid), owner = null;
    for (let d = 0; p && d < 8; d++, p = byPid.get(p.ppid)) { if (cliReviewerPids.has(p.pid)) { owner = cliReviewerPids.get(p.pid); break; } }
    if (!owner) continue;
    const map = activeBySid.get(owner.binding.session_id);
    if (map.size < PROC_LIMIT) map.set(`${proc.pid}-${proc.startKey}`, {kind: 'command', program: proc.comm});
  }
  const nowIso = new Date(options.now ?? Date.now()).toISOString();
  const makeEvent = (session, key, info, status) => ({
    id: `${session.id}:proc-${key}`, sourceId: `proc-${key}`, host: session.host, sender: session.id, receiver: session.host,
    kind: info.kind, subject: info.kind[0].toUpperCase() + info.kind.slice(1), program: info.program, rawType: 'process', status,
    time: nowIso, observedAt: nowIso, provenance: 'Observed local child reviewer/tester process; executable class only, arguments omitted'});
  for (const {session, binding} of items) {
    const sid = binding.session_id, prev = procsBySid.get(sid) || {}, next = activeBySid.get(sid), events = [];
    for (const [key, info] of next) if (!Object.hasOwn(prev, key)) events.push(makeEvent(session, key, info, 'requested'));
    for (const [key, info] of Object.entries(prev)) if (!next.has(key)) events.push(makeEvent(session, key, info, 'completed'));
    procsBySid.set(sid, Object.fromEntries(next));
    if (events.length) eventsBySid.set(sid, events);
  }
  return {eventsBySid, procsBySid, gap: false};
}
