import test from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import {configuration,allowed,createServer,assets} from './server.mjs';
import {commandFor} from './source.mjs';
import {mkdtemp,writeFile,symlink,rm,realpath,readdir,readFile} from 'node:fs/promises';
import {execFile} from 'node:child_process';
import {promisify} from 'node:util';
import {join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {tmpdir} from 'node:os';
// Every install names its host. These tests run as the viewer host.
process.env.IKARUS_HOST = 'spruce';

const config=configuration({IKARUS_ORIGIN:'https://example.test:8444'});
const headers={host:'example.test:8444'};

test('the service starts when invoked through the current-release symlink',async()=>{
  const scratch=await realpath(await mkdtemp(join(tmpdir(),'.ikarus-entry-')));
  try{
    const preload=join(scratch,'preload.mjs'),entry=join(scratch,'entry.mjs');
    await writeFile(preload,'import http from "node:http"; http.createServer=()=>({listen(){console.log("ENTRY_REACHED_LISTEN");}});');
    await symlink(fileURLToPath(new URL('./server.mjs',import.meta.url)),entry);
    const {stdout}=await promisify(execFile)(process.execPath,['--import',preload,entry],{timeout:5000,env:{IKARUS_HOST:'spruce'}});
    assert.match(stdout,/ENTRY_REACHED_LISTEN/);
  }finally{await rm(scratch,{recursive:true});}
});

test('each collector reads only local Orca and never uses a control-capable remote pairing',()=>{
  assert.deepEqual(commandFor('spruce','terminals','linux'),['/usr/bin/orca-ide',['terminal','list','--json']]);
  assert.throws(()=>commandFor('mac','messages','linux'),/Unsupported remote read/);
  assert.deepEqual(commandFor('spruce','runs','linux'),['/usr/bin/orca-ide',['orchestration','run-list','--json','--limit','100']]);
  assert.equal(commandFor('spruce','runs','darwin')[0],'/Applications/Orca.app/Contents/Resources/bin/orca');
  assert.throws(()=>commandFor('spruce','send','linux'),/Unsupported read/);
});
test('hosting needs HTTPS but no application account setting',()=>{
  assert.equal(configuration({IKARUS_ORIGIN:'https://example.test'}).host,'example.test');
  assert.throws(()=>configuration({IKARUS_ORIGIN:'http://example.test'}),/HTTPS/);
  assert.throws(()=>configuration({IKARUS_ORIGIN:'https://user:pass@example.test'}),/Invalid origin/);
  const customPort=configuration({IKARUS_PORT:'18790'});
  assert.equal(customPort.origin,'http://127.0.0.1:18790');
  assert.ok(allowed({url:'/api/state',headers:{host:'127.0.0.1:18790'}},customPort));
  assert.ok(!allowed({url:'/api/state',headers:{host:'127.0.0.1:8790'}},customPort));
  assert.throws(()=>configuration({IKARUS_PORT:'0'}),/Invalid port/);
});
test('hosting accepts the service origin beside the old address',()=>{
  const both=configuration({IKARUS_ORIGIN:'https://example.test:8444',IKARUS_SERVICE_ORIGIN:'https://ikarus.example.test'});
  for(const host of ['example.test:8444','ikarus.example.test'])assert.ok(allowed({url:'/api/state',headers:{host}},both),host);
  assert.ok(allowed({url:'/api/state',headers:{host:'ikarus.example.test',origin:'https://ikarus.example.test'}},both));
  assert.ok(!allowed({url:'/api/state',headers:{host:'other.example.test'}},both));
  assert.ok(!allowed({url:'/api/state',headers:{host:'ikarus.example.test',origin:'https://attacker.test'}},both));
  assert.ok(!allowed({url:'/api/state',headers:{host:'ikarus.example.test'}},config));
  assert.throws(()=>configuration({IKARUS_ORIGIN:'https://example.test',IKARUS_SERVICE_ORIGIN:'http://ikarus.example.test'}),/HTTPS/);
  assert.throws(()=>configuration({IKARUS_ORIGIN:'https://example.test',IKARUS_SERVICE_ORIGIN:'https://ikarus.example.test/x'}),/Invalid origin/);
});
test('hosting permits tagged devices while retaining host and browser-origin checks',()=>{
  const req={url:'/api/state',headers};assert.ok(allowed(req,config));
  assert.ok(allowed({...req,headers:{...headers,'tailscale-user-login':'visitor@example.test'}},config));
  assert.ok(allowed({...req,headers:{host:'127.0.0.1:8790'}},config));
  assert.ok(!allowed({...req,headers:{host:'attacker.test'}},config));
  assert.ok(!allowed({...req,headers:{...headers,'tailscale-funnel-request':'?1'}},config));
  assert.ok(!allowed({...req,headers:{...headers,origin:'https://attacker.test'}},config));
  assert.ok(!allowed({...req,headers:{...headers,'sec-fetch-site':'cross-site'}},config));
});
function request(address,path,extraHeaders={},method='GET') {
  return new Promise((resolve,reject)=>{
    const req=http.request(address+path,{method,headers:{...headers,...extraHeaders}},res=>{
      let body='';res.on('data',chunk=>body+=chunk);res.on('end',()=>resolve({status:res.statusCode,headers:res.headers,body}));
    });req.on('error',reject);req.end();
  });
}
test('subpath assets and JSON work without identity but reject cross-origin reads',async()=>{
  const server=createServer(()=>({sessions:[{name:'synthetic-agent'}],events:[],hosts:[]}),config);
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));const address=`http://127.0.0.1:${server.address().port}`;
  try {
    // Ikarus lives at the root of its own HTTPS port, so no path prefix is served
    for(const path of ['/ikarus','/ikarus/','/ikarus/api/state'])assert.equal((await request(address,path)).status,404,path);
    const html=await request(address,'/');assert.equal(html.status,200);assert.match(html.body,/src="\.\/app.mjs"/);
    for(const path of ['app.mjs','style.css','world.mjs','api/state'])assert.equal((await request(address,`/${path}`)).status,200);
    assert.match((await request(address,'/api/state')).body,/synthetic-agent/);
    assert.equal((await request(address,'/api/state',{'tailscale-user-login':'visitor@example.test'})).status,200);
    const denied=await request(address,'/api/state',{origin:'https://attacker.test'});assert.equal(denied.status,403);assert.doesNotMatch(denied.body,/synthetic-agent/);
    assert.equal((await request(address,'/source.mjs')).status,404);
  }finally{server.closeAllConnections();await new Promise(resolve=>server.close(resolve));}
});
test('the page may connect to the decision board only where the setting names it, and the server stays read-only',async()=>{
  const hosted={IKARUS_ORIGIN:'https://example.test:8444'},named=configuration({...hosted,IKARUS_BOARD_ORIGIN:'https://board.example.test:8443'});
  assert.equal(named.board,'https://board.example.test:8443');assert.equal(config.board,'');
  assert.throws(()=>configuration({...hosted,IKARUS_BOARD_ORIGIN:'http://board.example.test'}),/HTTPS/);
  // the value goes into a header, so only a bare origin passes
  for(const value of ["https://board.example.test; script-src *",'https://board.example.test/x','https://user:pass@board.example.test'])assert.throws(()=>configuration({...hosted,IKARUS_BOARD_ORIGIN:value}),/Invalid/,value);
  for(const [settings,connect,body] of [[named,"connect-src 'self' https://board.example.test:8443;",'{"board":"https://board.example.test:8443","colours":{},"oversees":{}}'],[config,"connect-src 'self';",'{"board":null,"colours":{},"oversees":{}}'],[configuration({...hosted,IKARUS_PLANETS:'{"garden":"Ikarus"}'}),"connect-src 'self';",'{"board":null,"colours":{},"oversees":{},"planets":{"garden":"Ikarus"}}']]){
    const server=createServer(()=>({sessions:[],events:[],hosts:[]}),settings);
    await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));const address=`http://127.0.0.1:${server.address().port}`;
    try {
      const reply=await request(address,'/api/config');
      assert.equal(reply.status,200);assert.equal(reply.body,body);assert.ok(reply.headers['content-security-policy'].includes(connect),connect);
      for(const path of ['decisions.mjs','decisions-api.mjs','decisions.css'])assert.equal((await request(address,`/${path}`)).status,200,path);
      assert.equal((await request(address,'/decisions-board.fixture.mjs')).status,404);
      for(const path of ['/api/config','/api/answer/7','/'])assert.equal((await request(address,path,{},'POST')).status,405,path);
    }finally{server.closeAllConnections();await new Promise(resolve=>server.close(resolve));}
  }
});

test('served Ikarus frontend assets stay in exact byte parity with assets/web/ikarus', async () => {
  const hostDir = fileURLToPath(new URL('./', import.meta.url));
  const embeddedDir = fileURLToPath(new URL('../../assets/web/ikarus/', import.meta.url));
  const served = [...new Set([...assets.values()].map(([name]) => name))].sort();
  const entries = await readdir(embeddedDir, {withFileTypes: true});
  for (const entry of entries) assert.ok(entry.isFile(), `expected regular file in assets/web/ikarus: ${entry.name}`);
  const embedded = entries.map(entry => entry.name).sort();
  assert.deepEqual(embedded, served, 'assets/web/ikarus file list drifted from host/ikarus/server.mjs assets');
  for (const name of served) {
    const [hostBytes, embeddedBytes] = await Promise.all([readFile(join(hostDir, name)), readFile(join(embeddedDir, name))]);
    assert.ok(hostBytes.equals(embeddedBytes), `frontend asset drifted between host/ikarus/${name} and assets/web/ikarus/${name}`);
  }
});
