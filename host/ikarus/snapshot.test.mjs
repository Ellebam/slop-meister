import test from 'node:test';
import assert from 'node:assert/strict';
import {Readable} from 'node:stream';
import {mkdir, mkdtemp, readFile, stat, rm, realpath} from 'node:fs/promises';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {validateSnapshot, SNAPSHOT_LIMIT, readSnapshot} from './snapshot.mjs';
import {receive} from './receive.mjs';
import {LiveState, EVENT_AGE, EVENT_LIMIT} from './live-state.mjs';
import {runCollector, readCursor} from './collect.mjs';
import {sendSnapshot, sshArguments} from './send.mjs';

// These tests run as the sender called mac, which sends to a test viewer.
Object.assign(process.env, {IKARUS_HOST: 'mac', IKARUS_SEND_TARGET: 'viewer@viewer.example.test', IKARUS_SEND_HOST_KEY_ALIAS: '192.0.2.1'});

function snapshot(host = 'mac', sequence = 0) {
  return {version: 2, epoch: 'fixture-epoch', sequence, sessions: [], contexts: [], aliases: {},
    events: [{id: `${host}:event`, host, sender: `${host}:term`, receiver: host, kind: 'command', status: 'completed',
      subject: 'PRIVATE_CANARY', sourceId: 'native-event', time: new Date().toISOString()}],
    host: {id: host, status: 'live', sources: {terminals: true, runs: true, inbox: true}, sampledAt: new Date().toISOString()}};
}

test('a completed snapshot precedes transport, failed delivery retains its cursor and retries the exact batch at a safe spacing', {timeout: 5000}, async t => {
  const root = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-delivery-'))), controller = new AbortController();
  const attempts = [], commits = []; let now = 0, scans = 0;
  const sources = {initialized: false, refresh: async () => false, inputs: () => ({})};
  t.signal.addEventListener('abort', () => controller.abort(), {once: true});
  try {
    await runCollector('mac', {}, {directory: root, signal: controller.signal, sources, clock: () => now,
      collect: async (_host, previous) => { scans++; now += scans === 1 ? 22000 : 1;
        const value = validateSnapshot(snapshot('mac', scans - 1), 'mac'); value.events[0].id += scans;
        return {snapshot: value, cursor: {...previous, sequence: value.sequence, epoch: value.epoch}}; },
      async send(value) {
        attempts.push({at: now, body: JSON.stringify(value)});
        if (attempts.length === 1) { now += 11000; throw Error('No acknowledgement'); }
        await sendSnapshot(value, controller.signal, async (program, args, options) => {
          assert.equal(program, '/usr/bin/ssh'); assert.equal(args.at(-1), 'snapshot');
          assert.equal(JSON.parse(options.input).host.id, 'mac');
          await receive(Readable.from([options.input]), root, 'snapshot', 'mac');
        });
      },
      onError: () => commits.push('failed'),
      async pause(ms) {
        const cursor = await readCursor(join(root, 'cursor.json'));
        commits.push(cursor.sequence ?? 'absent'); now += ms;
        if (attempts.length === 3) controller.abort();
      }});
    assert.equal(scans, 2); assert.equal(attempts[0].at, 22000);
    assert.equal(attempts[1].body, attempts[0].body);
    assert.equal(attempts[1].at, 35000); assert.equal(attempts[2].at, 37001);
    assert.deepEqual(commits, ['failed', 'absent', 0, 1]);
    assert.equal((await readSnapshot(join(root, 'mac.json'), 'mac')).sequence, 1);
    const args = sshArguments('/a directory/with spaces', '/a home');
    for (const value of ['IdentitiesOnly=yes', 'IdentityAgent=none', 'CertificateFile=none', 'StrictHostKeyChecking=yes',
      'ClearAllForwardings=yes', 'ForwardAgent=no', 'ControlMaster=no']) assert.ok(args.includes(value));
    assert.ok(args.includes('UserKnownHostsFile="/a directory/with spaces/known_hosts"'));
  } finally { controller.abort(); await rm(root, {recursive: true}); }
});

