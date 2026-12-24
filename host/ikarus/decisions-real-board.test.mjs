import test from 'node:test';
import assert from 'node:assert/strict';
import {slop} from '../../fixtures/ikarus/viewer.mjs';
import {chromium} from '../node_modules/@playwright/test/index.mjs';
import {createServer} from 'node:net';
import {once} from 'node:events';
import {setTimeout as delay} from 'node:timers/promises';
import {spawn, execFileSync} from 'node:child_process';
import http from 'node:http';
import {mkdtemp, rm, realpath, writeFile} from 'node:fs/promises';
import {existsSync, readFileSync} from 'node:fs';
import {gunzipSync} from 'node:zlib';
import {dirname, join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {startIkarus} from './decisions-board.fixture.mjs';
// The host suite discovers the board and Bloom through this file.
import '../dil/bloom.test.mjs';

const source = dirname(fileURLToPath(import.meta.url)), RUN = 'run_0000000000f1';

// Chromium refuses a picture of a new page before its first frame.
const picture = async page => {
  await page.evaluate(() => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done))));
  return (await page.screenshot()).toString('base64');
};

async function startBoard(t, withProxy = false, page = {}) {
  const dir = await realpath(await mkdtemp('/tmp/board-'));
  const ikarus = await startIkarus(page);
  const uid = String(process.getuid());
  const remote = withProxy ? {
    store:join(dir,'board.sqlite'), agent_socket:join(dir,'agent.sock'), web_socket:join(dir,'web.sock'),
    tailscale_socket:join(dir,'whois.sock'), agent_user:uid, web_user:uid,
    operator:'operator@example.test', operator_device_id:'mac-device', operator_phone_device_id:'phone-device',
    origin:'https://board.invalid', ikarus_origins:ikarus.origin
  } : null;
  // Keep the agent socket under the Unix path length limit even in a deep checkout.

  const probe = createServer().listen(0, '127.0.0.1');
  await once(probe, 'listening');
  const {port} = probe.address();
  await new Promise(resolve => probe.close(resolve));
  const local = join(dir, 'board.json'), relay = join(dir, 'relay.json'), socket = remote?.agent_socket ?? join(dir, 'slopmeister/board/agent.sock');


  await writeFile(local, JSON.stringify(remote ?? {port, ikarus_origins:ikarus.origin}), {mode: 0o600});
  await writeFile(relay, JSON.stringify({agent_socket: socket}), {mode: 0o600});
  const board = spawn(slop, ['serve','board',...(remote ? [] : ['--local']),'--config',local], {env: {HOME:dir,PATH:dir,XDG_STATE_HOME:dir}, stdio:'inherit'});
  const stopped = once(board, 'exit');
  t.after(async () => { if (board.exitCode === null && !board.signalCode) board.kill(); await stopped; });
  for (let i=0; i<200 && !existsSync(socket) && board.exitCode === null; i++) await delay(25);
  assert.ok(existsSync(socket));
  const call = (op, data) => JSON.parse(execFileSync(slop, ['serve','board-request','--config',relay],
    {input:JSON.stringify({op,run:RUN,...data})+'\n', encoding:'utf8'}));

  t.after(async () => {await ikarus.stop(); await rm(dir,{recursive:true});});
  return {ikarus,call,remote,origin:'http://127.0.0.1:'+port};
}

