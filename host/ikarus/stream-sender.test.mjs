import test from 'node:test';
import assert from 'node:assert/strict';
import {Readable, PassThrough} from 'node:stream';
import {EventEmitter} from 'node:events';
import {mkdtemp, rm, realpath} from 'node:fs/promises';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {validateSnapshot, readSnapshot, iconRevision} from './snapshot.mjs';
import {receive, receiveStream} from './receive.mjs';
import {createSender} from './send.mjs';
// These tests run as the sender called mac, which sends to a test viewer.
Object.assign(process.env, {IKARUS_HOST: 'mac', IKARUS_SEND_TARGET: 'viewer@viewer.example.test', IKARUS_SEND_HOST_KEY_ALIAS: '192.0.2.1'});

function snapshot(host = 'mac', sequence = 0) {
  return {version: 2, epoch: 'fixture-epoch', sequence, sessions: [], contexts: [], aliases: {},
    events: [{id: `${host}:event`, host, sender: `${host}:term`, receiver: host, kind: 'command', status: 'completed',
      subject: 'PRIVATE_CANARY', sourceId: 'native-event', time: new Date().toISOString()}],
    host: {id: host, status: 'live', sources: {terminals: true, runs: true, inbox: true}, sampledAt: new Date().toISOString()}};
}

