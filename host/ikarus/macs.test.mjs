import test from 'node:test';
import assert from 'node:assert/strict';
import {Readable} from 'node:stream';
import {mkdtemp, readFile, readdir, rm, realpath} from 'node:fs/promises';
import {spawn} from 'node:child_process';
import {fileURLToPath} from 'node:url';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {validateSnapshot, readSnapshot, publishSnapshot, localHost} from './snapshot.mjs';
import {receive} from './receive.mjs';
import {LiveState} from './live-state.mjs';
import {sendSnapshot} from './send.mjs';
import {createWorld} from './sim.mjs';
import {distances} from './rings.mjs';
import {viewer} from '../../fixtures/ikarus/viewer.mjs';
import {chromium} from '../node_modules/@playwright/test/index.mjs';

// Each sender sends under its own name. The name comes from the sender key on the viewer host and from the installer on the sender.
function snapshot(host = 'mac', sequence = 0) {
  return {version: 2, epoch: 'fixture-epoch', sequence, sessions: [], contexts: [], aliases: {},
    events: [{id: `${host}:event`, host, sender: `${host}:term`, receiver: host, kind: 'command', status: 'completed',
      subject: 'PRIVATE_CANARY', sourceId: 'native-event', time: new Date().toISOString()}],
    host: {id: host, status: 'live', sources: {terminals: true, runs: true, inbox: true}, sampledAt: new Date().toISOString()}};
}

test('the receiver names the snapshot by its sender key, so a sender that sends another name leaves that snapshot unchanged', async () => {
  const root = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-named-')));
  const run = (name, value) => new Promise(resolve => { const args = [fileURLToPath(new URL('./receive.mjs', import.meta.url)), root, ...name];
    const child = spawn(process.execPath, args, {env: {SSH_ORIGINAL_COMMAND: 'snapshot'}}); let out = '';
    child.stdout.on('data', chunk => out += chunk); child.stderr.on('data', chunk => out += chunk);
    child.on('close', code => resolve([code, out.trim()])); child.stdin.end(JSON.stringify(value)); });
  try {
    // every forced command names its sender, and a command without a name is refused
    assert.deepEqual(await run([], snapshot('mac')), [1, 'Snapshot refused']);
    assert.deepEqual(await run(['mac'], snapshot('mac')), [0, 'Snapshot accepted unreleased']);
    assert.deepEqual(await run(['mac-studio'], snapshot('mac-studio')), [0, 'Snapshot accepted unreleased']);
    const mac = await readFile(join(root, 'mac.json'), 'utf8'), studio = await readFile(join(root, 'mac-studio.json'), 'utf8');
    assert.equal((await readSnapshot(join(root, 'mac-studio.json'), 'mac-studio')).host.id, 'mac-studio');
    assert.deepEqual(await run(['mac-studio'], snapshot('mac', 1)), [1, 'Snapshot refused']);
    for (const name of ['cursor', '../mac', 'Mac-x', '-mac', 'mac-' + 'a'.repeat(28)]) assert.deepEqual(await run([name], snapshot(name)), [1, 'Snapshot refused'], name);
    assert.deepEqual(await run(['mac', 'extra'], snapshot('mac')), [1, 'Snapshot refused']);
    assert.equal(await readFile(join(root, 'mac.json'), 'utf8'), mac); assert.equal(await readFile(join(root, 'mac-studio.json'), 'utf8'), studio);
    assert.deepEqual((await readdir(root)).sort(), ['mac-studio.json', 'mac.json']);
    await assert.rejects(receive(Readable.from([JSON.stringify(snapshot('mac'))]), root, 'snapshot'), /Invalid sender name/);
  } finally { await rm(root, {recursive: true}); }
});

test('a sender sends under the name it was installed with, and a host without a valid name refuses to start', async () => {
  assert.equal(localHost({IKARUS_HOST: 'mac-studio'}), 'mac-studio'); assert.equal(localHost({IKARUS_HOST: 'spruce'}), 'spruce');
  for (const name of [undefined, '', 'cursor', 'Mac', '../mac']) assert.throws(() => localHost({IKARUS_HOST: name}), /Invalid IKARUS_HOST/, String(name));
  const sent = [], saved = {...process.env}; Object.assign(process.env, {IKARUS_HOST: 'mac-studio', IKARUS_SEND_TARGET: 'viewer@viewer.example.test'});
  try {
    await sendSnapshot(validateSnapshot(snapshot('mac-studio'), 'mac-studio'), undefined, async (program, args, options) => sent.push([args.at(-1), JSON.parse(options.input).host.id]));
    assert.deepEqual(sent, [['snapshot', 'mac-studio']]);
    // a snapshot of another host is never sent
    await assert.rejects(sendSnapshot(snapshot('mac'), undefined, async () => sent.push('sent')), /Invalid snapshot identity/);
    assert.equal(sent.length, 1);
  } finally { for (const key of ['IKARUS_HOST', 'IKARUS_SEND_TARGET']) if (key in saved) process.env[key] = saved[key]; else delete process.env[key]; }
});

