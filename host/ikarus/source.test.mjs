import test from 'node:test';
import assert from 'node:assert/strict';
import {projectMessage, query, readHost, sourceReader, commandFor} from './source.mjs';
import {botRows, botSessions} from './source-bots.mjs';
import {metadata,readMetadata} from './metadata.mjs';
import {allowed, createServer, PORT} from './server.mjs';
import http from 'node:http';
import {mkdtemp, writeFile, appendFile, mkdir, readFile, realpath, rm} from 'node:fs/promises';
import {createHash} from 'node:crypto';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {collectOnce, runCollector} from './collect.mjs';
Object.assign(process.env, {IKARUS_HOST: 'spruce', IKARUS_DISPATCHER: 'Bobbin'});

test('native actions continue during a slow progress read, and a replacement session cannot inherit its stage', {timeout: 5000}, async t => {
  const home = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-independent-'))), controller = new AbortController();
  const workspace = join(home, 'work'), launch = join(home, '.local/state/slopmeister/launch');
  const store = join(home, '.claude/projects/fixture'), first = '11111111-2222-3333-4444-555555555555', second = '22222222-2222-3333-4444-555555555555';
  const identity = join(launch, createHash('sha256').update(workspace).digest('hex') + '.json');
  let now = Date.now(), coreActive = 0, corePeak = 0, botActive = 0, botPeak = 0, progActive = 0, progPeak = 0, release, pending = false, phase = '', wrote = false, scans = 0;
  const seen = [], errors = [];
  const record = id => JSON.stringify({type: 'assistant', timestamp: new Date().toISOString(), message: {content: [
    {type: 'tool_use', id, name: 'Bash', input: {command: 'PRIVATE_CANARY'}}]}}) + '\n';
  const bind = id => writeFile(identity, JSON.stringify({state: 'confirmed', workspace, session_id: id, tool: 'claude'}), {mode: 0o600});
  t.signal.addEventListener('abort', () => controller.abort(), {once: true});
  try {
    await mkdir(workspace); await mkdir(launch, {recursive: true}); await mkdir(store, {recursive: true});
    await bind(first); await writeFile(join(store, first + '.jsonl'), record('one'));
    await runCollector('spruce', {}, {home, directory: home, vault: join(home, 'vault'), signal: controller.signal, clock: () => now,
      query: async (_host, source) => { const isBot = source === 'bots' || source === 'chats';
        if (isBot) { botActive++; botPeak = Math.max(botPeak, botActive); } else { coreActive++; corePeak = Math.max(corePeak, coreActive); }
        await new Promise(resolve => setTimeout(resolve, 10));
        if (isBot) botActive--; else coreActive--;
        return source === 'terminals' ? {terminals: [{handle: 'term-fixture', worktreePath: workspace, agentIdentity: 'claude', connected: true}]} : source === 'runs' ? {runs: []} : {messages: []}; },
      progress: {program: '/fixture/slopmeister', run: async () => { progActive++; progPeak = Math.max(progPeak, progActive); pending = true;
        const output = await new Promise(resolve => { release = resolve; controller.signal.addEventListener('abort', () => resolve(null), {once: true}); });
        progActive--; return output; }},
      onError: () => errors.push('collection'),
      onSnapshot(value) {
        for (const event of value.events) seen.push(event.sourceId);
        if (value.events.some(event => event.sourceId === 'two')) {
          seen.push('during-progress:' + pending); seen.push('unknown:' + value.sessions[0].stage);
          release('{"name":"work","tool":"claude","state":"known","stage":"proof"}\n'); pending = false;
        }
        if (!phase && value.sessions.some(session => session.stage === 'proof')) phase = 'switch';
        if (phase === 'missing' && value.host.activity.unavailable > 0) { seen.push('unreadable:' + value.sessions[0].stage); phase = 'create'; }
        if (value.events.some(event => event.sourceId === 'three')) { seen.push('replacement:' + value.sessions[0].stage); controller.abort(); }
      },
      async pause() {
        if (pending && !wrote) { wrote = true; await appendFile(join(store, first + '.jsonl'), record('two')); }
        if (phase === 'switch') { phase = 'missing'; await bind(second); }
        else if (phase === 'create') { phase = 'switched'; await writeFile(join(store, second + '.jsonl'), record('three')); }
        now += 2000; await new Promise(resolve => setTimeout(resolve, 10));
        if (++scans > 100) controller.abort();
      }});
    assert.deepEqual(errors, []); assert.equal(corePeak, 1); assert.ok(botPeak <= 1); assert.equal(progPeak, 1); assert.equal(coreActive, 0); assert.equal(botActive, 0); assert.equal(progActive, 0);
    for (const value of ['one', 'two', 'during-progress:true', 'unknown:', 'unreadable:', 'three', 'replacement:']) assert.ok(seen.includes(value), JSON.stringify(seen));
    assert.equal(phase, 'switched');
    assert.ok(!(await (await import('node:fs/promises')).readFile(join(home, 'spruce.json'), 'utf8')).includes('PRIVATE_CANARY'));
  } finally { controller.abort(); await rm(home, {recursive: true}); }
});

