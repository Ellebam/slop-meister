import test from 'node:test';
import assert from 'node:assert/strict';
import {mkdtemp,mkdir,writeFile,symlink,unlink,rm,realpath} from 'node:fs/promises';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {metadata,readMetadata,managerOf} from './metadata.mjs';
import {contextObjects} from './collect.mjs';
// Every install names its host. These tests run as the viewer host.
process.env.IKARUS_HOST = 'spruce';

test('delivered manager metadata is projected without unrelated instruction or secret text',async()=>{
  const home=await realpath(await mkdtemp(join(tmpdir(),'.ikarus-metadata-'))),root=join(home,'workspace');
  const saved=process.env.HOME;process.env.HOME=home;
  try{
    await mkdir(join(root,'.git-meta/slopmeister-config'),{recursive:true});
    await writeFile(join(root,'.git'),'gitdir: .git-meta\n');
    await writeFile(join(root,'.git-meta/slopmeister-config/state.json'),JSON.stringify({plot:'garden',worktree:root,private:'PRIVATE_CANARY'}));
    await writeFile(join(root,'AGENTS.md'),'Mode: spine\nThis session is a manager.\nPRIVATE_CANARY\n');
    const value=await metadata(root);assert.equal(value.role,'manager');assert.equal(value.mode,'spine');assert.equal(value.plot,'garden');
    assert.equal(value.model,'unknown');assert.ok(!JSON.stringify(value).includes('PRIVATE_CANARY'));
    await unlink(join(root,'AGENTS.md'));await writeFile(join(root,'private.txt'),'This session is a manager.\nPRIVATE_CANARY');
    await symlink(join(root,'private.txt'),join(root,'AGENTS.md'));assert.equal((await metadata(root)).role,'unknown');
  }finally{process.env.HOME=saved;await rm(home,{recursive:true});}
});
test('an empty metadata request performs no remote read',async()=>{
  assert.deepEqual(await readMetadata('spruce',[]),{items:[],status:'No agent terminals in this sample'});
});
test('null delivered metadata stays unknown without rejecting the host sample',async()=>{
  const home=await realpath(await mkdtemp(join(tmpdir(),'.ikarus-metadata-'))),root=join(home,'workspace');
  const saved=process.env.HOME;process.env.HOME=home;
  try{
    await mkdir(join(root,'.git-meta/slopmeister-config'),{recursive:true});
    await writeFile(join(root,'.git'),'gitdir: .git-meta\n');
    await writeFile(join(root,'.git-meta/slopmeister-config/state.json'),'null');
    const result=await readMetadata('spruce',[root]);
    assert.equal(result.items.length,1);assert.equal(result.items[0].plot,'unknown');
  }finally{process.env.HOME=saved;await rm(home,{recursive:true});}
});
test('a directory session reads its own plot and nothing else',async()=>{
  const home=await realpath(await mkdtemp(join(tmpdir(),'.ikarus-metadata-'))),root=join(home,'session');
  const saved=process.env.HOME;process.env.HOME=home;
  const state=value=>writeFile(join(root,'.slopmeister-config/state.json'),JSON.stringify(value));
  try{
    await mkdir(join(root,'.slopmeister-config'),{recursive:true});
    await state({directory:true,plot:'garden',worktree:root});
    const value=await metadata(root);assert.equal(value.plot,'garden');assert.equal(value.projectKey,'');
    await state({directory:true,plot:'garden',worktree:join(home,'other')});assert.equal((await metadata(root)).plot,'unknown');
    await state({directory:true,plot:'garden',worktree:root,repositories:[{repository:root,status:'ready'},{repository:join(home,'dev/shed'),status:'ready'}]});
    assert.deepEqual((await metadata(root)).repositories,[]);
    await state({directory:true,plot:'/Users/PRIVATE_CANARY/notes',worktree:root});
    assert.ok(!JSON.stringify(await metadata(root)).includes('PRIVATE_CANARY'));
  }finally{process.env.HOME=saved;await rm(home,{recursive:true});}
});
test('a session with companion repositories lists the ready ones as repository items of its own',async()=>{
  const home=await realpath(await mkdtemp(join(tmpdir(),'.ikarus-metadata-'))),root=join(home,'workspace');
  const saved=process.env.HOME;process.env.HOME=home;
  const row=(name,status='ready')=>({worktree:join(root,'.slopmeister-repos',name),repository:join(home,'dev',name),status});
  try{
    await mkdir(join(root,'.git-meta/slopmeister-config'),{recursive:true});
    await writeFile(join(root,'.git'),'gitdir: .git-meta\n');
    const saved=worktree=>writeFile(join(root,'.git-meta/slopmeister-config/state.json'),JSON.stringify({plot:'garden',worktree,
      repositories:[{worktree:root,repository:root,status:'ready'},row('shed'),row('pond','pending'),{...row('far'),repository:'/data/far'},
        {...row('up'),repository:`${home}/../up`}]}));
    await saved(root);
    const value=await metadata(root);assert.deepEqual(value.repositories.map(item=>item.name),['shed']);
    const contexts=contextObjects([{...value,id:'mac:one',name:'one'}],[],'mac');
    assert.deepEqual(contexts.filter(item=>item.kind==='project').map(item=>[item.name,item.agents]),[['shed',['mac:one']]]);
    // A .git file may point at another worktree's metadata; its plot and repositories are not this session's.
    await saved(join(home,'other'));const foreign=await metadata(root);assert.equal(foreign.plot,'unknown');assert.deepEqual(foreign.repositories,[]);
  }finally{process.env.HOME=saved;await rm(home,{recursive:true});}
});
test('a bot route in the launch state names the manager only under a valid host name',async()=>{
  assert.deepEqual(managerOf('mac:bot:Emery','spruce'),{manager:'Emery',managerHost:'mac'});
  assert.deepEqual(managerOf('bot:KELP','spruce'),{manager:'KELP',managerHost:'spruce'});
  assert.deepEqual(managerOf('mac-studio:bot:Arlo','spruce'),{manager:'Arlo',managerHost:'mac-studio'});
  assert.deepEqual(managerOf('studio:bot:Emery','spruce'),{manager:'Emery',managerHost:'studio'});
  // a host that breaks the name rule, a reserved file name, a Run route, an injected name and no route give no manager
  for(const route of ['Studio:bot:Emery','cursor:bot:Emery','run_abc','mac:bot:Em ery','mac:bot:Emery\n',null])assert.deepEqual(managerOf(route,'mac'),{},String(route));
  const home=await realpath(await mkdtemp(join(tmpdir(),'.ikarus-metadata-'))),root=join(home,'workspace');
  const saved=process.env.HOME;process.env.HOME=home;
  try{
    await mkdir(join(root,'.git-meta/slopmeister-config'),{recursive:true});
    await writeFile(join(root,'.git'),'gitdir: .git-meta\n');
    await writeFile(join(root,'.git-meta/slopmeister-config/state.json'),JSON.stringify({plot:'garden',worktree:root,manager_run:'mac:bot:Emery'}));
    const value=await metadata(root);assert.equal(value.manager,'Emery');assert.equal(value.managerHost,'mac');
    // a state that names another worktree is not this session's
    await writeFile(join(root,'.git-meta/slopmeister-config/state.json'),JSON.stringify({worktree:join(home,'other'),manager_run:'mac:bot:Emery'}));
    assert.equal((await metadata(root)).manager,undefined);
    const {createHash}=await import('node:crypto'),key=createHash('sha256').update(root).digest('hex');
    await mkdir(join(home,'.local/state/slopmeister/launch'),{recursive:true});
    await writeFile(join(home,'.local/state/slopmeister/launch',`${key}.json`),JSON.stringify({state:'confirmed',workspace:root,tool:'agy',session_id:'11111111-2222-3333-4444-555555555555'}));
    assert.equal((await metadata(root)).tool,'Antigravity');
  }finally{process.env.HOME=saved;await rm(home,{recursive:true});}
});
