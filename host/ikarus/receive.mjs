import {realpath,readFile} from 'node:fs/promises';
import {fileURLToPath} from 'node:url';
import {dirname, isAbsolute, join} from 'node:path';
import {SNAPSHOT_LIMIT, SESSION_LIMIT, validateSnapshot, publishSnapshot, isHost} from './snapshot.mjs';

const STREAM_IDLE_MS = 60000;
const formatRevision = text => (/^[a-f0-9]{40}$/.test(text) ? text : 'unreleased');

// The name comes from the forced command of the sender key, never from the snapshot.
export async function receive(input, directory, command, name, timeout = 10000) {
  if (command !== 'snapshot' || !isAbsolute(directory)) throw Error('Snapshot command required');
  if (!isHost(name)) throw Error('Invalid sender name');
  const timer = setTimeout(() => input.destroy(Error('Snapshot deadline')), timeout);
  let size = 0; const chunks = [];
  try {
    for await (const chunk of input) {
      const buffer = Buffer.from(chunk); size += buffer.length;
      if (size > SNAPSHOT_LIMIT) throw Error('Snapshot byte limit');
      chunks.push(buffer);
    }
    const value = validateSnapshot(JSON.parse(Buffer.concat(chunks).toString('utf8')), name);
    await publishSnapshot(directory, value);
  } finally { clearTimeout(timer); }
}

// Persistent newline-delimited snapshot stream over one restricted SSH session.
// Checks release alignment before every publication and writes an ack line only after atomic publish completes.
export async function receiveStream(input, output, directory, command, name, options = {}) {
  if (command !== 'snapshot-stream' || !isAbsolute(directory)) throw Error('Snapshot command required');
  if (!isHost(name)) throw Error('Invalid sender name');
  const frameTimeout = options.timeout ?? 10000, idleTimeout = options.idleTimeout ?? STREAM_IDLE_MS;
  const revision = formatRevision((options.revision ?? '').trim());
  const stillSelected = options.stillSelected ?? (async () => true);
  let icons = new Map(), timer = null, lineChunks = [], lineBytes = 0, inFrame = false;
  const arm = ms => { clearTimeout(timer); timer = setTimeout(() => input.destroy(Error('Snapshot deadline')), ms); };
  const writeAck = text => {
    if (output.destroyed || output.writableEnded) throw Error('Ack stream closed');
    if (output.write(text)) return;
    return new Promise((resolve, reject) => {
      const done = err => { clearTimeout(wait); output.off('drain', onDrain); output.off('error', onError); output.off('close', onClose); err ? reject(err) : resolve(); };
      const onDrain = () => done(), onError = err => done(err), onClose = () => done(Error('Ack stream closed'));
      const wait = setTimeout(() => { input.destroy(Error('Snapshot deadline')); done(Error('Snapshot deadline')); }, frameTimeout);
      output.once('drain', onDrain); output.once('error', onError); output.once('close', onClose);
    });
  };
  const handleFrame = async raw => {
    if (!(await stillSelected())) throw Error('Superseded release');
    const value = validateSnapshot(JSON.parse(raw), name, {allowIconRef: true});
    // Hydrate icon references strictly from the last published snapshot on this open stream, so disk always holds full PNGs.
    const nextIcons = new Map();
    for (const session of value.sessions) {
      if (!session.id.startsWith(name + ':bot:')) continue;
      if (session.icon && session.iconRevision) {
        nextIcons.set(session.id, {icon: session.icon, iconRevision: session.iconRevision});
      } else if (session.iconRevision) {
        const cached = icons.get(session.id);
        if (cached && cached.iconRevision === session.iconRevision) {
          session.icon = cached.icon;
          nextIcons.set(session.id, cached);
        } else delete session.iconRevision;
      }
    }
    await publishSnapshot(directory, value);
    icons = nextIcons;
    await writeAck(`Snapshot accepted ${revision} ${value.sequence}\n`);
  };
  arm(idleTimeout);
  try {
    for await (const chunk of input) {
      const buffer = Buffer.from(chunk);
      let start = 0;
      for (let i = 0; i < buffer.length; i++) {
        if (buffer[i] !== 10) continue;
        const part = buffer.subarray(start, i);
        lineBytes += part.length;
        if (lineBytes > SNAPSHOT_LIMIT) throw Error('Snapshot byte limit');
        lineChunks.push(part);
        const line = Buffer.concat(lineChunks).toString('utf8');
        lineChunks = []; lineBytes = 0; start = i + 1;
        inFrame = false;
        if (line.length) { arm(frameTimeout); await handleFrame(line); }
        arm(idleTimeout);
      }
      if (start < buffer.length) {
        const tail = buffer.subarray(start);
        lineBytes += tail.length;
        if (lineBytes > SNAPSHOT_LIMIT) throw Error('Snapshot byte limit');
        lineChunks.push(tail);
        // Start the per-frame deadline once when the first byte of a frame arrives; partial chunks must not extend it.
        if (!inFrame) { inFrame = true; arm(frameTimeout); }
      }
    }
    if (lineBytes > 0) throw Error('Incomplete snapshot frame');
  } finally { clearTimeout(timer); }
}

const entry = process.argv[1] ? await realpath(process.argv[1]).catch(() => '') : '';
if (entry === fileURLToPath(import.meta.url)) {
  try {
    if (process.argv.length !== 3 && process.argv.length !== 4) throw Error('Fixed destination required');
    const revision = formatRevision((await readFile(new URL('./REVISION', import.meta.url), 'utf8').catch(() => '')).trim());
    const command = process.env.SSH_ORIGINAL_COMMAND;
    if (command === 'snapshot-stream') {
      const selfDir = dirname(entry), releasesDir = dirname(selfDir);
      const currentLink = join(dirname(releasesDir), 'current');
      const stillSelected = async () => {
        const active = await realpath(currentLink).catch(() => null);
        return !active || active === selfDir;
      };
      await receiveStream(process.stdin, process.stdout, process.argv[2], command, process.argv[3], {revision, stillSelected});
    } else {
      await receive(process.stdin, process.argv[2], command, process.argv[3]);
      process.stdout.write(`Snapshot accepted ${revision}\n`);
    }
  } catch { process.stderr.write('Snapshot refused\n'); process.exitCode = 1; }
}
