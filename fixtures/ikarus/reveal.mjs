import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {once} from 'node:events';
import {readFile, utimes} from 'node:fs/promises';
import {createServer} from 'node:http';
import {join} from 'node:path';
import {createInterface} from 'node:readline';
import test from 'node:test';

const [binary, directory] = process.argv.slice(2);

test('the receiver verifies each Show target and only returns the matching result', {timeout: 10000}, async t => {
  let ready;
  const commands = new Promise(resolve => { ready = resolve; }), results = [];
  const server = createServer(async (req, res) => {
    if (req.method === 'GET' && req.url === '/api/sender-commands?sender=pine') {
      res.writeHead(200, {'Content-Type': 'text/event-stream'});
      res.write('event: ping\ndata: {}\n\n');
      ready(res);
      return;
    }
    assert.equal(req.method, 'POST');
    assert.equal(req.url, '/api/sender-result');
    let body = '';
    for await (const part of req) body += part;
    results.push(JSON.parse(body));
    res.writeHead(204).end();
    server.emit('result');
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  t.after(() => { server.close(); server.closeAllConnections(); });
  const receiver = spawn(binary, ['receive', directory, 'pine'], {
    env: {SSH_ORIGINAL_COMMAND: 'snapshot-stream', IKARUS_SENDERS: 'pine',
      IKARUS_VIEWER_URL: 'http://127.0.0.1:' + server.address().port},
  });
  t.after(() => { if (receiver.exitCode === null) receiver.kill(); });
  const lines = createInterface({input: receiver.stdout})[Symbol.asyncIterator]();
  const input = JSON.parse(await readFile(new URL('pine.json', import.meta.url), 'utf8'));
  input.host.sampledAt = new Date().toISOString();
  input.showReady = true;
  receiver.stdin.write(JSON.stringify(input) + '\n');
  assert.match((await lines.next()).value ?? '', /^Snapshot accepted (unreleased|[a-f0-9]{40}) 1$/);
  const channel = await commands;
  const show = reqId => channel.write('event: show\ndata: ' +
    JSON.stringify({reqId, host: 'pine', handle: 'term_1'}) + '\n\n');
  show('ab12');
  assert.equal((await lines.next()).value, 'Show ab12 pine term_1');
  const matched = once(server, 'result');
  receiver.stdin.write('ShowResult dead fail\nShowResult ab12 ok\nShowResult ab12 fail\n');
  await matched;
  assert.deepEqual(results, [{reqId: 'ab12', ok: true}]);
  const old = new Date(Date.now() - 60000);
  await utimes(join(directory, 'pine.json'), old, old);
  const refused = once(server, 'result');
  show('cd34');
  const next = lines.next();
  assert.equal(await Promise.race([refused.then(() => 'refused'), next.then(line => line.value)]),
    'refused', 'stale target must never reach the sender');
  assert.deepEqual(results, [{reqId: 'ab12', ok: true}, {reqId: 'cd34', ok: false}]);
  receiver.stdin.end();
  assert.equal((await next).done, true);
});