// Stands in for Tailscale Serve and its daemon. `peer.mode` says who calls.
async function operatorProxy(t, remote) {
  const peer = {mode: 'mac'};
  // Only the two synthetic peers may supply forwarded identity and device information.
  const whois = http.createServer((req,res) => {
    const addr = new URL(req.url,'http://localhost').searchParams.get('addr');
    const StableID = peer.mode === 'mac' ? 'mac-device' : peer.mode === 'phone' ? 'phone-device' : 'other-device';
    res.end(JSON.stringify({Node:{StableID,Addresses:[addr+'/32']}}));
  }).listen(remote.tailscale_socket);
  await once(whois,'listening');
  const proxy = http.createServer((req,res) => {
    const headers = {host:'localhost','x-forwarded-for':peer.mode==='mac'?'100.64.0.1':'100.64.0.2'};
    for (const name of ['origin','content-type','content-length']) if (req.headers[name]) headers[name] = req.headers[name];
    if (peer.mode==='other-login') headers['tailscale-user-login']='other@example.test';
    if (peer.mode==='phone'||peer.mode==='funnel') headers['tailscale-user-login']=remote.operator;
    if (peer.mode==='funnel') headers['tailscale-funnel-request']='?1';
    const upstream = http.request({socketPath:remote.web_socket,method:req.method,path:req.url,headers}, response => {
      res.writeHead(response.statusCode,response.headers);
      response.pipe(res);
    });
    upstream.on('error',e=>res.destroy(e));
    // Send small forms and end() together. A fast 403 can close the socket before a separate final write.
    if (Number(headers['content-length']) <= 16384) upstream.cork();
    req.pipe(upstream);
  }).listen(0,'127.0.0.1');
  await once(proxy,'listening');
  t.after(()=>{proxy.close();whois.close();});
  return {origin: 'http://127.0.0.1:'+proxy.address().port, peer};
}

// On a busy computer Chromium takes no picture before the first drawn frame.
async function picture(page) {
  await page.evaluate(() => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done))));
  return (await page.screenshot()).toString('base64');
}

