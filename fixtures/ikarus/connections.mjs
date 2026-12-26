import assert from 'node:assert/strict';
import test from 'node:test';
import {connect} from 'node:net';
import {once} from 'node:events';
import {setTimeout as delay} from 'node:timers/promises';
import {viewer} from './viewer.mjs';
import {LiveState} from '../../host/ikarus/live-state.mjs';

const directory = process.argv[3], senders = ['ash', 'elm', 'fir', 'pine'], config = {};
let view;
test.before(async () => { view = await viewer(directory, new LiveState({host: 'spruce', senders}), config); });
test.after(() => view.stop());

// Every socket that a test opens closes with the test.
const sockets = t => {
  const open = [];
  t.after(() => open.forEach(socket => socket.destroy()));
  return async count => {
    const added = Array.from({length: count}, () => connect(Number(new URL(config.origin).port), '127.0.0.1'));
    open.push(...added);
    for (const socket of added) {
      socket.on('error', () => {});
      const parts = [];
      socket.on('data', part => parts.push(part));
      socket.text = () => Buffer.concat(parts).toString('latin1');
      socket.ended = new Promise(resolve => socket.once('close', () => resolve(performance.now())));
    }
    await Promise.all(added.map(socket => once(socket, 'connect')));
    return added;
  };
};
const send = (socket, path, more = '') => socket.write(`${more ? 'POST' : 'GET'} ${path} HTTP/1.1\r\nHost: ${config.host}\r\n${more}\r\n`);
// The status, or "cut" when the body is shorter than its length, or "none" when nothing came.
const answer = async socket => {
  await socket.ended;
  const [head, ...rest] = socket.text().split('\r\n\r\n'), length = Number(/^content-length: (\d+)$/im.exec(head)?.[1]);
  return !head ? 'none' : rest.join('\r\n\r\n').length === length ? Number(head.split(' ')[1]) : 'cut';
};
const count = answers => answers.reduce((all, one) => ({...all, [one]: (all[one] ?? 0) + 1}), {});

// The files of one page: the page itself, its styles and every script that a script names.
async function pageFiles() {
  const index = await (await fetch(config.origin + '/')).text(), files = new Set(['/']), todo = [...index.matchAll(/(?:href|src)="\.(\/v\/[^"]+)"/g)].map(m => m[1]);
  for (const file of todo) {
    if (files.has(file)) continue;
    files.add(file);
    const text = await (await fetch(config.origin + file)).text();
    if (file.endsWith('.mjs')) for (const [, name] of text.matchAll(/(?:from|import\()\s*'\.\/([^']+)'/g)) todo.push(file.replace(/[^/]+$/, name));
  }
  return [...files];
}
// All connections are open before the first request leaves.
async function load(open, files) {
  const all = await open(files.length);
  all.forEach((socket, i) => send(socket, files[i]));
  return count(await Promise.all(all.map(answer)));
}

test('62 connections at once get 62 complete answers', {timeout: 60000}, async t => {
  const files = await pageFiles();
  assert.ok(files.length >= 31, String(files.length));
  assert.deepEqual(await load(sockets(t), [...files, ...files].slice(0, 62)), {200: 62});
});

test('two pages load completely while every stream is open', {timeout: 60000}, async t => {
  const open = sockets(t), files = await pageFiles(), streams = await open(14);
  streams.forEach((socket, i) => send(socket, i < 10 ? '/api/events' : '/api/sender-commands?sender=' + senders[i - 10]));
  while (!streams.every(socket => /\r\n\r\n[^]*event: /.test(socket.text()))) { assert.ok(!streams.some(socket => socket.closed), 'a stream closed'); await delay(20); }
  assert.deepEqual(await load(open, [...files, ...files]), {200: 2 * files.length});
  assert.ok(!streams.some(socket => socket.closed), 'a stream closed');
});

test('silent clients delay nobody, lose their places, and are bounded', {timeout: 60000}, async t => {
  const open = sockets(t), start = performance.now(), silent = await open(64);
  assert.deepEqual(await load(open, Array(60).fill('/api/version')), {200: 60});
  assert.ok(performance.now() - start < 4000, 'the answers waited for the silent clients');
  // More than all places: those above the limit close at once, the others after the header time.
  silent.push(...await open(80));
  await delay(1000);
  const refused = silent.filter(socket => socket.closed).length;
  assert.equal(refused, 144 - 128);
  const ends = await Promise.all(silent.map(socket => socket.ended));
  assert.ok(Math.max(...ends) - start < 12000, String(Math.max(...ends) - start));
  assert.ok(silent.every(socket => !/ 200 /.test(socket.text())));
  assert.deepEqual(await load(open, Array(62).fill('/api/version')), {200: 62});
});

test('an answer above the limit waits, but only for a short time', {timeout: 60000}, async t => {
  // A request without its body holds the place of an answer for five seconds.
  const open = sockets(t), hold = async () => (await open(20)).forEach(socket => send(socket, '/api/show', `Origin: ${config.origin}\r\nContent-Type: application/json\r\nContent-Length: 9\r\n`));
  await hold(); await delay(1000);
  const [soon] = await open(1); send(soon, '/api/version'); await delay(100);
  await hold(); await delay(100);
  const [late] = await open(1), start = performance.now(); send(late, '/api/version');
  assert.equal(await answer(soon), 200);
  assert.equal(await answer(late), 503);
  const waited = await late.ended - start;
  assert.ok(waited > 4000 && waited < 8000, String(waited));
});