test('continuous collection logs stage changes, minute boundaries and one recovery without source data', async t => {
  const root = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-log-')));
  const controller = new AbortController(), lines = [];
  const times = [0, 59999, 60000, 60001, 60002, 60003, 60004, 60005, 60006];
  let attempt = 0;
  t.mock.method(process.stderr, 'write', line => { lines.push([times[attempt], line]); return true; });
  const sources = {initialized: false, refresh: async () => false, inputs: () => ({})};
  try {
    await runCollector('mac', {}, {directory: root, sources, signal: controller.signal, clock: () => times[attempt],
      collect: async () => {
        if (attempt < 3) throw Error('PRIVATE_CANARY command /private/path');
        return {snapshot: validateSnapshot(snapshot('mac'), 'mac'), cursor: {sequence: 1}};
      },
      send: async () => { if (attempt === 3 || attempt === 8) throw Error('PRIVATE_CANARY'); },
      pause: async () => {
        attempt++;
        if (attempt === 4) await mkdir(join(root, 'mac.json'));
        if (attempt === 5) {
          await rm(join(root, 'mac.json'), {recursive: true});
          await mkdir(join(root, 'cursor.json'));
        }
        if (attempt === 6) await rm(join(root, 'cursor.json'), {recursive: true});
        if (attempt === times.length) controller.abort();
      }});
    const at = ms => new Date(ms).toISOString();
    assert.deepEqual(lines, [[0, 'Snapshot failed: collect'], [60000, 'Snapshot failed: collect'],
      [60001, 'Snapshot failed: send (local)'], [60002, 'Snapshot failed: publish'],
      [60003, 'Snapshot failed: cursor'], [60004, 'Snapshot recovered'],
      [60006, 'Snapshot failed: send (local)']].map(([ms, line]) => [ms, `${at(ms)} ${line}\n`]));
  } finally { controller.abort(); await rm(root, {recursive: true}); }
});

test('restricted receiver accepts only a bounded Mac snapshot and fixed command', async () => {
  const root = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-receiver-')));
  try {
    await receive(Readable.from([JSON.stringify(snapshot())]), root, 'snapshot', 'mac');
    const path = join(root, 'mac.json'), original = await readFile(path, 'utf8');
    assert.ok(!original.includes('PRIVATE_CANARY')); assert.equal((await stat(path)).mode & 0o777, 0o640);
    assert.equal((await readSnapshot(path, 'mac')).host.id, 'mac');
    await assert.rejects(receive(Readable.from([JSON.stringify(snapshot('mac', 1))]), root, 'sh -c anything'), /Snapshot command required/);
    await assert.rejects(receive(Readable.from([JSON.stringify(snapshot('spruce'))]), root, 'snapshot', 'mac'), /Invalid snapshot identity/);
    await assert.rejects(receive(Readable.from(['x'.repeat(SNAPSHOT_LIMIT + 1)]), root, 'snapshot', 'mac'), /byte limit/);
    assert.equal(await readFile(path, 'utf8'), original);
    const bad = snapshot(); bad.contexts = [{id: '../escape', kind: 'vault', agents: []}];
    assert.throws(() => validateSnapshot(bad, 'mac'), /Invalid endpoint/);
    await assert.rejects(receive(Readable.from([JSON.stringify(bad)]),root,'snapshot','mac'),/Invalid endpoint/);
    assert.equal(await readFile(path,'utf8'),original);
  } finally { await rm(root, {recursive: true}); }
});

test('version 2 carries the new fixed kinds and a bounded token count, and refuses version 1, unknown words and oversize counts', () => {
  const input = snapshot('spruce');
  input.events = ['model call', 'subagent', 'tool'].map((kind, index) => ({...input.events[0], id: `spruce:event-${index}`, kind,
    receiver: kind === 'model call' ? 'spruce:model' : 'spruce', rawType: kind === 'model call' ? 'usage' : 'tool_use', tokens: 1234, subject: 'PRIVATE_CANARY'}));
  const value = validateSnapshot(input, 'spruce');
  assert.equal(value.version, 2);
  assert.deepEqual(value.events.map(event => [event.kind, event.subject, event.receiver, event.tokens, event.rawType]),
    [['model call', 'Model call', 'spruce:model', 1234, 'usage'], ['subagent', 'Subagent', 'spruce', null, 'tool_use'], ['tool', 'Tool', 'spruce', null, 'tool_use']]);
  assert.ok(!JSON.stringify(value).includes('PRIVATE_CANARY'));
  for (const tokens of [-1, 1.5, 1e9 + 1, '12', {}, null]) {
    assert.equal(validateSnapshot({...input, events: [{...input.events[0], tokens}]}, 'spruce').events[0].tokens, null);
  }
  const progress = value => validateSnapshot({...input, host: {...input.host, progress: value}}, 'spruce').host.progress;
  assert.deepEqual(progress({status: 'read', sessions: 3, rows: ['PRIVATE_CANARY']}), {status: 'read', sessions: 3});
  for (const hostile of [undefined, 'read', {status: '<img>', sessions: 201}, {status: 'PRIVATE_CANARY', sessions: -1}]) assert.deepEqual(progress(hostile), {status: 'off', sessions: 0});
  assert.throws(() => validateSnapshot({...input, version: 1}, 'spruce'), /Invalid snapshot identity/);
  assert.throws(() => validateSnapshot({...input, version: 3}, 'spruce'), /Invalid snapshot identity/);
  assert.throws(() => validateSnapshot({...input, events: [{...input.events[0], kind: 'model answer'}]}, 'spruce'), /Invalid activity kind/);
  assert.throws(() => validateSnapshot({...input, events: Array.from({length: 1001}, () => input.events[0])}, 'spruce'), /Snapshot row limit/);
  const full = validateSnapshot({...input, events: Array.from({length: 1000}, (_, index) => ({...input.events[0], id: `spruce:term-fixture-0000:msg_${String(index).padStart(24, '0')}`,
    sourceId: `msg_${String(index).padStart(24, '0')}`, sender: 'spruce:term-fixture-0000', observedAt: input.events[0].time}))}, 'spruce');
  assert.ok(Buffer.byteLength(JSON.stringify(full)) < SNAPSHOT_LIMIT);
});

