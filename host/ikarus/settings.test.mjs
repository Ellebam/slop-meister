import test from 'node:test';
import assert from 'node:assert/strict';
import {sendTarget, sshArguments} from './send.mjs';
import {senderList, botTables} from './server.mjs';
import {localHost, hostLabels} from './snapshot.mjs';
import {dispatcherName} from './source-bots.mjs';

// Every setting is checked at start, so a wrong value stops Ikarus before it listens or calls ssh.
const refuses = (read, env, message) => assert.throws(() => read(env), {message}, JSON.stringify(env));

test('a send target or alias that could become an ssh option is refused', () => {
  for (const target of ['-oProxyCommand=x@h', 'user@-oProxyCommand=x', 'user@host extra', 'user@host\n', 'host', ''])
    refuses(sendTarget, {IKARUS_SEND_TARGET: target}, 'Invalid IKARUS_SEND_TARGET');
  for (const alias of ['-oProxyCommand=x', 'a b', 'a\nb'])
    refuses(sendTarget, {IKARUS_SEND_TARGET: 'viewer@viewer.example.test', IKARUS_SEND_HOST_KEY_ALIAS: alias}, 'Invalid IKARUS_SEND_HOST_KEY_ALIAS');
  const to = sendTarget({IKARUS_SEND_TARGET: 'viewer@viewer.example.test', IKARUS_SEND_HOST_KEY_ALIAS: '192.0.2.1'});
  assert.deepEqual(to, {target: 'viewer@viewer.example.test', alias: '192.0.2.1'});
  assert.ok(sshArguments('/srv', '/home/viewer', 'snapshot', to).includes('HostKeyAlias=192.0.2.1'));
});

test('host names, senders and labels are refused unless they keep the host rule', () => {
  for (const host of [undefined, '', 'Mac', 'a b', 'cursor', '-x']) refuses(localHost, {IKARUS_HOST: host}, 'Invalid IKARUS_HOST');
  for (const senders of ['bad name', 'mac,', 'cursor', 'Mac']) refuses(senderList, {IKARUS_SENDERS: senders}, 'Invalid IKARUS_SENDERS');
  for (const labels of ['[]', '{"Bad":"x"}', '{"mac":""}', '{"mac":"a\\u0001"}', '{"mac":1}']) refuses(hostLabels, {IKARUS_LABELS: labels}, 'Invalid IKARUS_LABELS');
  assert.deepEqual(senderList({IKARUS_SENDERS: ''}), []);
  assert.deepEqual(senderList({IKARUS_SENDERS: 'mac,mac-studio'}), ['mac', 'mac-studio']);
  assert.deepEqual(hostLabels({IKARUS_LABELS: '{"mac":"Mac"}'}), {mac: 'Mac'});
});

test('bot settings are refused unless each names a bot and a valid value', () => {
  for (const colours of ['[]', '{"Arlo":1}', '{"arlo":-1}', '{"arlo":1.5}', '{"arlo":999}']) refuses(botTables, {IKARUS_COLOURS: colours}, 'Invalid IKARUS_COLOURS');
  // A bot holds two or more different projects together, the page places it between the first two.
  for (const oversees of ['{"Arlo":[]}', '{"Arlo":["one"]}', '{"Arlo":"one"}', '{"Arlo":["One","two"]}', '{"Arlo":["one","one"]}'])
    refuses(botTables, {IKARUS_OVERSEES: oversees}, 'Invalid IKARUS_OVERSEES');
  for (const name of ['a b', '-x', 'bot\n']) refuses(dispatcherName, {IKARUS_DISPATCHER: name}, 'Invalid IKARUS_DISPATCHER');
  assert.deepEqual(botTables({IKARUS_COLOURS: '{"arlo":1}', IKARUS_OVERSEES: '{"Arlo":["one","two"]}'}), {colours: {arlo: 1}, oversees: {Arlo: ['one', 'two']}});
  assert.equal(dispatcherName({}), '');
  assert.equal(dispatcherName({IKARUS_DISPATCHER: 'Lead'}), 'Lead');
});