test('pending inventory reads do not hold the scan, and failed or expired inputs cannot claim availability', async () => {
  let now = 1000, release, fail = false;
  const reader = sourceReader('spruce', {clock: () => now, query: async (_host, source) => {
    if (fail) throw Error('Runtime unavailable');
    if (source === 'terminals') await new Promise(resolve => { release = resolve; });
    return source === 'terminals' ? {terminals: []} : source === 'runs' ? {runs: []} : {messages: [
      {id: 'message', from_handle: 'term-one', to_handle: 'term-two', body: 'PRIVATE_CANARY', created_at: new Date(now).toISOString()}]};
  }});
  const pending = reader.refresh();
  assert.deepEqual((await readHost('spruce', {}, reader.inputs())).host.sources, {terminals: false, runs: false, inbox: false});
  release(); await pending; await reader.refresh(); await reader.refresh(); await reader.refresh();
  let value = await readHost('spruce', {}, reader.inputs());
  assert.deepEqual(value.host.sources, {terminals: true, runs: true, inbox: true});
  assert.equal(value.events[0].id, 'spruce:message'); assert.ok(!JSON.stringify(value).includes('PRIVATE_CANARY'));
  fail = true; now += 10001; await reader.refresh();
  value = await readHost('spruce', {}, reader.inputs()); assert.equal(value.host.sources.terminals, false);
  now += 30000; value = await readHost('spruce', {}, reader.inputs());
  assert.deepEqual(value.host.sources, {terminals: false, runs: false, inbox: false});
});

test('inventory caching removes repeated CLI work without persisting private terminal fields',async()=>{
  const calls=[],local='spruce';
  const query=async(_host,source)=>{calls.push(source);return source==='terminals'?{terminals:[{handle:'term-fixture',agentIdentity:'codex',worktreePath:'/nonexistent/fixture',connected:true,preview:'PRIVATE_CANARY',title:'PRIVATE_CANARY'}]}:source==='runs'?{runs:[]}:{messages:[]};};
  const first=await readHost(local,{}, {query});
  assert.deepEqual(calls,['terminals','runs','messages','bots']);
  assert.ok(!JSON.stringify(first.metadataCache).includes('PRIVATE_CANARY'));
  calls.length=0;await readHost(local,{}, {query,metadataCache:first.metadataCache});
  assert.deepEqual(calls,['messages']);
});

test('full Run metadata survives both concise CLI versions and older unsupported-flag responses',async()=>{
  const local='spruce',calls=[];
  const runner=async(_binary,args)=>{calls.push(args);return {stdout:JSON.stringify(calls.length===1?{ok:false,error:{code:'invalid_argument',message:'Unknown flag --full'}}:{ok:true,result:{runs:[{id:'run-fixture',coordinator_handle:'term-fixture'}]}})};};
  const result=await query(local,'runs',runner);assert.equal(result.runs[0].coordinator_handle,'term-fixture');
  assert.ok(calls[0].includes('--full'));assert.ok(!calls[1].includes('--full'));
  let terminalArgs;await query(local,'terminals',async(_binary,args)=>{terminalArgs=args;return {stdout:'{"ok":true,"result":{"terminals":[]}}'};});
  assert.ok(!terminalArgs.includes('--full'));
  await assert.rejects(query(local,'terminals',async()=>({stdout:'{"ok":true,"result":{"terminals":"invalid"}}'})),/Invalid source rows/);
});