test('only bot sessions carry valid Orca bot ids through the snapshot', () => {
  const sent = (botId, id = 'mac:bot:Arlo') => validateSnapshot({...snapshot(), sessions: [{host: 'mac', id, botId}]}, 'mac').sessions[0];
  for (const id of ['bot-1', 'A_'.repeat(64)]) assert.equal(sent(id).botId, id);
  for (const id of ['a/b', 'a'.repeat(129), 'access-request', '', 1]) assert.ok(!Object.hasOwn(sent(id), 'botId'));
  assert.ok(!Object.hasOwn(sent('bot-1', 'mac:term'), 'botId'));
});

test('the facts of a session and the flavour of an event pass only as fixed words and bounded numbers', () => {
  const input = snapshot('spruce'), base = {id: 'spruce:term', host: 'spruce', name: 'fixture'};
  const facts = extra => { const [session] = validateSnapshot({...input, sessions: [{...base, ...extra}]}, 'spruce').sessions;
    return [session.stage, session.stepStartedAt, session.expectedFinishAt, session.rounds, session.manager, session.managerHost, session.turn, session.startedAt, session.estimateSessions]; };
  assert.deepEqual(facts({stage: 'proof', stepStartedAt: 1794391200, expectedFinishAt: 1794394800, rounds: 2, manager: 'lead_1.x', managerHost: 'mac', turn: 'quiet', startedAt: 1794390000, estimateSessions: 0}),
    ['proof', 1794391200, 1794394800, 2, 'lead_1.x', 'mac', 'quiet', 1794390000, 0]);
  assert.deepEqual(facts({}), ['', null, null, null, '', '', '', null, null]);
  assert.deepEqual(facts({stage: 'PRIVATE_CANARY', stepStartedAt: -1, expectedFinishAt: 1e11 + 1, rounds: 1001, manager: '<img src=x>', managerHost: '../elsewhere', turn: 'PRIVATE_CANARY', startedAt: -1, estimateSessions: 10001}), ['', null, null, null, '', '', '', null, null]);
  assert.deepEqual(facts({stage: ['proof'], stepStartedAt: '5', expectedFinishAt: 1.5, rounds: {}, manager: 'PRIVATE CANARY', managerHost: ['mac'], turn: null, startedAt: '5', estimateSessions: 1.5}), ['', null, null, null, '', '', '', null, null]);
  const flavour = extra => { const [event] = validateSnapshot({...input, events: [{...input.events[0], ...extra}]}, 'spruce').events; return [event.step, event.github, event.fileClass, event.reason]; };
  assert.deepEqual(flavour({step: 'merge', github: true}), ['merge', true, null, null]);
  assert.deepEqual(flavour({step: 'PRIVATE_CANARY', github: 'yes', fileClass: 'code', reason: 'harvest'}), [null, false, null, null]);
  assert.deepEqual(flavour({kind: 'file edit', fileClass: 'test', step: 'merge', github: true}), [null, false, 'test', null]);
  assert.deepEqual(flavour({kind: 'file read', fileClass: 'PRIVATE_CANARY'}), [null, false, null, null]);
  assert.deepEqual(flavour({kind: 'session end', reason: 'harvest'}), [null, false, null, 'harvest']);
  assert.deepEqual(flavour({kind: 'session end', reason: 'PRIVATE_CANARY'}), [null, false, null, null]);
  assert.deepEqual(flavour({kind: 'session start', reason: 'harvest'}), [null, false, null, null]);
});