test('persistent snapshot-stream deduplicates acked icons, closes on release switch, enforces deadlines, requires ack, and falls back to one-shot', async () => {
  const root = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-stream-recv-')));
  const png = Buffer.concat([Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13]), Buffer.from('IHDR'), Buffer.from([0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0])]).toString('base64');
  const rev = iconRevision(png);
  const botSnap = seq => ({...snapshot('mac', seq), sessions: [{id: 'mac:bot:Arlo', host: 'mac', name: 'Arlo', tool: 'Claude Code', role: 'bot', status: 'connected', plot: 'bots', icon: png}]});
  try {
    // 1. Reject arbitrary commands on receiveStream.
    await assert.rejects(receiveStream(Readable.from([]), new PassThrough(), root, 'sh -c id'), /Snapshot command required/);
    // 2. Live stream: frame 0 sends full icon, frame 1 omits icon on the wire, disk keeps full PNG, and release switch closes without publishing frame 2.
    let selected = true;
    const wireFrames = [];
    const spawnLive = (_prog, args) => {
      assert.equal(args.at(-1), 'snapshot-stream');
      const stdin = new PassThrough(), stdout = new PassThrough(), stderr = new PassThrough();
      const child = Object.assign(new EventEmitter(), {stdin, stdout, stderr, stdio: [stdin, stdout, stderr], unref() {}});
      const origWrite = stdin.write.bind(stdin);
      stdin.write = (chunk, ...rest) => { wireFrames.push(String(chunk)); return origWrite(chunk, ...rest); };
      receiveStream(stdin, stdout, root, 'snapshot-stream', 'mac', {revision: 'a'.repeat(40), stillSelected: async () => selected})
        .then(() => child.emit('close', 0), () => child.emit('close', 1));
      return child;
    };
    const sender = createSender({spawn: spawnLive, timeout: 5000});
    await sender.send(botSnap(0));
    assert.ok(wireFrames[0].includes(png), 'first stream frame must carry full icon');
    await sender.send(botSnap(1));
    assert.ok(!wireFrames[1].includes(png), 'second stream frame must omit already-acked icon bytes');
    assert.ok(wireFrames[1].includes(rev), 'second stream frame must keep iconRevision');
    const published = await readSnapshot(join(root, 'mac.json'), 'mac');
    assert.equal(published.sequence, 1);
    assert.equal(published.sessions[0].icon, png, 'published snapshot on disk must always stay self-contained');
    selected = false;
    await assert.rejects(sender.send(botSnap(2)), error => error.sendCause === 'exit 1');
    assert.equal((await readSnapshot(join(root, 'mac.json'), 'mac')).sequence, 1, 'superseded receiver must not publish');
    selected = true;
    await sender.send(botSnap(2));
    assert.ok(wireFrames[3].includes(png), 'reconnected stream must resend full icon');
    assert.equal((await readSnapshot(join(root, 'mac.json'), 'mac')).sequence, 2);
    sender.close();

    // 3. Disconnect before publication AND lost ack after publication both reject so cursor stays uncommitted.
    for (const mode of ['drop-before-publish', 'lost-ack-after-publish']) {
      const broken = createSender({timeout: 5000, spawn: () => {
        const stdin = new PassThrough(), stdout = new PassThrough(), stderr = new PassThrough();
        const child = Object.assign(new EventEmitter(), {stdin, stdout, stderr, stdio: [stdin, stdout, stderr], unref() {}});
        stdin.once('data', async chunk => {
          if (mode === 'lost-ack-after-publish') await receive(Readable.from([chunk]), root, 'snapshot', 'mac');
          child.emit('close', 255);
        });
        return child;
      }});
      await assert.rejects(broken.send(botSnap(mode === 'drop-before-publish' ? 3 : 4)), error => error.sendCause === 'exit 255');
      broken.close();
    }

    // 4. Older spruce receiver refusing snapshot-stream (exit 1 before any ack) triggers self-contained one-shot fallback with full icons.
    const oneShotPayloads = [];
    const fallbackSender = createSender({
      spawn: () => {
        const stdin = new PassThrough(), stdout = new PassThrough(), stderr = new PassThrough();
        const child = Object.assign(new EventEmitter(), {stdin, stdout, stderr, stdio: [stdin, stdout, stderr], unref() {}});
        stdin.once('data', () => child.emit('close', 1));
        return child;
      },
      oneShot: async snap => { oneShotPayloads.push(snap); }
    });
    await fallbackSender.send(botSnap(5));
    await fallbackSender.send(botSnap(6));
    assert.equal(oneShotPayloads.length, 2);
    assert.equal(oneShotPayloads[0].sessions[0].icon, png, 'fallback one-shot must carry full icon');
    assert.equal(oneShotPayloads[1].sessions[0].icon, png, 'subsequent fallback one-shots must remain self-contained');
    fallbackSender.close();

    // 5. Spawn failures without a close event (EMFILE with no pipes, ENOENT with pipes) reject as 'local'.
    const emfileSender = createSender({spawn: () => {
      const child = Object.assign(new EventEmitter(), {pid: undefined, stdin: null, stdout: null, stderr: null, stdio: [null, null, null], unref() {}});
      queueMicrotask(() => child.emit('error', Object.assign(Error('spawn EMFILE'), {errno: -24})));
      return child;
    }});
    await assert.rejects(emfileSender.send(botSnap(7)), error => error.sendCause === 'local');
    const enoentSender = createSender({spawn: () => {
      const stdin = new PassThrough(), stdout = new PassThrough(), stderr = new PassThrough();
      const child = Object.assign(new EventEmitter(), {pid: undefined, stdin, stdout, stderr, stdio: [stdin, stdout, stderr], unref() {}});
      queueMicrotask(() => stdin.emit('error', Object.assign(Error('EPIPE'), {code: 'EPIPE'})));
      return child;
    }});
    await assert.rejects(enoentSender.send(botSnap(8)), error => error.sendCause === 'local');

    // 6. Fragmented frame dripping past frameTimeout must fail instead of resetting the deadline on each chunk.
    const dripInput = new PassThrough(), dripOut = new PassThrough();
    const dripPromise = receiveStream(dripInput, dripOut, root, 'snapshot-stream', 'mac', {timeout: 120, idleTimeout: 5000});
    const fullLine = JSON.stringify(validateSnapshot(botSnap(9), 'mac')) + '\n';
    const dripTimer = setInterval(() => { if (!dripInput.destroyed) dripInput.write(fullLine.slice(0, 8)); }, 45);
    try {
      await assert.rejects(dripPromise, /Snapshot deadline/);
    } finally { clearInterval(dripTimer); dripInput.destroy(); }

    // 7. EPIPE on stdin of a started child waits for SSH exit 1 so one-shot fallback triggers.
    const epipeFallback = [];
    const epipeSender = createSender({
      spawn: () => {
        const stdin = new PassThrough(), stdout = new PassThrough(), stderr = new PassThrough();
        const child = Object.assign(new EventEmitter(), {pid: 0, stdin, stdout, stderr, stdio: [stdin, stdout, stderr], unref() {}});
        stdin.once('data', () => {
          stdin.emit('error', Object.assign(Error('write EPIPE'), {code: 'EPIPE'}));
          setTimeout(() => child.emit('close', 1), 15);
        });
        return child;
      },
      oneShot: async snap => { epipeFallback.push(snap); }
    });
    await epipeSender.send(botSnap(10));
    assert.equal(epipeFallback.length, 1);
    assert.equal(epipeFallback[0].sessions[0].icon, png);
    epipeSender.close();

    // 8. A bot that leaves and later returns on the same stream has its full icon resent and restored on disk.
    const returnFrames = [];
    const returnSender = createSender({timeout: 5000, spawn: () => {
      const stdin = new PassThrough(), stdout = new PassThrough(), stderr = new PassThrough();
      const child = Object.assign(new EventEmitter(), {stdin, stdout, stderr, stdio: [stdin, stdout, stderr], unref() {}});
      const origWrite = stdin.write.bind(stdin);
      stdin.write = (chunk, ...rest) => { returnFrames.push(String(chunk)); return origWrite(chunk, ...rest); };
      receiveStream(stdin, stdout, root, 'snapshot-stream', 'mac', {revision: 'a'.repeat(40)})
        .then(() => child.emit('close', 0), () => child.emit('close', 1));
      return child;
    }});
    await returnSender.send(botSnap(11));
    await returnSender.send({...snapshot('mac', 12), sessions: []});
    await returnSender.send(botSnap(13));
    assert.ok(returnFrames[2].includes(png), 'returning bot must resend full icon bytes');
    assert.equal((await readSnapshot(join(root, 'mac.json'), 'mac')).sessions[0].icon, png);
    returnSender.close();

    // 9. Stalled ack output backpressure stops accepting frames and fails at frameTimeout instead of buffering unboundedly.
    const slowIn = new PassThrough(), slowOut = new PassThrough({highWaterMark: 1});
    const slowPromise = receiveStream(slowIn, slowOut, root, 'snapshot-stream', 'mac', {timeout: 80, idleTimeout: 5000});
    const ackLine = JSON.stringify(validateSnapshot(botSnap(14), 'mac')) + '\n';
    slowIn.write(ackLine);
    slowIn.write(ackLine);
    await assert.rejects(slowPromise, /Snapshot deadline/);
    slowIn.destroy(); slowOut.destroy();
  } finally { await rm(root, {recursive: true}); }
});