function request(address, path, method='GET') {
  return new Promise((resolve,reject)=>{
    const req=http.request(`${address}${path}`,{method,headers:{Host:`127.0.0.1:${PORT}`}},res=>{
      let body='';res.on('data',chunk=>body+=chunk);res.on('end',()=>resolve({status:res.statusCode,headers:res.headers,body}));
    });req.on('error',reject);req.end();
  });
}

test('message projection excludes body, preview, payload and arbitrary private fields',()=>{
  const input={id:'made-up-1',type:'plan-answer',from_handle:'term-alpha',to_handle:'term-beta',
    subject:'PRIVATE-CANARY',created_at:'2026-01-01T00:00:00Z',body:'PRIVATE-CANARY',preview:'PRIVATE-CANARY',payload:{secret:'PRIVATE-CANARY'}};
  const result=projectMessage(input,'mac');
  assert.equal(result.kind,'plan answer');assert.equal(result.sender,'mac:term-alpha');
  assert.equal(result.time,'2026-01-01T00:00:00.000Z');assert.ok(!JSON.stringify(result).includes('PRIVATE-CANARY'));
  assert.equal(projectMessage({...input,type:'status',subject:'looks finished'},'mac').kind,'message');
  const reported=projectMessage({...input,type:'status',subject:'PR #42 ready for review'},'mac');
  assert.equal(reported.kind,'pull request');assert.match(reported.provenance,/inferred/);
  assert.equal(projectMessage({...input,type:'question'},'mac').kind,'request');
});
test('malformed source fields do not create guessed event times or inject structured fields',()=>{
  const result=projectMessage({id:4,type:{bad:1},subject:'a\n'.repeat(500),created_at:'not a date'},'mac');
  assert.equal(result.time,null);assert.equal(result.subject,'Agent message');assert.equal(result.rawType,'');
  for(const type of ['toString','constructor','__proto__','hasOwnProperty']){
    assert.equal(projectMessage({type},'mac').kind,'message');
    const reported=projectMessage({type,subject:'PR #42 ready for review'},'mac');
    assert.equal(reported.kind,'pull request');assert.match(reported.provenance,/inferred/);
  }
});
test('unreadable and remote metadata remains unknown, without consulting transcripts',async()=>{
  assert.equal((await metadata('/nonexistent/synthetic-session')).model,'unknown');
  assert.equal((await metadata('/home/demo/remote-session')).role,'unknown');
  await assert.rejects(readMetadata('../untrusted',[]),/Invalid metadata request/);
});
test('only the three permitted Orca reads can reach the subprocess boundary',async()=>{
  for(const [host,source] of [['mac','send'],['../untrusted','terminals']])await assert.rejects(query(host,source),/Unsupported read/,host);
});
test('DNS rebinding and cross-origin fetches are refused; top-level navigation works',()=>{
  const request={url:'/',headers:{host:`127.0.0.1:${PORT}`}};
  assert.ok(allowed(request));
  assert.ok(!allowed({...request,headers:{host:'attacker.example'}}));
  assert.ok(!allowed({...request,headers:{...request.headers,origin:'http://attacker.example'}}));
  const cross={...request,headers:{...request.headers,'sec-fetch-site':'same-site'}};
  assert.ok(!allowed(cross));
  assert.ok(allowed({...cross,headers:{...cross.headers,'sec-fetch-mode':'navigate','sec-fetch-dest':'document'}}));
  assert.ok(!allowed({...cross,url:'/api/state',headers:{...cross.headers,'sec-fetch-mode':'navigate','sec-fetch-dest':'document'}}));
});
test('HTTP serves only declared assets and cached projection, never filesystem or action routes',async()=>{
  const server=createServer(()=>({sessions:[],events:[],hosts:[]}));
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  const address=`http://127.0.0.1:${server.address().port}`;
  try{
    assert.equal((await request(address,'/source.mjs')).status,404);
    assert.equal((await request(address,'/../AGENTS.md')).status,404);
    assert.equal((await request(address,'/api/state','POST')).status,405);
    const response=await request(address,'/api/state');
    assert.equal(response.status,200);assert.equal(response.headers['cache-control'],'no-store');
    assert.equal(response.headers['access-control-allow-origin'],undefined);
    assert.deepEqual(JSON.parse(response.body).sessions,[]);
  }finally{server.closeAllConnections();await new Promise(resolve=>server.close(resolve));}
});

