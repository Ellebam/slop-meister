import test from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import {createServer, PORT} from './server.mjs';
import {LiveState} from './live-state.mjs';
import {validateSnapshot} from './snapshot.mjs';

test('event stream capacity leaves HTTP state reachable and healthy large frames drain', async () => {
  const server=createServer(()=>({control:'STREAM_CONTROL',padding:'x'.repeat(128*1024),sessions:[],events:[],hosts:[]}));
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  const root=`http://127.0.0.1:${server.address().port}`,clients=[];
  const stream=()=>new Promise((resolve,reject)=>{
    const req=http.get(root+'/api/events',{headers:{Host:`127.0.0.1:${PORT}`}},res=>{
      const client={req,res,frames:0,buffer:''};clients.push(client);
      res.on('data',chunk=>{client.buffer+=chunk;while(client.buffer.includes('\n\n')){
        const index=client.buffer.indexOf('\n\n'),frame=client.buffer.slice(0,index);client.buffer=client.buffer.slice(index+2);
        if(frame.startsWith('event: state'))client.frames++;
        if(client.frames===1)resolve(client);
      }});
      if(res.statusCode!==200)resolve(client);
    });req.on('error',reject);
  });
  try{
    for(let i=0;i<10;i++){const client=await stream();assert.equal(client.res.statusCode,200);assert.equal(client.frames,1);}
    const refused=await stream();assert.equal(refused.res.statusCode,503);assert.equal(refused.res.headers['retry-after'],'5');
    const body=await new Promise((resolve,reject)=>{http.get(root+'/api/state',{headers:{Host:`127.0.0.1:${PORT}`}},res=>{
      assert.equal(res.statusCode,200);let body='';res.on('data',chunk=>body+=chunk);res.on('end',()=>resolve(body));
    }).on('error',reject);});
    assert.equal(JSON.parse(body).control,'STREAM_CONTROL');
    server.broadcast();
    await new Promise(resolve=>setImmediate(resolve));
    assert.ok(clients.slice(0,10).every(client=>!client.res.destroyed));
  }finally{for(const client of clients)client.req.destroy();server.closeStreams();server.closeAllConnections();await new Promise(resolve=>server.close(resolve));}
});

test('a stream gets one full state, then each event once, a result as a change of its request, and a session change without a new event', async () => {
  const live = new LiveState({host: 'spruce', senders: ['mac'], labels: {mac: 'Mac'}}), now = Date.now();
  const event = (name, status) => ({id: `spruce:${name}`, host: 'spruce', sender: 'spruce:term', receiver: 'spruce', kind: 'command', status, time: new Date(now).toISOString()});
  let sequence = 0;
  const apply = (events, sessions = []) => live.apply({...validateSnapshot({version: 2, epoch: 'fixture-epoch', sequence: sequence++, sessions, contexts: [], aliases: {}, events,
    host: {id: 'spruce', status: 'live', sources: {terminals: true, runs: true, inbox: true}, sampledAt: new Date(now).toISOString()}}, 'spruce'), receivedAt: now}, now);
  apply([event('before', 'completed')]);
  const server = createServer(() => live.value());
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  const frames = []; let buffer = '', waiting = null;
  const next = () => frames.length ? Promise.resolve(frames.shift()) : new Promise(resolve => { waiting = resolve; });
  const req = http.get(`http://127.0.0.1:${server.address().port}/api/events`, {headers: {Host: `127.0.0.1:${PORT}`}}, res => res.on('data', chunk => {
    buffer += chunk;
    while (buffer.includes('\n\n')) { const index = buffer.indexOf('\n\n'), body = buffer.slice(0, index); buffer = buffer.slice(index + 2);
      if (!body.startsWith('event: state')) continue;
      frames.push(JSON.parse(body.slice(body.indexOf('data: ') + 6))); if (waiting) { const resolve = waiting; waiting = null; resolve(frames.shift()); } }
  }));
  const brief = frame => frame.events.map(item => [item.id, item.status]);
  try {
    assert.deepEqual(brief(await next()), [['spruce:before', 'completed']]);
    apply([event('call', 'requested')]); server.broadcast();
    assert.deepEqual(brief(await next()), [['spruce:call', 'requested']]);
    apply([event('call', 'completed')]); server.broadcast();
    assert.deepEqual(brief(await next()), [['spruce:call', 'completed']]);
    apply([], [{id: 'spruce:term', host: 'spruce', name: 'fixture', status: 'connected'}]); server.broadcast();
    const quiet = await next();
    assert.deepEqual(quiet.events, []); assert.deepEqual(quiet.sessions.map(item => item.id), ['spruce:term']);
    const state = JSON.parse(await new Promise((resolve, reject) => http.get(`http://127.0.0.1:${server.address().port}/api/state`, {headers: {Host: `127.0.0.1:${PORT}`}}, res => {
      let body = ''; res.on('data', chunk => body += chunk); res.on('end', () => resolve(body)); }).on('error', reject)));
    assert.deepEqual(brief(state), [['spruce:before', 'completed'], ['spruce:call', 'completed']]);
  } finally { req.destroy(); server.closeStreams(); server.closeAllConnections(); await new Promise(resolve => server.close(resolve)); }
});

