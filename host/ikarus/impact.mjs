import {execFile} from 'node:child_process';
import {promisify} from 'node:util';
import {mkdtemp, mkdir, writeFile} from 'node:fs/promises';
import {performance} from 'node:perf_hooks';
import {join} from 'node:path';

// The collector reads only this host and names it by IKARUS_HOST. A measurement without one names the host local.
process.env.IKARUS_HOST ||= 'local';
const execute=promisify(execFile);
await mkdir('tmp/ikarus',{recursive:true});
const output=await mkdtemp('tmp/ikarus/impact-');
const workload=`const {performance}=require('node:perf_hooks'),{createHash}=require('node:crypto');
const begin=performance.now();for(let i=0;i<50000;i++)createHash('sha256').update('synthetic-task-command').digest();
console.log(JSON.stringify({computeMs:performance.now()-begin,cpu:process.cpuUsage(),maxRssKiB:process.resourceUsage().maxRSS}));`;
const continuous = `
import {runCollector} from ${JSON.stringify(new URL('./collect.mjs',import.meta.url).href)};
import {readFile, mkdir} from 'node:fs/promises';
await mkdir(process.env.IKARUS_PUBLISH_DIR, {recursive:true, mode:0o700});
const controller = new AbortController(), started = Date.now();
let peakRssKiB = 0, peakTasks = 0, publications = 0, failures = 0, sampling = false;
async function sample() {
  if (sampling) return; sampling = true;
  let rss = 0, tasks = 0; const pending = [process.pid], seen = new Set();
  try { while (pending.length && seen.size < 64) {
    const pid = pending.pop(); if (seen.has(pid)) continue; seen.add(pid);
    try {
      const text = await readFile('/proc/' + pid + '/status', 'utf8');
      rss += Number(text.match(/^VmRSS:\\s+(\\d+)/m)?.[1] ?? 0);
      tasks += Number(text.match(/^Threads:\\s+(\\d+)/m)?.[1] ?? 0);
      const children = await readFile('/proc/' + pid + '/task/' + pid + '/children', 'utf8');
      pending.push(...children.trim().split(/\\s+/).filter(Boolean).map(Number));
    } catch { /* An owned short-lived child can exit between these reads. */ }
  }
  peakRssKiB = Math.max(peakRssKiB, rss); peakTasks = Math.max(peakTasks, tasks);
  } finally { sampling = false; }
}
const samplingTimer = setInterval(sample, 100), stopTimer = setTimeout(() => controller.abort(), 6000);
try { await runCollector(process.env.IKARUS_HOST, {}, {directory: process.env.IKARUS_PUBLISH_DIR, signal: controller.signal,
  onSnapshot: () => publications++, onError: () => failures++});
} finally { clearInterval(samplingTimer); clearTimeout(stopTimer); }
await sample();
if (publications < 2 || failures) throw Error('Continuous collection did not publish cleanly');
console.log(JSON.stringify({durationMs: Date.now() - started, publications, failures, peakRssKiB, peakTasks}));
`;
const cases=[];
if(process.platform!=='linux')throw Error('This comparison currently requires Linux GNU time; the Mac arm remains an operator check');
for(let trial=0;trial<6;trial++)for(const enabled of trial%2?[true,false]:[false,true]){
  const begin=performance.now();
  const command=execute(process.execPath,['-e',workload],{timeout:10000,maxBuffer:4096}).then(result=>({result,wallMs:performance.now()-begin}));
  const probeBegin=performance.now();
  const probe=execute('/usr/bin/orca-ide',['terminal','list','--json'],{timeout:10000,maxBuffer:4*1024*1024}).then(result=>{
    if(JSON.parse(result.stdout).ok!==true)throw Error('Orca metadata probe unavailable');return performance.now()-probeBegin;});
  const collector=enabled?execute('/usr/bin/time',['-f','COLLECTOR_METRICS={"userSeconds":%U,"systemSeconds":%S,"rssKiB":%M}',process.execPath,'--input-type=module','-e',continuous],{
    timeout:20000,maxBuffer:1024*1024,env:{...process.env,IKARUS_PUBLISH_DIR:join(output,'snapshots')}}):Promise.resolve(null);
  const [measured,observed,probeMs]=await Promise.all([command,collector,probe]);
  const collectorMetrics=observed?JSON.parse(observed.stderr.match(/COLLECTOR_METRICS=(\{[^\n]+\})/)?.[1]||'null'):null;
  cases.push({trial,collectionEnabled:enabled,commandWallMs:measured.wallMs,...JSON.parse(measured.result.stdout),
    orcaMetadataRoundtripMs:probeMs,collectorMetrics,continuous:observed?JSON.parse(observed.stdout):null,diagnosticStdoutBytes:observed?Buffer.byteLength(observed.stdout):0});
}
const result={platform:process.platform,cases,
  limits:'Short task-owned synthetic command comparison with collection in a separate process. Six-second continuous collection trials. Owned descendant RSS and tasks are sampled every 100 ms and can miss shorter peaks. Not model latency or a guarantee about other agents. Mac sender and cross-host wire traffic are not exercised. Actual local Orca/native reads occur; private records are not printed. Orca daemon CPU is not included in collector process CPU.'};
await writeFile(join(output,'results.json'),JSON.stringify(result,null,2));
process.stdout.write(JSON.stringify({output,result})+'\n');