test('after a pause the collector still sends the backlog, under a new epoch with a gap mark, and carries the progress summary', async () => {
  const home = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-collect-'))), session = '11111111-2222-3333-4444-555555555555';
  const workspace = join(home, 'work'), launch = join(home, '.local/state/slopmeister/launch'), file = join(home, '.claude/projects/fixture', session + '.jsonl');
  const call = id => JSON.stringify({type: 'assistant', timestamp: new Date().toISOString(), message: {content: [{type: 'tool_use', id, name: 'Bash', input: {command: 'PRIVATE_CANARY'}}]}}) + '\n';
  const query = async (host, source) => source === 'terminals' ? {terminals: [{handle: 'term-fixture', worktreePath: workspace, agentIdentity: 'claude', connected: true}]} : source === 'runs' ? {runs: []} : {messages: []};
  const options = {query, home, vault: join(home, 'vault'), progress: {program: '/fixture/slopmeister', run: async () => '{"name":"work","tool":"claude","state":"known","stage":"proof","plot":"PRIVATE_CANARY"}\n'}};
  const sent = result => result.snapshot.events.map(event => event.sourceId);
  try {
    await mkdir(workspace); await mkdir(launch, {recursive: true}); await mkdir(join(home, '.claude/projects/fixture'), {recursive: true});
    await writeFile(join(launch, createHash('sha256').update(workspace).digest('hex') + '.json'), JSON.stringify({state: 'confirmed', workspace, session_id: session, tool: 'claude'}), {mode: 0o600});
    await writeFile(file, call('one'));
    const first = await collectOnce('spruce', {}, options);
    assert.deepEqual(sent(first), ['one']); assert.deepEqual(first.snapshot.host.progress, {status: 'read', sessions: 1});
    assert.equal(first.cursor.progress.rows[0].stage, 'proof');
    await appendFile(file, call('two'));
    const old = structuredClone(first.cursor); old.at -= 30000; old.cursors[session].at -= 30000;
    const paused = await collectOnce('spruce', old, options);
    assert.deepEqual(sent(paused), ['two']); assert.equal(paused.snapshot.host.gap, true);
    assert.notEqual(paused.snapshot.epoch, first.snapshot.epoch); assert.equal(paused.snapshot.sequence, 0);
    await appendFile(file, call('three'));
    const next = await collectOnce('spruce', paused.cursor, options);
    assert.deepEqual(sent(next), ['three']); assert.equal(next.snapshot.host.gap, false);
    assert.equal(next.snapshot.epoch, paused.snapshot.epoch); assert.equal(next.snapshot.sequence, 1);
    assert.ok(!JSON.stringify([first.snapshot, paused.snapshot, next.snapshot]).includes('PRIVATE_CANARY'));
    await appendFile(file, call('four'));
    const controller = new AbortController(), restarted = [];
    await runCollector('spruce', next.cursor, {...options, directory: home, signal: controller.signal,
      onSnapshot(value) {
        restarted.push(value);
        if (value.events.some(event => event.sourceId === 'four')) controller.abort();
      },
      pause: async () => { await new Promise(resolve => setTimeout(resolve, 10)); }
    });
    assert.notEqual(restarted[0].epoch, next.snapshot.epoch);
    assert.deepEqual(restarted.flatMap(value => value.events.filter(event => event.kind === 'command').map(event => event.sourceId)), ['four']);
  } finally { await rm(home, {recursive: true}); }
});