test('delta stream sends small event frames across new sampledAt and resources, full state on session changes, and ping heartbeats', async () => {
  const live = new LiveState({host: 'spruce', senders: ['mac'], labels: {mac: 'Mac'}}), now = Date.now();
  const sessions = Array.from({length: 20}, (_, i) => ({id: `spruce:term-${i}`, host: 'spruce', name: `worker-${i}`, tool: 'Claude Code', status: 'connected', plot: 'hollow'}));
  const event = (name, status) => ({id: `spruce:${name}`, host: 'spruce', sender: 'spruce:term-0', receiver: 'spruce', kind: 'command', status, time: new Date(now).toISOString()});
  let sequence = 0;
  const apply = (events, list = sessions, cpu = 10, bytesRead = 100) => live.apply({...validateSnapshot({version: 2, epoch: 'delta-epoch', sequence: sequence++, sessions: list, contexts: [], aliases: {}, events,
    host: {id: 'spruce', status: 'live', sources: {terminals: true, runs: true, inbox: true}, sampledAt: new Date(now + sequence * 1000).toISOString(),
      inventoryAt: new Date(now + sequence * 1000).toISOString(), activity: {gaps: 0, unavailable: 0, dropped: 0, bytesRead},
      resources: {cpuPercent: cpu, memoryUsed: 1000, memoryTotal: 2000, load: [1, 1, 1]}}}, 'spruce'), receivedAt: now + sequence * 1000}, now + sequence * 1000);
  // Two initial snapshots establish continuous steady state (gap: false) before the client connects.
  apply([event('init', 'completed')]);
  apply([], sessions, 12, 200);
  const server = createServer(() => live.value());
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  const frames = []; let buffer = '', waiting = null;
  const next = () => frames.length ? Promise.resolve(frames.shift()) : new Promise(resolve => { waiting = resolve; });
  const req = http.get(`http://127.0.0.1:${server.address().port}/api/events?delta=1`, {headers: {Host: `127.0.0.1:${PORT}`}}, res => res.on('data', chunk => {
    buffer += chunk;
    while (buffer.includes('\n\n')) {
      const index = buffer.indexOf('\n\n'), raw = buffer.slice(0, index); buffer = buffer.slice(index + 2);
      const ev = raw.match(/^event: (\S+)/m)?.[1], data = raw.slice(raw.indexOf('data: ') + 6);
      if (!ev) continue;
      frames.push({ev, bytes: Buffer.byteLength(data), data: JSON.parse(data)});
      if (waiting) { const resolve = waiting; waiting = null; resolve(frames.shift()); }
    }
  }));
  try {
    const initial = await next();
    assert.equal(initial.ev, 'state');
    // Event-only snapshot with updated sampledAt, inventoryAt, activity.bytesRead & resources sends a small `event: events` delta.
    apply([event('next', 'completed')], sessions, 42, 4096); server.broadcast();
    const delta = await next();
    assert.equal(delta.ev, 'events');
    assert.deepEqual(delta.data.events.map(e => e.id), ['spruce:next']);
    assert.ok(delta.bytes < initial.bytes / 4, `delta frame (${delta.bytes} B) must be much smaller than full state (${initial.bytes} B)`);
    // Heartbeat emits observable `event: ping`.
    server.heartbeat();
    const ping = await next();
    assert.equal(ping.ev, 'ping');
    // Structural change (new session) emits full `event: state`.
    apply([], [...sessions, {id: 'spruce:term-new', host: 'spruce', name: 'worker-new', tool: 'Codex', status: 'connected', plot: 'hollow'}], 55, 8192); server.broadcast();
    const full = await next();
    assert.equal(full.ev, 'state');
    assert.equal(full.data.sessions.length, 21);
  } finally { req.destroy(); server.closeStreams(); server.closeAllConnections(); await new Promise(resolve => server.close(resolve)); }
});