test('answers, slider notes, Mac remove, phone source and non-operator refusals work against the real decision board', {timeout: 240000}, async t => {

  const {ikarus,call,remote} = await startBoard(t,true);
  const {origin, peer} = await operatorProxy(t, remote);
  const numbers = [
    {"title": "Which day for the release?", "options": ["Tuesday", "Thursday"]},
    {"title": "Which hosts?", "options": ["north", "south", "west"], "input": {"type": "multiple"}},
    {"title": "Which order?", "options": ["docs", "tests", "code"], "input": {"type": "rank"}},
    {"title": "What is the name?"},
    {"title": "Selected number?", "input": {"type": "number", "min": 1, "max": 9}},
    {"title": "Note-only number?", "input": {"type": "number", "min": 1, "max": 9}},
    {"title": "Selected range?", "input": {"type": "range", "min": 10, "max": 20}},
    {"title": "Note-only range?", "input": {"type": "range", "min": 10, "max": 20}},
    {"title": "Remove this question?", "options": ["Yes", "No"]},
    {"title": "Confirm from phone?", "options": ["Alpha", "Beta"]},
]
  .map(question=>call('post',{question}).number);
  assert.ok(numbers.every(Number.isInteger));
  const readBoard = number => call('read',{number});
  ikarus.config.board = origin;
  const page = await ikarus.open();
  const open = async n => { const row = page.locator(`#dz-body .qrow[data-q="${n}"]`); if (!await row.isVisible()) await page.locator('#dz-queue').click(); await row.click(); await page.locator('#dq-title').click(); };
  const send = async (n, sel, waitText) => { await page.locator(`#dq-foot ${sel}:not([aria-disabled])`).click(); await page.locator('#dz-bar', {hasText: `No. ${n} ${waitText}`}).waitFor(); };
  await page.waitForFunction(() => document.querySelector('#g-dz b').textContent === '10');
  await page.locator('#g-dz').click();
  await open(numbers[0]); await page.locator('#dq-scroll .opt', {hasText: 'Thursday'}).click(); await send(numbers[0], '[data-send]', 'sent');
  await open(numbers[1]); await page.locator('#dq-scroll .opt').nth(0).click(); await page.locator('#dq-scroll .opt').nth(2).click(); await send(numbers[1], '[data-send]', 'sent');
  await open(numbers[2]); for (const at of [2, 0, 1]) await page.locator(`#dq-scroll [data-rank="${at}"]`).click(); await send(numbers[2], '[data-send]', 'sent');
  await open(numbers[3]); await page.locator('#dq-scroll [data-text]').fill('gale'); await send(numbers[3], '[data-send]', 'sent');
  await open(numbers[4]); for (let i = 0; i < 3; i++) await page.locator('#dq-scroll [data-step="1"]').click(); await send(numbers[4], '[data-send]', 'sent');
  await open(numbers[5]); await page.locator('#dq-scroll [data-note]').fill('slider note'); await send(numbers[5], '[data-only]', 'sent');
  await open(numbers[6]); await page.locator('#dq-scroll [data-rstep="lo,1"]').click(); await send(numbers[6], '[data-send]', 'sent');
  await open(numbers[7]); await page.locator('#dq-scroll [data-note]').fill('range note'); await send(numbers[7], '[data-only]', 'sent');
  await open(numbers[8]); await page.locator('#dq-scroll [data-remove="1"]').click(); await send(numbers[8], '[data-remove="2"]', 'removed');
  // Non-operator callers at the allowed Ikarus origin get 403 without ACAO and change nothing.
  const list = await (await fetch(origin+'/api/questions',{headers:{Origin:ikarus.origin}})).json();
  const token = list.questions.find(q => q.number === numbers[9]).token;
  assert.ok(token);
  for (const badMode of ['other-login', 'funnel', 'unknown-peer']) {
    peer.mode = badMode;
    const getR = await fetch(`${origin}/api/questions`, {headers: {Origin: ikarus.origin}});
    assert.equal(getR.status, 403); assert.equal(getR.headers.get('access-control-allow-origin'), null);
    for (const route of ['answer', 'remove']) {
      const postR = await fetch(`${origin}/api/${route}/${numbers[9]}`, {method: 'POST', headers: {Origin: ikarus.origin, 'Content-Type': 'application/x-www-form-urlencoded'}, body: new URLSearchParams({token, choice: '1'}).toString()});
      assert.equal(postR.status, 403); assert.equal(postR.headers.get('access-control-allow-origin'), null);
    }
  }
  const qPhoneAfter = readBoard(numbers[9]);
  assert.deepEqual([qPhoneAfter.state, qPhoneAfter.answer], ['open', null]);
  peer.mode = 'other-login';
  await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
  await page.locator('#dz-bar', {hasText: 'Decisions cannot reach the board'}).waitFor();
  assert.equal(await page.locator('#g-dz b').innerText(), '–');
  peer.mode = 'phone';
  await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
  await page.waitForFunction(() => document.querySelector('#g-dz b').textContent === '1');
  await open(numbers[9]); await page.locator('#dq-scroll .opt', {hasText: 'Beta'}).click(); await send(numbers[9], '[data-send]', 'sent');
  assert.equal(await page.locator('#g-dz b').innerText(), '0');
  const ans = await Promise.all(numbers.map(n => readBoard(n)));
  assert.deepEqual([ans[0].answer.choice, ans[0].answer.option, ans[0].answer.source], [2, 'Thursday', 'mac']);
  assert.deepEqual([ans[1].answer.value, ans[1].answer.source], [[1, 3], 'mac']);
  assert.deepEqual([ans[2].answer.value, ans[2].answer.source], [[3, 1, 2], 'mac']);
  assert.deepEqual([ans[3].answer.note, ans[3].answer.source], ['gale', 'mac']);
  assert.deepEqual([ans[4].answer.value, ans[4].answer.source], [3, 'mac']);
  assert.deepEqual([ans[5].answer.type, ans[5].answer.value, ans[5].answer.note, ans[5].answer.source], ['number', null, 'slider note', 'mac']);
  assert.deepEqual([ans[6].answer.value, ans[6].answer.source], [[11, 20], 'mac']);
  assert.deepEqual([ans[7].answer.type, ans[7].answer.value, ans[7].answer.note, ans[7].answer.source], ['range', null, 'range note', 'mac']);
  assert.match(ans[8].error, /removed from the board by the operator/);
  assert.deepEqual([ans[9].answer.choice, ans[9].answer.option, ans[9].answer.source], [2, 'Beta', 'phone']);
  assert.deepEqual(ikarus.errors.filter(e => !/Access-Control-Allow-Origin|Failed to load resource/.test(e)), []);
  t.diagnostic(`the board stored all types (${ans[0].answer.source} and ${ans[9].answer.source}), removed Q${numbers[8]}, and refused non-operators`);

});