test('the viewer lists every configured sender beside itself, a sender that never sent reads unavailable, and a lone viewer stands alone', async () => {
  const root = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-macs-')));
  try {
    for (const host of ['mac', 'spruce']) { const value = snapshot(host); value.sessions = [{id: `${host}:term`, host, name: 'worker', status: 'running'}];
      await publishSnapshot(root, validateSnapshot(value, host)); }
    const live = new LiveState({host: 'spruce', senders: ['mac', 'mac-studio'], labels: {mac: 'Mac', 'mac-studio': 'Mac studio'}}), state = await live.read(root);
    assert.deepEqual(state.hosts.map(host => [host.id, host.status]), [['mac', 'live'], ['mac-studio', 'unavailable'], ['spruce', 'live']]);
    assert.deepEqual(state.sessions.map(session => session.host), ['mac', 'spruce']); assert.equal(state.gap, true);
    assert.deepEqual((await new LiveState({host: 'spruce', senders: ['mac'], labels: {mac: 'Mac'}}).read(root)).hosts.map(host => host.id), ['mac', 'spruce']);
    assert.deepEqual((await new LiveState({host: 'spruce'}).read(root)).hosts.map(host => [host.id, host.role]), [['spruce', 'viewer']]);
    for (const senders of [['spruce'], ['mac', 'mac'], ['mac', '../x'], [''], 'mac']) assert.throws(() => new LiveState({host: 'spruce', senders}), /Invalid host list/, String(senders));
    assert.throws(() => new LiveState({host: 'cursor'}), /Invalid host list/);
  } finally { await rm(root, {recursive: true}); }
});

// The drawn block is 1.6 times as wide as its radius.
test('many computers share the inner ring: they get smaller together, stay apart and never leave the ring', () => {
  for (const count of [1, 2, 8, 16]) for (const wide of [0, .35, 1, 2]) {
    const W = createWorld({seed: 3}); W.shape = {wide, small: 0}; W.setMachines([...Array.from({length: count}, (_, i) => ({id: i ? `mac-${i}` : 'mac'})), {id: 'spruce', role: 'viewer'}]); W.layout('project');
    assert.equal(W.machines.length, count + 1); assert.equal(new Set(W.machines.map(m => m.r)).size, 1, 'one size for all');
    const {ia, ib, ic} = distances(wide), all = [...W.machines, W.hubs.you, W.hubs.vault];
    for (const a of all) { assert.ok(Math.abs(Math.hypot(a.tx / ia, (a.tz - ic) / ib) - 1) < 1e-9, `${a.id} left the ring`);
      for (const b of all) if (a !== b) assert.ok(Math.hypot(a.tx - b.tx, a.tz - b.tz) > (a.r + b.r) * .8, `${count} at ${wide}: ${a.id} and ${b.id} overlap`); }
  }
});

test('Plot on a phone shows 24 Macs and spruce on the screen', {timeout: 120000}, async () => {
  const directory = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-macs-'))), config = {host: '', origin: ''};
  const live = new LiveState({host: 'spruce', senders: Array.from({length: 24}, (_, i) => i ? `mac-${i}` : 'mac')}), server = await viewer(directory, live, config);
  let browser;
  try {
    await server.sync(); browser = await chromium.launch({headless: true});
    const page = await browser.newPage({viewport: {width: 390, height: 844}, hasTouch: true}), errors = []; page.on('pageerror', e => errors.push(e.message));
    await page.goto(config.origin + '/'); await page.waitForFunction(() => window.__ikarus?.W?.machines?.length === 25, null, {timeout: 60000});
    await page.locator('#b-board').click(); await page.keyboard.press('Escape');
    const outside = () => page.evaluate(() => { const {W, cam} = window.__ikarus;
      return W.machines.filter(m => { const p = cam.project(m.x, m.y, m.z); return !p || p.x < 0 || p.y < 0 || p.x > cam.w || p.y > cam.h; }).map(m => m.id); });
    // The camera glides through views that show every machine, so only its view at rest counts.
    await page.waitForTimeout(1000); await page.waitForFunction(() => { const {W, cam, cs} = window.__ikarus;
      return cs.rest && W.machines.every(m => { const p = cam.project(m.x, m.y, m.z); return p && p.x >= 0 && p.y >= 0 && p.x <= cam.w && p.y <= cam.h; }); }, null, {timeout: 30000})
      .catch(async () => assert.fail('off screen: ' + (await outside()).join(', ')));
    assert.deepEqual(errors, []);
  } finally {
    if (browser) await browser.close(); await server.stop(); await rm(directory, {recursive: true});
  }
});
