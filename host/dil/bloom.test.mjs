import test from 'node:test';
import assert from 'node:assert/strict';
import {execFileSync, spawn} from 'node:child_process';
import {once} from 'node:events';
import {chmod, mkdir, mkdtemp, realpath, rm, writeFile} from 'node:fs/promises';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {createServer} from 'node:net';
import {chromium} from '../node_modules/@playwright/test/index.mjs';
import {slop} from '../../fixtures/ikarus/viewer.mjs';

test('Hologram displays a board document in the Holodeck sandbox without a board connection', async t => {
  const directory = await realpath(await mkdtemp(join(tmpdir(),'dil-page-')));
  const work = join(directory,'work'), pages = join(directory,'pages'), config = join(directory,'grove.json');
  const source = join(work,'bloom-map.html'), host = 'grove.example.ts.net:8443';
  const question = {context:'#!opendil/v1\nChoose a rating\n\n<AsyncImage query="Map" attachment="1"/><slider aria-label="Rating" name="answer" min={1} max={10} value={3}/>',
    images:['iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII='], token:'never-copy-this'};
  let child, stopped, browser;
  t.after(async () => {
    await browser?.close();
    if (child && child.exitCode === null && !child.signalCode) child.kill();
    await stopped;
    await rm(directory,{recursive:true});
  });
  const html = execFileSync(process.execPath,['host/dil/bloom.mjs'],{input:JSON.stringify(question),maxBuffer:16000000});
  assert.ok(!html.includes(question.token));
  execFileSync('git',['init','-q',work]);
  await writeFile(join(work,'.gitignore'),'bloom-*.html\n');
  await writeFile(source,html,{mode:0o600});
  await mkdir(pages);
  await chmod(pages,0o2750);
  await writeFile(config,JSON.stringify({directory:pages,base_url:'https://'+host}),{mode:0o600});
  const url = execFileSync(slop,['bloom','publish','--worktree',work,'--config',config,'--page',source],{encoding:'utf8'}).trim();
  assert.ok(url.startsWith('https://'+host+'/'));
  const probe = createServer().listen(0,'127.0.0.1');
  await once(probe,'listening');
  const {port} = probe.address();
  await new Promise(resolve=>probe.close(resolve));
  child = spawn(slop,['serve','grove','--config',config,'--port',String(port)],{stdio:'inherit'});
  stopped = once(child,'exit');
  browser = await chromium.launch();
  const page = await browser.newPage({viewport:{width:390,height:844}});
  page.setDefaultTimeout(7500);
  const errors = [], requests = [];
  page.on('console',m=>{if(m.type()==='error') errors.push(m.text())});
  page.on('pageerror',err=>errors.push(err.message));
  // The test replaces the TLS front end. Keep Holodeck's actual response and headers.
  await page.route('**/*',async route=>{
    requests.push(route.request().url());
    if (route.request().url() !== url) return route.abort();
    const response = await page.request.get('http://127.0.0.1:'+port+new URL(url).pathname,{headers:{Host:host}});
    await route.fulfill({response});
  });
  await page.goto(url);
  assert.equal(await page.title(),'Hologram');
  await page.getByText('Choose a rating').first().waitFor();
  assert.equal(await page.getByAltText('Map').evaluate(async img=>{await img.decode();return img.naturalWidth}),1);
  assert.equal(await page.getByRole('slider').getAttribute('aria-valuenow'),'3');
  assert.equal(await page.evaluate(()=>self.origin),'null');
  assert.equal(await page.locator('iframe,form').count(),0);
  assert.deepEqual(errors,[]);
  assert.deepEqual(requests,[url]);
});
