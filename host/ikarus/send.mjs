import {spawn} from 'node:child_process';
import {homedir} from 'node:os';
import {join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {validateSnapshot, SNAPSHOT_LIMIT, localHost} from './snapshot.mjs';
import {runChild} from './progress.mjs';

const root = fileURLToPath(new URL('./', import.meta.url));
// IKARUS_SEND_TARGET is the account and host that receives this host's snapshots, as user@host. A host without it sends nothing and publishes for its own viewer.
// IKARUS_SEND_HOST_KEY_ALIAS names the receiver's entry in the known hosts file beside this code, when it differs from the target host.
// Both values reach ssh as arguments, so each is one plain token that can never start an option.
export const sending = (env = process.env) => Boolean(env.IKARUS_SEND_TARGET);
export function sendTarget(env = process.env) {
  const target = env.IKARUS_SEND_TARGET ?? '', alias = env.IKARUS_SEND_HOST_KEY_ALIAS ?? '';
  if (!/^[a-z_][a-z0-9_.-]{0,31}@[A-Za-z0-9][A-Za-z0-9.-]{0,252}$/.test(target)) throw Error('Invalid IKARUS_SEND_TARGET');
  if (alias && !/^[A-Za-z0-9][A-Za-z0-9.:-]{0,252}$/.test(alias)) throw Error('Invalid IKARUS_SEND_HOST_KEY_ALIAS');
  return {target, alias};
}
export const sshArguments = (directory = root, home = homedir(), command = 'snapshot', to = sendTarget()) => [
  '-F', '/dev/null', '-i', join(home, '.ssh/ikarus-sender'),
  '-o', 'IdentitiesOnly=yes', '-o', 'IdentityAgent=none', '-o', 'BatchMode=yes', '-o', 'CertificateFile=none',
  '-o', 'StrictHostKeyChecking=yes', ...(to.alias ? ['-o', `HostKeyAlias=${to.alias}`] : []), '-o', `UserKnownHostsFile="${join(directory, 'known_hosts')}"`,
  '-o', 'ClearAllForwardings=yes', '-o', 'ForwardAgent=no', '-o', 'PermitLocalCommand=no',
  '-o', 'ControlMaster=no', '-o', 'ControlPath=none', '-o', 'ConnectTimeout=5',
  '-o', 'ServerAliveInterval=5', '-o', 'ServerAliveCountMax=1', to.target, command
];

const sendError = (error, code) => Object.assign(error, {sendCause: code > 0 ? `exit ${code}` : code < 0 ? 'local' : 'killed'});

export async function sendSnapshot(snapshot, signal, run = runChild) {
  // A sender sends only its own snapshot. The receiver names the snapshot again by the sender key.
  if (snapshot.host?.id !== localHost()) throw Error('Invalid snapshot identity');
  const input = JSON.stringify(validateSnapshot(snapshot, snapshot.host.id));
  if (Buffer.byteLength(input) > SNAPSHOT_LIMIT) throw Error('Snapshot byte limit');
  // Only a fixed word reaches the log, never what ssh or the receiver wrote. A negative code is a spawn error, so ssh never ran.
  await run('/usr/bin/ssh', sshArguments(), {input, signal, timeout: 16000, maxBuffer: 16384}).catch(error => {
    throw sendError(error, error.exitCode); });
}

const ACK_LINE = /^Snapshot accepted (?:[a-f0-9]{40}|unreleased) (\d+)$/;

// Persistent SSH snapshot stream with per-frame publication ack, per-stream icon deduplication,
// automatic reconnect after connection drops, and self-contained one-shot fallback for older receivers.
export function createSender(options = {}) {
  const spawnProcess = options.spawn ?? spawn;
  const oneShot = options.oneShot ?? sendSnapshot;
  const timeout = options.timeout ?? 16000;
  const retryStreamMs = options.retryStreamMs ?? 300000;
  const clock = options.clock ?? Date.now;
  const directory = options.directory ?? root;
  const home = options.home ?? homedir();
  let stream = null, fallbackUntil = 0;

  const teardown = target => {
    if (!target) return;
    if (stream === target) stream = null;
    target.closed = true;
    const child = target.child;
    if (child?.pid) try { process.kill(-child.pid, 'SIGKILL'); } catch { /* Already reaped. */ }
    for (const s of child?.stdio ?? []) s?.destroy();
    child?.unref?.();
    if (target.fail) { const fn = target.fail; target.fail = null; target.wait = null; fn(sendError(Error('Stream closed'), target.exitCode)); }
  };

  const openStream = () => {
    let child;
    try {
      child = spawnProcess('/usr/bin/ssh', sshArguments(directory, home, 'snapshot-stream'), {detached: true, stdio: ['pipe', 'pipe', 'pipe']});
    } catch (error) {
      throw sendError(Error('Source process did not start'), error.errno ?? -1);
    }
    const s = {child, buffer: '', ackedIcons: new Map(), ackedCount: 0, closed: false, exitCode: 0, wait: null, fail: null};
    const onEnd = code => {
      if (s.closed) return;
      s.exitCode = code ?? 0;
      teardown(s);
    };
    child.stdout?.on('data', chunk => {
      s.buffer += Buffer.from(chunk).toString('utf8');
      if (s.buffer.length > 16384) { onEnd(0); return; }
      let nl;
      while ((nl = s.buffer.indexOf('\n')) >= 0) {
        const line = s.buffer.slice(0, nl).trim();
        s.buffer = s.buffer.slice(nl + 1);
        const match = ACK_LINE.exec(line);
        if (match && s.wait) s.wait(Number(match[1]));
      }
    });
    // Never log receiver/ssh stderr; only bound memory by draining it.
    child.stderr?.on('data', () => {});
    // For a started child, let close deliver SSH's exit status (e.g. exit 1 for one-shot fallback) bounded by the send timeout.
    child.stdin?.on('error', () => { if (child.pid === undefined) onEnd(-1); });
    child.on('error', error => { s.exitCode = child.pid === undefined ? (error.errno ?? -1) : 0; onEnd(s.exitCode); });
    child.on('close', code => onEnd(code ?? 0));
    stream = s;
    return s;
  };

  async function send(snapshot, signal) {
    if (snapshot.host?.id !== localHost()) throw Error('Invalid snapshot identity');
    const validated = validateSnapshot(snapshot, snapshot.host.id);
    if (signal?.aborted) throw sendError(Error('Read cancelled'), 0);
    if (fallbackUntil > clock()) return oneShot(validated, signal);
    const active = stream && !stream.closed ? stream : openStream();
    // Omit icon bytes only for bot sessions whose exact iconRevision was already acknowledged on this open stream.
    const wire = {
      ...validated,
      sessions: validated.sessions.map(session => {
        if (session.icon && session.iconRevision && active.ackedIcons.get(session.id) === session.iconRevision) {
          const {icon: _, ...rest} = session;
          return rest;
        }
        return session;
      })
    };
    const payload = JSON.stringify(wire) + '\n';
    if (Buffer.byteLength(payload) > SNAPSHOT_LIMIT) throw Error('Snapshot byte limit');
    const expectedSeq = validated.sequence;
    const hadAck = active.ackedCount > 0;
    try {
      await new Promise((resolve, reject) => {
        const onAbort = () => { teardown(active); reject(sendError(Error('Read cancelled'), 0)); };
        const timer = setTimeout(() => { teardown(active); reject(sendError(Error('Send timeout'), 0)); }, timeout);
        const done = fn => value => {
          clearTimeout(timer);
          signal?.removeEventListener('abort', onAbort);
          active.wait = null; active.fail = null;
          fn(value);
        };
        active.wait = seq => { if (seq === expectedSeq) done(resolve)(); };
        active.fail = done(reject);
        signal?.addEventListener('abort', onAbort, {once: true});
        if (active.closed) { done(reject)(sendError(Error('Stream closed'), active.exitCode)); return; }
        // When spawn fails without pipes (e.g. EMFILE), child.pid is undefined and child.stdin is null; wait for the 'error' event to report 'local'.
        if (active.child.stdin) {
          if (!active.child.stdin.writable) { active.exitCode = active.child.pid === undefined ? -1 : 0; teardown(active); return; }
          active.child.stdin.write(payload);
        } else if (active.child.pid !== undefined) {
          teardown(active); return;
        }
      });
      active.ackedCount++;
      // Keep only the icon set of the last acknowledged snapshot to match the receiver's cache exactly.
      const nextIcons = new Map();
      for (const session of validated.sessions) {
        if (session.icon && session.iconRevision) nextIcons.set(session.id, session.iconRevision);
      }
      active.ackedIcons = nextIcons;
    } catch (error) {
      // If a brand-new stream was refused with exit 1 before any ack, fall back cleanly to self-contained one-shot snapshot.
      if (!hadAck && error?.sendCause === 'exit 1' && !signal?.aborted) {
        fallbackUntil = clock() + retryStreamMs;
        return oneShot(validated, signal);
      }
      throw error;
    }
  }

  return {send, close: () => teardown(stream)};
}
