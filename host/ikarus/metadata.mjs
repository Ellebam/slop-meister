import {open,lstat,realpath} from 'node:fs/promises';
import {constants} from 'node:fs';
import {homedir} from 'node:os';
import {resolve,join,basename} from 'node:path';
import {createHash} from 'node:crypto';
import {isHost, localHost} from './snapshot.mjs';

const clean=value=>typeof value==='string'?value.replace(/[\u0000-\u001f\u007f]/g,' ').slice(0,200):'';
export const PLOT=/^[a-z0-9][a-z0-9-]{0,63}$/;
// The launcher saves the manager of a bot-launched worker as a route. Only a route with a valid host name names a manager; any other stays unknown.
const ROUTE=/^(?:([a-z0-9][a-z0-9-]*):)?bot:([A-Za-z][A-Za-z0-9_-]{0,63})$/;
export function managerOf(route,local=localHost()){
  const match=typeof route==='string'?route.match(ROUTE):null,host=match&&(match[1]??local);
  return isHost(host)?{manager:match[2],managerHost:host}:{};
}
const empty=()=>({repositories:[],plot:'unknown',mode:'unknown',role:'unknown',model:'unknown',tool:'unknown',metadata:'Delivered metadata unavailable'});
async function smallFile(path,budget){
  let file;
  try{const actual=await realpath(path);if(actual!==resolve(path)||!actual.startsWith(homedir()+'/'))return '';
    file=await open(path,constants.O_RDONLY|constants.O_NOFOLLOW|constants.O_NONBLOCK);
    const info=await file.stat(),limit=Math.min(256*1024,budget.remaining);
    if(!info.isFile()||info.size>limit)return '';
    const buffer=Buffer.alloc(limit+1),{bytesRead}=await file.read(buffer,0,buffer.length,0);
    budget.remaining=Math.max(0,budget.remaining-bytesRead);
    return bytesRead<=limit?buffer.subarray(0,bytesRead).toString('utf8'):'';
  }catch{return '';}finally{await file?.close();}
}
async function jsonFile(path,budget){
  try{const value=JSON.parse(await smallFile(path,budget));return value&&typeof value==='object'&&!Array.isArray(value)?value:{};}catch{return {};}
}
export async function metadata(path,budget={remaining:1024*1024}){
  if(typeof path!=='string'||path.length>4096||!path.startsWith(`${homedir()}/`))return empty();
  const workspace=await realpath(path).catch(()=>'');if(!workspace.startsWith(`${homedir()}/`))return empty();
  const key=createHash('sha256').update(workspace).digest('hex');
  const identity=await jsonFile(join(homedir(),'.local/state/slopmeister/launch',`${key}.json`),budget);
  const git=await smallFile(join(workspace,'.git'),budget),gitdir=git.match(/^gitdir: (.+)\s*$/)?.[1];
  const gitpath=gitdir?resolve(workspace,gitdir):'';
  // A directory session has no Git metadata; its launcher state sits in the workspace. Like Slopmeister, accept a state only when it names this workspace.
  const own=git?{}:await jsonFile(join(workspace,'.slopmeister-config/state.json'),budget);
  const saved=gitpath.startsWith(`${homedir()}/`)?await jsonFile(join(gitpath,'slopmeister-config/state.json'),budget):own.directory===true?own:{};
  const state=saved.worktree===workspace?saved:{};
  const parts=[];for(const name of ['AGENTS.override.md','CLAUDE.local.md','AGENTS.md'])parts.push(await smallFile(join(workspace,name),budget));
  const delivered=parts.join('\n');
  const config=await smallFile(join(workspace,'.codex/config.toml'),budget),claude=await jsonFile(join(workspace,'.claude/settings.json'),budget);
  const confirmed=identity.workspace===workspace&&identity.state==='confirmed';
  const projectRoot=gitpath.includes('/.git/worktrees/')?gitpath.split('/.git/worktrees/')[0]:
    (await lstat(join(workspace,'.git')).catch(()=>null))?.isDirectory()?workspace:'';
  const projectKey=root=>createHash('sha256').update(root).digest('hex').slice(0,20);
  // Companion repositories follow the primary row. A row still being prepared is not part of the session yet.
  const repositories=(git&&Array.isArray(state.repositories)?state.repositories.slice(1,21):[])
    .filter(row=>row?.status==='ready'&&typeof row.repository==='string'&&row.repository.startsWith('/'))
    .map(row=>resolve(row.repository)).filter(path=>path.startsWith(`${homedir()}/`))
    .map(path=>({name:clean(basename(path)),key:projectKey(path)}));
  return {...empty(),...managerOf(state.manager_run),repositories,project:projectRoot?clean(basename(projectRoot)):'',
    projectKey:projectRoot?projectKey(projectRoot):'',plot:typeof state.plot==='string'&&PLOT.test(state.plot)?state.plot:'unknown',
    mode:delivered.match(/^Mode:\s*(spine|freeform)\s*$/im)?.[1].toLowerCase()||'unknown',
    role:delivered.match(/^(?:Session role|Role):\s*(manager|worker)\s*$/im)?.[1].toLowerCase()||
      (/^This session is a manager\./m.test(delivered)?'manager':confirmed&&delivered?'worker':'unknown'),
    model:confirmed?clean(identity.tool==='claude'?claude.model:identity.tool==='codex'?config.match(/^model\s*=\s*"([^"\n]+)"/m)?.[1]:'')||'unknown':'unknown',
    tool:confirmed?(identity.tool==='claude'?'Claude Code':identity.tool==='codex'?'Codex':identity.tool==='agy'?'Antigravity':'unknown'):'unknown',
    metadata:confirmed?'Delivered session files and confirmed launcher identity; model is configured, not runtime-observed':'Delivered files only; launcher identity unconfirmed'};
}

const META_TTL = 30000;
const stampOf = async file => { const info = await lstat(file).catch(() => null); return info ? `${info.isSymbolicLink() ? 'L' : info.isFile() ? 'F' : 'O'}:${info.ino}:${info.mtimeMs}:${info.size}` : ''; };
export async function readMetadata(host,paths,budget={remaining:8*1024*1024},cache=null,now=Date.now()){
  if(!isHost(host)||!Array.isArray(paths)||paths.length>200)throw Error('Invalid metadata request');
  if(!paths.length)return {items:[],status:'No agent terminals in this sample'};
  if(host===localHost()){
    const items=[];
    for(const path of paths){
      const cached=cache&&typeof path==='string'?cache.get(path):null;
      if(cached&&now>=cached.at&&now-cached.at<META_TTL){
        const sig=await Promise.all(cached.watch.map(stampOf));
        if(sig.join('|')===cached.sig){items.push({...cached.value,repositories:[...cached.value.repositories]});continue;}
      }
      const value=await metadata(path,budget);
      if(cache&&typeof path==='string'){
        const workspace=await realpath(path).catch(()=>'');
        if(workspace.startsWith(`${homedir()}/`)){
          const key=createHash('sha256').update(workspace).digest('hex');
          const watch=[join(homedir(),'.local/state/slopmeister/launch',`${key}.json`),join(workspace,'.git'),join(workspace,'.slopmeister-config/state.json'),join(workspace,'AGENTS.md')];
          const sig=(await Promise.all(watch.map(stampOf))).join('|');
          if(cache.size>=200)cache.delete(cache.keys().next().value);
          cache.set(path,{at:now,watch,sig,value});
        }
      }
      items.push(value);
    }
    return {items,status:budget.remaining?'Local delivered files':'Local metadata byte cap reached'};
  }
  return {items:paths.map(empty),status:'Remote delivered files unavailable; host-local collection only'};
}