test('the viewer keeps events by their own time through a gap, an outage, a new epoch and a restart', () => {
  const live = new LiveState({host: 'spruce', senders: ['mac'], labels: {mac: 'Mac'}}), now = Date.now();
  const value = (sequence, events, extra = {}) => { const input = {...snapshot('mac', sequence), ...extra}; if (events) input.events = events;
    return {...validateSnapshot(input, 'mac'), receivedAt: now}; };
  const event = (name, age = 0, status = 'completed') => ({id: `mac:${name}`, host: 'mac', sender: 'mac:term', receiver: 'mac', kind: 'command', status, time: new Date(now - age).toISOString()});
  const ids = () => live.value().events.map(item => item.id), mac = () => live.value().hosts.find(host => host.id === 'mac');
  live.apply(value(0, [event('a')]), now); assert.deepEqual(ids(), ['mac:a']); assert.equal(mac().gap, true);
  live.apply(value(1, [event('b')]), now); assert.deepEqual(ids(), ['mac:a', 'mac:b']); assert.equal(mac().gap, false);
  live.missing('mac'); assert.deepEqual(ids(), ['mac:a', 'mac:b']); assert.equal(mac().status, 'unavailable'); assert.equal(mac().gap, true);
  live.apply(value(3, [event('c')]), now); assert.deepEqual(ids(), ['mac:a', 'mac:b', 'mac:c']); assert.equal(mac().gap, true);
  live.apply(value(1, [event('rollback')]), now); assert.equal(live.previous.get('mac').sequence, 3); assert.ok(!ids().includes('mac:rollback'));
  live.apply(value(0, [event('d')], {epoch: 'new-source'}), now); assert.deepEqual(ids(), ['mac:a', 'mac:b', 'mac:c', 'mac:d']);
  live.apply(value(1, [event('old', EVENT_AGE + 1000), event('ahead', -120000), {...event('undated'), time: 'never'}]), now);
  assert.deepEqual(ids(), ['mac:a', 'mac:b', 'mac:c', 'mac:d']);
  live.prune(now + EVENT_AGE + 1000); assert.deepEqual(ids(), []);
  const stale = new LiveState({host: 'spruce', senders: ['mac'], labels: {mac: 'Mac'}}); stale.apply({...value(4, [event('late')]), receivedAt: now - 30000}, now);
  assert.deepEqual(stale.value().events.map(item => item.id), ['mac:late']); assert.equal(stale.value().hosts.find(host => host.id === 'mac').status, 'unavailable');
});

test('one host cannot starve the other, and each stored or changed event gets a rising sequence number', () => {
  const live = new LiveState({host: 'spruce', senders: ['mac'], labels: {mac: 'Mac'}}), now = Date.now();
  const event = (host, name, status = 'completed', age = 0) => ({id: `${host}:${name}`, host, sender: `${host}:term`, receiver: host, kind: 'command', status, time: new Date(now - age).toISOString()});
  const apply = (host, sequence, events) => live.apply({...validateSnapshot({...snapshot(host, sequence), events}, host), receivedAt: now}, now);
  apply('spruce', 0, [event('spruce', 'only')]);
  for (let batch = 0; batch < 3; batch++) apply('mac', batch, Array.from({length: 1000}, (_, index) => event('mac', `burst-${batch}-${index}`)));
  let events = live.value().events;
  assert.equal(events.filter(item => item.host === 'mac').length, EVENT_LIMIT); assert.ok(events.some(item => item.id === 'spruce:only'));
  assert.ok(!events.some(item => item.id === 'mac:burst-0-0')); assert.ok(events.some(item => item.id === 'mac:burst-2-999'));
  const top = live.value().sequence; assert.equal(top, 3001);
  apply('spruce', 1, [event('spruce', 'only'), event('spruce', 'call', 'requested', 2000)]);
  assert.equal(live.value().sequence, top + 1);
  apply('spruce', 2, [{...event('spruce', 'call', 'completed', 1000)}]);
  events = live.value().events.filter(item => item.id === 'spruce:call');
  assert.equal(events.length, 1); assert.equal(events[0].status, 'completed'); assert.equal(events[0].sequence, top + 2);
});

