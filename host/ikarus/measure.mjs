import {chromium} from '../node_modules/@playwright/test/index.mjs';
import {mkdtemp, mkdir, readFile, writeFile, open} from 'node:fs/promises';
import {join} from 'node:path';
import {performance} from 'node:perf_hooks';
import {createServer} from './server.mjs';
import {runtimeFiles} from './release.mjs';
import {createHash} from 'node:crypto';
import {runCollector} from './collect.mjs';
import {publishSnapshot, SNAPSHOT_VERSION, localHost} from './snapshot.mjs';
import {LiveState} from './live-state.mjs';

// The tracer names this host by IKARUS_HOST, or local when none is set.
process.env.IKARUS_HOST ||= 'local';

const percentile = (values, p) => values.length ? [...values].sort((a, b) => a - b)[Math.min(values.length - 1, Math.floor(values.length * p))] : null;
const wait = ms => new Promise(resolve => setTimeout(resolve, ms));
// The tracer. Real actions of this host go through the collector, a temporary state folder and the real server
// to the page in Live mode. One command event is followed by its id. Nothing leaves the host.
async function localFeed() {
  const host = localHost(), LIMIT = 150000;
  await mkdir('tmp/ikarus', {recursive: true});
  const output = await mkdtemp('tmp/ikarus/feed-'), live = new LiveState({host}), config = {host: '', origin: ''};
  const server = createServer(() => live.value(), config), commands = new Map(), kinds = new Set(), errors = [];
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  config.host = `127.0.0.1:${server.address().port}`; config.origin = `http://${config.host}`;
  const controller = new AbortController(), started = Date.now(), samples = new Map();
  let browser, traced = null, screenshot = null, counts = {}, progress = null;
  const collecting = runCollector(host, {}, {directory: output, signal: controller.signal,
    // This tracer reads only this host and never opens the send transport.
    send: async snapshot => { const {receive} = await import('./receive.mjs');
      const {Readable} = await import('node:stream'); await receive(Readable.from([JSON.stringify(snapshot)]), output, 'snapshot', host); },
    onError: () => errors.push('collection unavailable'), onSnapshot(snapshot) {
      progress = snapshot.host.progress;
      for (const event of snapshot.events) { kinds.add(event.kind);
        if (event.kind === 'command' && Date.parse(event.time) >= started) commands.set(event.id, Date.parse(event.time)); }
    }});
  const reading = (async () => { while (!controller.signal.aborted) { await live.read(output); server.broadcast(); await wait(1000); } })();
  try {
    browser = await chromium.launch({headless: !process.argv.includes('--headed')});
    const page = await browser.newPage({viewport: {width: 1280, height: 800}});
    page.on('pageerror', error => errors.push('page: ' + error.message));
    page.on('console', message => { if (message.type() === 'error') errors.push('console: ' + message.text().slice(0, 200)); });
    await page.goto(config.origin + '/');
    while (Date.now() - started < LIMIT && !(traced?.returned && samples.size >= 5)) {
      await wait(250);
      const seen = await page.evaluate(ids => { const W = window.__ikarus?.W; return W ? {stats: W.stats, agents: W.agents.length,
        rows: ids.map(id => { const s = W.traced(id); return s && {id, kind: s.kind, flown: s.flown, flownAt: s.flownAt, returned: s.returned}; })} : null; }, [...commands.keys()]);
      if (!seen) continue;
      counts = {...seen.stats, agents: seen.agents};
      const rows = seen.rows.filter(Boolean), best = rows.find(row => row.returned) || rows.find(row => row.flown);
      for (const row of rows) if (Number.isFinite(row.flownAt)) samples.set(row.id, row.flownAt - commands.get(row.id));
      if (best && !screenshot) { screenshot = join(output, 'flight.png'); await page.screenshot({path: screenshot}); }
      if (best) traced = {...best, inSnapshot: commands.has(best.id), inState: false};
    }
    if (traced) traced.inState = (await (await fetch(config.origin + '/api/state')).json()).events.some(event => event.id === traced.id);
    if (!screenshot) { screenshot = join(output, 'no-flight.png'); await page.screenshot({path: screenshot}); }
    const values = [...samples.values()], latency = {sampleCount: values.length, medianMs: percentile(values, .5),
      p95Ms: percentile(values, .95), worstMs: values.length ? Math.max(...values) : null};
    const result = {host, traced, latency, events: counts.events ?? 0, flights: counts.flights ?? 0, returns: counts.returns ?? 0,
      history: counts.history ?? 0, unplaced: counts.unplaced ?? 0, agents: counts.agents ?? 0, kinds: [...kinds].sort(), progress, errors, screenshot,
      limits: 'Real native command records, isolated continuous collector and one-second store reads. No production writes or SSH. Headless software rendering and one host do not prove physical Mac/network or phone latency.'};
    await writeFile(join(output, 'results.json'), JSON.stringify(result, null, 2));
    process.stdout.write(JSON.stringify(result) + '\n');
    if (!traced?.flown || !traced.returned || !traced.inState || errors.length) process.exitCode = 1;
  } finally { controller.abort(); await collecting; await reading; await browser?.close();
    server.closeStreams(); server.closeAllConnections(); await new Promise(resolve => server.close(resolve)); }
}
if (process.argv.includes('--local-feed')) { await localFeed(); process.exit(); }
const memoryOnly=process.argv.includes('--memory-only');
await mkdir('tmp/ikarus', {recursive: true});
const output = await mkdtemp('tmp/ikarus/measure-');
// The invented fleet runs on two invented hosts, a laptop that sends and the server that shows it.
const config = {host: '', origin: ''}, live = new LiveState({host: 'server', senders: ['laptop']}), server = createServer(() => live.value(), config);
// The measured page runs in Live mode. An invented fleet of twelve sessions on both hosts goes through the real store, server and stream.
const KINDS = [['command', {program: 'git'}], ['file edit', {fileClass: 'code'}], ['model call', {tokens: 900, rawType: 'usage'}], ['vault read', {}], ['file read', {fileClass: 'test'}]];
const STAGE = ['implement', 'proof', 'accept', ''], epoch = 'measure-' + Date.now(); let round = 0;
// One burst is four actions per host, dated now. The picture starts at most eight lights per second, so this feed keeps it full. A real fleet sends far less. Without a burst the feed still sends the fleet, as a quiet collector does.
async function feed(burst) {
  const now = Date.now(), time = new Date(now).toISOString(); round++;
  for (const host of ['laptop', 'server']) {
    const ids = Array.from({length: 6}, (_, n) => `${host}:term-${n}`);
    await publishSnapshot(output, {version: SNAPSHOT_VERSION, epoch, sequence: round, aliases: {},
      sessions: ids.map((id, n) => ({id, host, name: `fixture-${host}-${n}`, tool: n % 2 ? 'Codex' : 'Claude Code', role: 'worker', status: 'connected', projectId: `${host}:project:p${n % 3}`, plot: `fixture-plot-${n % 3}`,
        turn: 'open', stage: STAGE[n % 4], stepStartedAt: STAGE[n % 4] ? Math.floor(now / 1000) - 600 : null, expectedFinishAt: STAGE[n % 4] ? Math.floor(now / 1000) + 600 : null})),
      contexts: [0, 1, 2].map(n => ({id: `${host}:project:p${n}`, kind: 'project', name: 'fixture project ' + n, parent: host, agents: ids.filter((_, index) => index % 3 === n)})),
      events: burst ? Array.from({length: 4}, (_, n) => ({id: `${ids[n % 6]}:r${round}e${n}`, sender: ids[n % 6], receiver: host, kind: KINDS[n % 5][0], status: 'completed', time, observedAt: time, ...KINDS[n % 5][1]})) : [],
      host: {id: host, status: 'live', sampledAt: time, sources: {terminals: true, runs: true, inbox: true}}});
  }
  await live.read(output); server.broadcast();
}
await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
config.host = `127.0.0.1:${server.address().port}`; config.origin = `http://${config.host}`;
let browser,system;
const results = [];
const sourceDigests={};for(const name of [...runtimeFiles,'measure.mjs'])sourceDigests[name]=createHash('sha256').update(await readFile(new URL(name,import.meta.url))).digest('hex');
await writeFile(join(output,'source-digests.json'),JSON.stringify(sourceDigests,null,2));
async function resources() {
  const {processInfo} = await system.send('SystemInfo.getProcessInfo');
  let rss = 0, readable = 0, pss=0, pssReadable=0;
  for (const item of processInfo) {
    try {
      const text = await readFile(`/proc/${item.id}/status`, 'utf8');
      const value = text.match(/^VmRSS:\s+(\d+) kB$/m);
      if (value) { rss += Number(value[1]) * 1024; readable++; }
    } catch { /* Resource availability is reported, never replaced with a zero claim. */ }
    try {const text=await readFile(`/proc/${item.id}/smaps_rollup`,'utf8'),value=text.match(/^Pss:\s+(\d+) kB$/m);if(value){pss+=Number(value[1])*1024;pssReadable++;}}catch{}
  }
  return {cpuSeconds: processInfo.reduce((sum, item) => sum + item.cpuTime, 0),
    rssSumBytes: readable === processInfo.length ? rss : null, pssSumBytes:pssReadable===processInfo.length?pss:null, processCount: processInfo.length};
}
try {
  for (const [name, viewport] of [['desktop', {width: 1280, height: 800}], ['phone-viewport', {width: 390, height: 844}]]) {
    browser=await chromium.launch({headless:true});system=await browser.newBrowserCDPSession();
    const page = await browser.newPage({viewport, hasTouch: name === 'phone-viewport'});
    const emptyBrowser=await resources();
    const cdp = await page.context().newCDPSession(page);
    await cdp.send('Performance.enable');
    const errors = []; page.on('pageerror', error => errors.push(error.message));
    // each viewport starts with an empty store, so its counts hold only its own actions
    for (const events of live.events.values()) events.clear();
    await feed(true); await page.goto(config.origin + '/');
    await page.waitForFunction(() => window.__ikarus?.W.agents.length === 12 && window.__ikarus.frames > 0);
    if(memoryOnly){
      const cycles=[];
      for(let cycle=0;cycle<3;cycle++){
        const started=performance.now();
        while(performance.now()-started<20000){await feed(true);await wait(1000);}
        const busy=await resources();
        // the lights of the last burst fly out, then the page draws a quiet fleet
        await wait(20000);for(let quiet=0;quiet<3;quiet++){await feed(false);await wait(3500);}
        const idle=await resources(),metrics=await cdp.send('Performance.getMetrics');
        await cdp.send('HeapProfiler.collectGarbage');
        const afterGc=await resources(),gcMetrics=await cdp.send('Performance.getMetrics');
        cycles.push({cycle,busy,idle,afterForcedGc:afterGc,jsHeapBytes:metrics.metrics.find(item=>item.name==='JSHeapUsedSize')?.value??null,
          retainedJsHeapAfterForcedGcBytes:gcMetrics.metrics.find(item=>item.name==='JSHeapUsedSize')?.value??null});
      }
      results.push({name,viewport,mode:'untraced-memory-soak',browser:browser.version(),emptyBrowser,cycles,errors,
        limits:'Fresh headless browser per viewport. Three synthetic busy and quiet cycles in Live mode without tracing. Normal idle and forced-GC diagnostics are separate. PSS is proportional memory, RSS can double-count shared pages. Forced GC is not normal user behavior. Actual phone hardware is unmeasured.'});
      await page.screenshot({path:join(output,`${name}.png`)});await page.close();await browser.close();browser=null;continue;
    }
    await page.evaluate(() => {
      window.measure = {frames: [], longTasks: [], inputEvents:[],maxFlights:0, eventTimingSupported:PerformanceObserver.supportedEntryTypes.includes('event'), last: 0, running: true};
      new PerformanceObserver(list => { for (const item of list.getEntries()) window.measure.longTasks.push(item.duration); }).observe({type: 'longtask'});
      if(window.measure.eventTimingSupported)new PerformanceObserver(list=>{for(const item of list.getEntries())if(window.measure.inputEvents.length<1000)window.measure.inputEvents.push(item.duration);}).observe({type:'event',durationThreshold:16});
      const sample = now => {const m=window.measure;if(m.last&&m.frames.length<10000)m.frames.push(now-m.last);m.maxFlights=Math.max(m.maxFlights,window.__ikarus.W.flights.length);m.last=now;if(m.running)requestAnimationFrame(sample);};requestAnimationFrame(sample);
    });
    await cdp.send('Tracing.start', {categories: 'devtools.timeline,blink.user_timing,disabled-by-default-devtools.timeline.frame', transferMode: 'ReturnAsStream'});
    const before = await resources(), started = performance.now(), inputs = []; let fed = 0;
    while (performance.now() - started < 60000) {
      const begin = performance.now();
      // one burst per second, whatever the speed of this loop
      if (begin - started >= fed * 1000) { fed++; await feed(true); }
      await page.locator('#b-home').click();
      await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
      inputs.push(performance.now() - begin);
      await new Promise(resolve => setTimeout(resolve, 500));
    }
    const elapsed = (performance.now() - started) / 1000, after = await resources();
    const frames = await page.evaluate(() => {window.measure.running=false;return window.measure;});
    const completed = new Promise(resolve => cdp.once('Tracing.tracingComplete', resolve));
    await cdp.send('Tracing.end'); const {stream} = await completed;
    const trace = await open(join(output, `${name}-trace.json`), 'wx'); let traceBytes = 0, traceComplete = false;
    try { for (;;) { const part = await cdp.send('IO.read', {handle: stream});
      const bytes = Buffer.from(part.data, part.base64Encoded ? 'base64' : 'utf8'); traceBytes += bytes.length;
      if (traceBytes > 64 * 1024 * 1024) break;
      await trace.writeFile(bytes); if (part.eof) { traceComplete = true; break; }
    }} finally { await trace.close(); }
    await cdp.send('IO.close', {handle: stream});
    const afterTrace=await resources();
    const metrics = await cdp.send('Performance.getMetrics');
    const result = {name, viewport, seconds: elapsed, browser: browser.version(),
      frameP95Ms: percentile(frames.frames.slice(1), .95),
      automationToNextFrameP95Ms: percentile(inputs, .95), longTaskMaxMs: frames.longTasks.length ? Math.max(...frames.longTasks) : 0,
      browserProcessCpuSeconds: after.cpuSeconds - before.cpuSeconds, browserRssSumBytes: after.rssSumBytes,
      browserPssSumBytes:after.pssSumBytes,inputEventP95Ms:percentile(frames.inputEvents,.95),inputEventSampleCount:frames.inputEvents.length,eventTimingSupported:frames.eventTimingSupported,
      emptyBrowserPssBytes:emptyBrowser.pssSumBytes,browserPssAfterTraceBytes:afterTrace.pssSumBytes,peakFlights:frames.maxFlights,
      jsHeapBytes: metrics.metrics.find(item => item.name === 'JSHeapUsedSize')?.value ?? null,
      ...await page.evaluate(() => ({pageFrames: window.__ikarus.frames, ...window.__ikarus.W.stats})), errors, traceComplete, traceBytes,
      limits: 'Headless Chromium draws in software and proves no speed. Live mode, synthetic fleet of twelve sessions with as many actions as the picture shows at most, tracing enabled. RSS sums double-count shared pages; PSS may be unavailable. Event Timing records only inputs at or above its 16 ms threshold. Automation timings include driver overhead. Phone hardware and physical presentation unmeasured.'};
    results.push(result); await page.screenshot({path: join(output, `${name}.png`)}); await page.close();await browser.close();browser=null;
  }
  await writeFile(join(output, 'results.json'), JSON.stringify(results, null, 2));
  process.stdout.write(JSON.stringify({output, results}) + '\n');
} finally { await browser?.close(); server.closeStreams(); server.closeAllConnections(); await new Promise(resolve => server.close(resolve)); }