test('Decisions answers a local board without Tailscale and the answer records the source local', {timeout: 120000}, async t => {
  const {ikarus,call,origin} = await startBoard(t);
  const browser = await chromium.launch();
  t.after(() => browser.close());
  const drawing = await browser.newPage({viewport:{width:64,height:48}});
  const images=[];
  for(const color of ['blue','red']){
    await drawing.setContent('<body style="background:'+color+'"></body>');
    images.push(await picture(drawing));
  }
  await drawing.close();
  const {number}=call('post',{question:{title:'Which day?',options:['Tuesday','Thursday'],images}});
  const refused = await fetch(`${origin}/api/questions`, {headers: {Origin: 'http://127.0.0.1:1'}});
  assert.equal(refused.status, 403); assert.equal(refused.headers.get('access-control-allow-origin'), null);
  ikarus.config.board = origin;
  const page = await ikarus.open();
  await page.waitForFunction(() => document.querySelector('#g-dz b').textContent === '1');
  await page.locator('#g-dz').click();
  const row = page.locator(`#dz-body .qrow[data-q="${number}"]`);
  if (!await row.isVisible()) await page.locator('#dz-queue').click();
  await row.click(); await page.locator('#dq-title').click();
  // both screenshots come from the real image route, and another origin may not read one
  await page.waitForFunction(() => { const l = [...document.querySelectorAll('#dq-scroll .b-img img')]; return l.length === 2 && l.every(i => i.complete && i.naturalWidth === 64); });
  const foreign = await fetch(`${origin}/api/image/${number}/1`, {headers: {Origin: 'http://127.0.0.1:1'}});
  assert.equal(foreign.status, 403); assert.equal(foreign.headers.get('access-control-allow-origin'), null);
  await page.locator('#dq-scroll .opt', {hasText: 'Thursday'}).click();
  await page.locator('#dq-foot [data-send]:not([aria-disabled])').click();
  await page.locator('#dz-bar', {hasText: `No. ${number} sent`}).waitFor();

  const {answer}=call('read',{number});
  assert.deepEqual([answer.choice,answer.option,answer.source],[2,'Thursday','local']);
  for (const n of [1,2]) {
    const gone=await fetch(origin+'/api/image/'+number+'/'+n,{headers:{Origin:ikarus.origin}});
    assert.equal(gone.status,404);
  }
  assert.deepEqual(ikarus.errors.filter(e => !/Access-Control-Allow-Origin|Failed to load resource/.test(e)), []);
});

