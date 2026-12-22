import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {readFile} from 'node:fs/promises';
import {join} from 'node:path';
import {createSender} from '../../host/ikarus/send.mjs';

const [binary, directory] = process.argv.slice(2);
process.umask(0o077);
Object.assign(process.env, {IKARUS_HOST: 'pine', IKARUS_SEND_TARGET: 'viewer@viewer.invalid'});
const input = JSON.parse(await readFile(new URL('pine.json', import.meta.url), 'utf8'));
input.sessions.push({host: 'pine', id: 'pine:bot:Oak', name: 'Oak',
  icon: 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII='});
let connections = 0;
const sender = createSender({
  timeout: 5000,
  oneShot: () => assert.fail('receiver rejected the stream'),
  spawn(program, args, options) {
    assert.equal(program, '/usr/bin/ssh');
    assert.equal(args.at(-1), 'snapshot-stream');
    connections++;
    return spawn(binary, ['receive', directory, 'pine'], {...options,
      env: {SSH_ORIGINAL_COMMAND: args.at(-1), IKARUS_SENDERS: 'pine'}});
  },
});
try {
  for (const sequence of [1, 2]) {
    input.sequence = sequence;
    await sender.send(input);
    // The second frame refers to the first icon. The published file must stand alone.
    const file = JSON.parse(await readFile(join(directory, 'pine.json'), 'utf8'));
    const [worker, bot] = file.sessions;
    assert.deepEqual([file.sequence, worker.name], [sequence, 'garden']);
    assert.equal(bot.icon, input.sessions[1].icon);
    assert.match(bot.iconRevision, /^[a-f0-9]{12}$/);
  }
  assert.equal(connections, 1);
} finally {
  sender.close();
}