test('a message from another machine or with a malformed id leaves the rest of the snapshot intact', async () => {
  const home = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-remote-'))), remote = 'term_fixture on M4 MacBook Pro';
  const message = (id, from, to) => ({id, type: 'status', from_handle: from, to_handle: to, created_at: '2026-11-15T10:08:00Z'});
  const query = async (_host, source) => source === 'terminals' ? {terminals: []} : source === 'runs' ? {runs: []}
    : {messages: [message('msg_in', remote, 'term-local'), message('msg_out', 'term-local', remote), message('bad id', 'term-local', 'term-local')]};
  const options = {query, home, vault: join(home, 'vault'), progress: {program: '/fixture/slopmeister', run: async () => ''}};
  const check = snapshot => {
    assert.equal(snapshot.host.sources.inbox, true); assert.equal(snapshot.host.activity.dropped, 1);
    assert.deepEqual(snapshot.events.map(event => [event.id, event.sender, event.receiver]),
      [['spruce:msg_in', 'spruce:remote', 'spruce:term-local'], ['spruce:msg_out', 'spruce:term-local', 'spruce:remote']]);
  };
  try {
    const controller = new AbortController(), errors = []; let published, scans = 0;
    await runCollector('spruce', {}, {...options, directory: home, signal: controller.signal, onError: () => errors.push('collection'),
      onSnapshot(value) { if (value.events.length) { published = value; controller.abort(); } },
      pause: async () => { await new Promise(resolve => setTimeout(resolve, 10)); if (++scans > 100) controller.abort(); }});
    assert.deepEqual(errors, []); check(published); check(JSON.parse(await readFile(join(home, 'spruce.json'), 'utf8')));
    check((await collectOnce('spruce', {}, options)).snapshot);
  } finally { await rm(home, {recursive: true}); }
});
test('local bots keep their Orca links only when the list supplies a valid id', () => {
  const rows = botRows({bots: [{name: 'Arlo', id: 'bot-1'}, {name: 'Kim'}, {name: 'Emery', id: 'a/b'}, {name: 'Fern', id: 'bot-2', server: 'spruce'}]});
  const sessions = botSessions(rows, 'mac', 1);
  assert.deepEqual(sessions.map(s => [s.name, s.botId]), [['Arlo', 'bot-1'], ['Kim', undefined], ['Emery', undefined]]);
});

test('local Orca bots join the snapshot after the terminal checks, under Bobbin, and a failed bot read changes nothing else', async () => {
  const home = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-bots-'))), terminal = n => ({handle: 'term-' + n, worktreePath: join(home, 'w' + n), agentIdentity: 'claude', connected: true});
  // the bot read takes no limit; Orca refuses one
  assert.deepEqual(commandFor('spruce', 'bots', 'linux')[1], ['bot', 'list', '--json']);
  const bots = [{name: 'Bobbin', agent: 'claude', paused: false, linked: true, specialty: 'PRIVATE_CANARY'}, {name: 'Emery', agent: 'codex', paused: true},
    {name: 'Remote', agent: 'claude', server: 'paired-host'}, {name: 'bad name', agent: 'claude'}];
  let list = {bots}, terminals = [terminal(1)];
  const query = async (_host, source) => source === 'terminals' ? {terminals} : source === 'runs' ? {runs: []} : source === 'messages' ? {messages: []} : list;
  // no inventory cache, so each collection reads the bots again
  const options = {query, home, vault: join(home, 'vault'), metadataCache: null, progress: {program: '/fixture/slopmeister', run: async () => ''}};
  try {
    const first = await collectOnce('spruce', {}, options), shown = first.snapshot.sessions.filter(s => s.plot === 'bots');
    assert.deepEqual(shown.map(s => [s.id, s.name, s.tool, s.role, s.status, s.manager, s.managerHost]),
      [['spruce:bot:Bobbin', 'Bobbin', 'Claude Code', 'dispatcher', 'connected', '', ''], ['spruce:bot:Emery', 'Emery', 'Codex', 'bot', 'disconnected', 'Bobbin', 'spruce']]);
    assert.ok(!JSON.stringify(first.snapshot).includes('PRIVATE_CANARY'));
    assert.deepEqual(first.snapshot.events.filter(e => e.kind.startsWith('session ')).map(e => e.sender), []);
    // a failed bot read: no session end, no unavailable source, and the next read brings no session start
    list = Promise.reject(Error('bot list failed')); list.catch(() => {});
    const second = await collectOnce('spruce', first.cursor, options);
    assert.equal(second.snapshot.sessions.some(s => s.plot === 'bots'), false); assert.equal(second.snapshot.events.some(e => e.kind.startsWith('session ')), false);
    assert.deepEqual(second.snapshot.host.sources, first.snapshot.host.sources);
    list = {bots}; const third = await collectOnce('spruce', second.cursor, options);
    assert.equal(third.snapshot.events.some(e => e.kind.startsWith('session ')), false);
    // a full terminal inventory keeps every terminal; the cut bots mark the snapshot truncated
    terminals = Array.from({length: 200}, (_, n) => terminal(n));
    const full = await collectOnce('spruce', {}, options);
    assert.equal(full.snapshot.sessions.length, 200); assert.equal(full.snapshot.sessions.some(s => s.plot === 'bots'), false); assert.equal(full.snapshot.host.truncated, true);
  } finally { await rm(home, {recursive: true}); }
});