test('OpenDIL shows a private image and sends the selected number once through the Rust relay', {timeout: 90000}, async t => {
  const {ikarus,call}=await startBoard(t);
  const browser = await chromium.launch();
  t.after(() => browser.close());
  // An asymmetric route makes it easy to spot a clipped or substituted image.
  const drawing = await browser.newPage({viewport:{width:480,height:240}});
  await drawing.setContent(`<body style="margin:0"><svg width="480" height="240" viewBox="0 0 480 240">
    <rect width="480" height="240" fill="#e1eadc"/><path d="M170 -10Q150 110 290 140T410 270" stroke="#88c9dd" stroke-width="36" fill="none"/>
    <path d="M0 64H480M0 174H480M80 0V240M397 0V240M285 0V240" stroke="white" stroke-width="12"/>
    <path d="M80 174H285V64H397" stroke="#126859" stroke-linejoin="round" stroke-width="8" fill="none"/>
    <g fill="#126859" stroke="white" stroke-width="4"><circle cx="80" cy="174" r="13"/><circle cx="397" cy="64" r="13"/></g>
    <g font-family="sans-serif" font-weight="bold" font-size="24" fill="#133c35"><text x="44" y="218">Park</text><text x="350" y="35">Station</text></g>
  </svg>`);
  const png = await picture(drawing);
  await drawing.close();
  const question = {title:'Rate the walking route', context:'#!opendil/v1\nChoose a rating\n\n<AsyncImage query="Map" attachment="1"/><slider aria-label="Rating" name="answer" min={1} max={10} value={3}/>',
    input:{type:'number',min:1,max:10}, images:[png]};
  for (const width of [1440,390]) {
    const {number,url,error} = call('post',{question});
    assert.ok(number,error);
    const page = await browser.newPage({viewport:{width,height:width<500 ? 844 : 900},hasTouch:width<500,isMobile:width<500});
    page.setDefaultTimeout(7500);
    const errors = [];
    page.on('pageerror', err => errors.push(err.message));
    page.on('console', msg => {if(msg.type()==='error') errors.push(msg.text())});
    const scripts = [];
    page.on('response', r => {if(r.request().resourceType()==='script') scripts.push(r)});
    await page.goto(url);
    const frame = page.frameLocator('iframe[title="DIL message"]');
    try {
      await frame.getByText('Choose a rating').first().waitFor();
      const renderer = scripts.find(r=>new URL(r.url()).pathname==='/dil/renderer.js');
      assert.ok(renderer, 'The question must load the shared Bloom renderer');
      assert.ok((await renderer.body()).equals(gunzipSync(readFileSync(join(source,'../dil/bloom.js.gz')))));
      const image = frame.getByAltText('Map');
      await image.scrollIntoViewIfNeeded();
      assert.equal(await image.evaluate(async el => {await el.decode();return el.naturalWidth}),480);
      const slider = frame.getByRole('slider');
      assert.equal(await frame.locator('body').evaluate(() => self.origin),'null');
      assert.equal(await frame.locator('body').evaluate(() => document.querySelectorAll('form,input[name=token]').length),0);
      await frame.locator('body').evaluate(() => parent.postMessage({type:'control',detail:{name:'answer',value:8}},'*'));
      assert.ok(await page.getByRole('button',{name:'Send',exact:true}).isDisabled());
      if (width < 500) {
        const rail = frame.locator('[data-orientation="horizontal"]').first();
        const box = await rail.boundingBox();
        await page.touchscreen.tap(box.x + box.width * 2/3, box.y + box.height/2);
      } else {
        await slider.press('Home');
        for (let i=1;i<7;i++) await slider.press('ArrowRight');
      }
      await page.getByText('Your answer: 7', {exact:true}).waitFor();
      assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth));
      if (process.env.DIL_EVIDENCE) await page.screenshot({path:join(process.env.DIL_EVIDENCE,width+'.png')});
      await page.getByRole('button',{name:'Send',exact:true}).click();
      await page.getByText('Saved.',{exact:false}).waitFor();
      assert.deepEqual(call('take',{number}).answer,{type:'number',value:7,note:'',source:'local'});
      assert.ok(call('take',{number}).error);
    } finally {await page.close();assert.deepEqual(errors,[])}
  }
  const options = ['Blue','Green'];
  for (const [source, spec, choose, expected] of [
    ['<input name="answer" aria-label="Name"/>', {}, f => f.getByRole('textbox').fill('Pine'), {note:'Pine'}],
    ['<radio-group name="answer"><radio value="1">Blue</radio><radio value="2">Green</radio></radio-group>', {options}, f => f.getByText('Green').click(), {choice:2, option:'Green'}],
    ['<segmented-control name="answer" options={[{"value":"1","label":"Blue"},{"value":"2","label":"Green"}]}/>', {options}, f => f.getByText('Blue').click(), {choice:1, option:'Blue'}],
    ['<checkbox name="choice1">Blue</checkbox><checkbox name="choice2">Green</checkbox>', {options,input:{type:'multiple'}}, f => f.getByText('Green').click(), {value:[2]}],
    ['<slider name="low" min={1} max={10} value={3}/><slider name="high" min={1} max={10} value={8}/>', {input:{type:'range',min:1,max:10}}, async f => {
      await f.getByRole('slider').first().press('Home');
      await f.getByRole('slider').last().press('End');
    }, {value:[1,10]}],
  ]) {
    const {number,url,error} = call('post',{question:{title:'Pick',context:'#!opendil/v1\n'+source,...spec}});
    assert.ok(number,error);
    const page = await browser.newPage();
    page.setDefaultTimeout(7500);
    await page.goto(url);
    const send = page.getByRole('button',{name:'Send',exact:true});
    assert.ok(await send.isDisabled());
    await choose(page.frameLocator('iframe'));
    await send.click();
    await page.getByText('Saved.',{exact:false}).waitFor();
    assert.partialDeepStrictEqual(call('take',{number}).answer,expected);
    await page.close();
  }
  const {number,url} = call('post',{question});
  ikarus.config.board = new URL(url).origin;
  const page = await ikarus.open({width:390,height:844});
  page.setDefaultTimeout(12000);
  await page.waitForFunction(() => document.querySelector('#g-dz b').textContent === '1');
  await page.locator('#g-dz').click();
  const frame = page.frameLocator('#dq-scroll iframe');
  await frame.getByText('Choose a rating').first().waitFor();
  assert.equal(await frame.getByAltText('Map').evaluate(async el => {await el.decode();return el.naturalWidth}),480);
  const slider = frame.getByRole('slider');
  await slider.press('Home');
  for (let i=1;i<7;i++) await slider.press('ArrowRight');
  const send = page.locator('#dq-foot [data-send]:not([aria-disabled])',{hasText:'7'});
  await send.click();
  await page.locator('#dz-bar [data-undo]').click();
  assert.equal(call('read',{number}).state,'open');
  assert.equal(await page.locator('#dq-scroll [data-answer]').innerText(),'7');
  assert.equal(await slider.getAttribute('aria-valuenow'),'7');
  await slider.press('ArrowRight');
  await page.locator('#dq-scroll [data-answer]', {hasText:/^8$/}).waitFor();
  await slider.press('ArrowLeft');
  await page.locator('#dq-title').click();
  await send.click();
  await page.locator('#dz-bar',{hasText:'No. '+number+' sent'}).waitFor();
  assert.equal(call('take',{number}).answer.value,7);

  const text = call('post',{question:{title:'Name',context:'#!opendil/v1\n<input name={"answer"} placeholder="A > B"/>'}});
  assert.ok(text.number,text.error);
  await page.reload();
  await page.waitForFunction(() => document.querySelector('#g-dz b').textContent === '1');
  const box = frame.getByRole('textbox');
  const reply = 'A "}/><slider name="extra"/> > B';
  await box.fill(reply);
  await page.locator('#dq-scroll [data-answer]', {hasText:reply}).waitFor();
  await page.locator('#g-dz').click();
  await page.locator('#g-dz').click();
  assert.equal(await box.inputValue(),reply);
  assert.equal(await frame.getByRole('slider').count(),0);
  assert.deepEqual(ikarus.errors,[]);
});