test('repeated incomplete snapshots retain at most 200 current contexts per host',()=>{
  const live=new LiveState({host: 'spruce', senders: ['mac'], labels: {mac: 'Mac'}}),now=Date.now();
  for(const host of ['mac','spruce'])for(let batch=0;batch<3;batch++){
    const input=snapshot(host,batch);input.host.sources.terminals=false;
    input.contexts=Array.from({length:200},(_,index)=>({id:`${host}:context-${batch}-${index}`,kind:'workspace',agents:[]}));
    live.apply({...validateSnapshot(input,host),receivedAt:now},now);
    const retained=live.value().contexts.filter(item=>item.host===host);
    assert.equal(retained.length,200);
    assert.ok(retained.every(item=>item.id.startsWith(`${host}:context-${batch}-`)));
    assert.equal(live.value().hosts.find(item=>item.id===host).truncated,batch>0);
  }
  assert.equal(live.value().contexts.length,400);
});

test('current contexts take priority while stale entries and truncation survive incomplete inventory',()=>{
  const live=new LiveState({host: 'spruce', senders: ['mac'], labels: {mac: 'Mac'}}),now=Date.now();
  const apply=(sequence,contexts,terminals=true,truncated=false)=>{
    const input=snapshot('mac',sequence);input.contexts=contexts;
    input.host.sources.terminals=terminals;input.host.truncated=truncated;
    live.apply({...validateSnapshot(input,'mac'),receivedAt:now},now);
    return live.value();
  };
  const prior=Array.from({length:200},(_,index)=>({id:`mac:context-${index}`,kind:'workspace',name:'Old',agents:[]}));
  apply(0,prior);
  const current=[{...prior[0],name:'Current'},{...prior[0],id:'mac:new',name:'New'}];
  let state=apply(1,current,false);
  assert.equal(state.contexts.length,200);
  assert.deepEqual(state.contexts.slice(0,2).map(item=>[item.id,item.name,item.availability]),
    [['mac:context-0','Current','observed'],['mac:new','New','observed']]);
  assert.ok(state.contexts.slice(2).every(item=>item.availability==='unavailable'));
  assert.ok(!state.contexts.some(item=>item.id==='mac:context-199'));
  assert.equal(state.hosts[0].truncated,true);
  state=apply(2,[],false);
  assert.equal(state.contexts.length,200);assert.equal(state.hosts[0].truncated,true);
  state=apply(3,current);
  assert.equal(state.contexts.length,2);assert.equal(state.hosts[0].truncated,false);
  state=apply(4,current,true,true);assert.equal(state.hosts[0].truncated,true);
});

test('a harvested task passes as checked names, a known tool and bounded times, and a task the viewer cannot read makes the whole list unavailable', () => {
  const input = snapshot('spruce'), finished = value => validateSnapshot({...input, host: {...input.host, finished: value}}, 'spruce').host.finished;
  const task = {name: 'harvested', tool: 'Claude Code', project: 'fixture', start: 1795000000, end: 1795003600, seconds: 3000, earlier: true, sessions: ['PRIVATE_CANARY'], model: 'PRIVATE_CANARY'};
  const read = finished({status: 'read', tasks: [task, {...task, name: null, project: null, earlier: 'yes'}, {...task, project: ''}], rows: ['PRIVATE_CANARY']});
  assert.deepEqual(read, {status: 'read', tasks: [{name: 'harvested', tool: 'Claude Code', project: 'fixture', start: 1795000000, end: 1795003600, seconds: 3000, earlier: true},
    {name: null, tool: 'Claude Code', project: null, start: 1795000000, end: 1795003600, seconds: 3000, earlier: false},
    {name: 'harvested', tool: 'Claude Code', project: '', start: 1795000000, end: 1795003600, seconds: 3000, earlier: true}]});
  assert.ok(!JSON.stringify(read).includes('PRIVATE_CANARY'));
  for (const hostile of [{name: '<img src=x>'}, {name: ''}, {project: 'fixture <b>'}, {tool: 'claude'}, {start: -1}, {end: 1794999999}, {end: 1e12}, {seconds: 1.5}, {seconds: '60'}, {name: undefined}])
    assert.deepEqual(finished({status: 'read', tasks: [task, {...task, ...hostile}]}), {status: 'unavailable', tasks: []}, JSON.stringify(hostile));
  assert.deepEqual(finished({status: 'unavailable', tasks: [task]}), {status: 'unavailable', tasks: []});
  for (const hostile of [undefined, 'read', {status: 'PRIVATE_CANARY', tasks: [task]}]) assert.deepEqual(finished(hostile), {status: 'off', tasks: []});
  assert.throws(() => finished({status: 'read', tasks: Array.from({length: 201}, () => task)}), /Snapshot row limit/);
  assert.throws(() => finished({status: 'read', tasks: 'harvested'}), /Snapshot row limit/);
});