test('Super cryptic sends a note alone to the local Rust board', {timeout: 90000}, async t => {
  const {ikarus, call, origin} = await startBoard(t);
  const {number} = call('post', {question: {title: 'Which day?', options: ['Tuesday', 'Thursday']}});
  ikarus.config.board = origin;
  const page = await ikarus.open();
  await page.waitForFunction(() => document.querySelector('#g-dz b').textContent === '1');
  await page.locator('#g-dz').click();
  await page.locator('#dq-scroll .opt').first().click();
  const reply = page.getByRole('button', {name: 'Super cryptic', exact: true});
  assert.ok(await reply.isVisible(), 'Super cryptic is available beside Send');
  await reply.click();
  await page.locator('#dz-bar', {hasText: `No. ${number} sent`}).waitFor();
  const {answer} = call('take', {number});
  assert.deepEqual(answer, {choice: null, option: null, note: 'Super cryptic, did not understand anything.', source: 'local'});
  assert.equal(await page.locator('#g-dz b').innerText(), '0');
  assert.deepEqual(ikarus.errors, []);
});

test('the card of an agent at its review limit has one button, and one press allows one more review', {timeout: 90000}, async t => {
  const agent = 'mac:term-fixture', {ikarus, call, remote} = await startBoard(t, true, {aliases: {[`mac:run:${RUN}`]: agent}});
  const {origin} = await operatorProxy(t, remote);
  const action = {kind: 'review', target: {task: 'fixture', stage: 'end', used: 2}};
  const ask = question => call('post', {environment: 'mac', question}).number;
  const plain = ask({title: 'Which day?', options: ['Tuesday', 'Thursday']}), number = ask({title: 'One more end review for fixture?', context: 'Two end reviews ran.', actions: [action]});
  assert.ok(number, 'the board takes the question');
  ikarus.config.board = origin;
  const page = await ikarus.open();
  // It is no open decision, so the count and the list leave it out.
  await page.waitForFunction(() => document.querySelector('#g-dz b').textContent === '1');
  await page.evaluate(id => { const E = window.__ikarus; E.select(E.W.agents.find(a => a.id === id)); }, agent);
  const button = page.locator('#card-review');
  await button.waitFor();
  assert.match(await page.locator('#card').innerText(), /review limit\s+Two end reviews ran\./i);
  assert.equal(await button.count(), 1);
  await page.setViewportSize({width: 390, height: 844});
  assert.deepEqual(await page.locator('#card-limit').evaluate(n => [...n.querySelectorAll('h3,p,button')].filter(e => parseFloat(getComputedStyle(e).fontSize) < 14).map(e => e.tagName)), [], 'phone text under 14 px');
  await page.setViewportSize({width: 1440, height: 900});
  await button.click();
  await button.waitFor({state: 'hidden'});
  assert.equal(await page.locator('#g-dz b').innerText(), '1');
  const take = expect => call('take', {environment: 'mac', number, expect});
  const {answer} = take(action);
  assert.deepEqual([answer.matched.kind, answer.matched.target], ['review', action.target]);
  assert.match(take(action).error, /no question|refused/);
  assert.equal(call('read', {environment: 'mac', number: plain}).state, 'open');
  // Two stages at their limit: a press approves only the question that the card shows, also while the next one is on its way.
  const [first, second] = ['plan', 'end'].map(stage => ask({title: `One more ${stage} review?`, context: `Limit of ${stage}.`, actions: [{kind: 'review', target: {task: 'fixture', stage, used: 2}}]}));
  const state = n => call('read', {environment: 'mac', number: n}).state, shows = stage => page.locator('#card-limit p').first().filter({hasText: `Limit of ${stage}.`}).waitFor();
  await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
  await shows('plan');
  await page.route('**/api/questions', async route => { await delay(1500); await route.continue(); });
  const stored = page.waitForResponse(r => r.url().includes('/api/answer/'));
  await button.focus(); await page.keyboard.down('Enter'); await stored; await delay(100);
  await shows('plan'); await button.click();
  await delay(300); assert.equal(state(second), 'open', 'the card has not shown the second question');
  await shows('end'); await delay(1000); await page.keyboard.down('Enter'); await delay(300);
  assert.deepEqual([state(first), state(second)], ['answered', 'open']);
  await page.keyboard.up('Enter'); await button.click(); await button.waitFor({state: 'hidden'});
  assert.equal(state(second), 'answered');
  assert.deepEqual(ikarus.errors, []);
});
