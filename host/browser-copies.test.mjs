// A real browser, the pinned page tool and the two scripts that slop gives it. The scripts use
// parts of the page tool that a new version can change, so a second copy must fail this test.
import test from 'node:test';
import assert from 'node:assert/strict';
import {execFile, spawn, spawnSync} from 'node:child_process';
import {createHash, randomBytes} from 'node:crypto';
import {once} from 'node:events';
import * as fs from 'node:fs';
import {createServer} from 'node:http';
import {text} from 'node:stream/consumers';
import {setTimeout as sleep} from 'node:timers/promises';
import {fileURLToPath} from 'node:url';
import {chromium} from './node_modules/@playwright/test/index.mjs';

const assets = fileURLToPath(new URL('../assets/', import.meta.url));
const FILE = 'made-up.bin';
const body = randomBytes(300000);
const digest = data => createHash('sha256').update(data).digest('hex');
const script = name => fs.readFileSync(`${assets}browser/${name}`, 'utf8');

// Socket paths have a length limit, so the folder is short.
const root = fs.mkdtempSync(fs.realpathSync('/tmp') + '/slop-copies-');
// The page tool's own processes are not in the process group of this test, and Chrome writes its
// profile again while it ends. So end all of them first, also when a time limit or Ctrl-C stops the
// test. Only they have this random folder in their command line.
const clean = () => {
  spawnSync('pkill', ['-KILL', '-f', root]);
  fs.rmSync(root, {recursive: true, force: true, maxRetries: 5, retryDelay: 200});
};
process.on('exit', clean);
for (const signal of ['SIGINT', 'SIGTERM']) process.on(signal, () => process.exit(1));
const page = root + '/tool';
const cli = page + '/node_modules/@playwright/cli/playwright-cli.js';

// All files below a folder whose content is the download, whatever their name.
function copies(folder) {
  return fs.readdirSync(folder, {recursive: true, withFileTypes: true}).filter(e => e.isFile())
    .map(e => e.parentPath + '/' + e.name).filter(path => {
      try { return digest(fs.readFileSync(path)) === digest(body); }
      // The browser can remove a file after the listing.
      catch (error) { if (error.code === 'ENOENT') return false; throw error; }
    });
}
async function until(check, what) {
  for (let n = 0; n < 200; n++) { if (check()) return; await sleep(100); }
  assert.fail(`no ${what}, last seen ${check()}`);
}

// One profile as slop sets it up: a keeper that holds the browser, and jobs with a tab of their own.
async function profile(name, source) {
  const run = `${root}/${name}`, keeper = run + '/keeper';
  const tool = (work, args, scripts, own = '') => new Promise((resolve, reject) => {
    fs.mkdirSync(work + '/tmp', {recursive: true});
    fs.mkdirSync(work + '/.playwright', {recursive: true});
    // Like chromium.launch in the other tests: Ubuntu gives this Chromium no sandbox.
    const browser = {launchOptions: {executablePath: chromium.executablePath(), chromiumSandbox: false}};
    if (scripts) {
      fs.writeFileSync(work + '/hook.cjs', scripts);
      browser.initPage = [work + '/hook.cjs'];
    }
    fs.writeFileSync(work + '/.playwright/cli.config.json', JSON.stringify({console: {level: 'none'}, browser}));
    execFile(process.execPath, [cli, ...args], {cwd: work, timeout: 60000, env: {
      PATH: process.env.PATH, HOME: root, TMPDIR: work + '/tmp', BROWSER_OWN_TAB: own,
      PWTEST_SOCKETS_DIR: run + '/sockets', PWTEST_DAEMON_SESSION_DIR: run + '/daemon',
      PWTEST_SERVER_REGISTRY: run + '/registry', PWTEST_CLI_GLOBAL_CONFIG: work,
    }}, (error, stdout, stderr) => error ? reject(Error(stdout + stderr)) : resolve(stdout));
  });
  const opened = await tool(keeper, ['-s=keep', 'open', '--persistent', `--profile=${run}/profile`, 'about:blank'], source);
  assert.match(opened, /about:blank/);
  const helper = async request => {
    const [socket] = fs.readdirSync(run + '/sockets/browser').filter(file => file.endsWith('.sock'));
    // A blocking call would keep a stopped test from cleaning up.
    const child = spawn(process.execPath, [assets + 'browser/input.cjs'], {stdio: ['pipe', 'pipe', 'inherit']});
    child.stdin.end(JSON.stringify(
      {...request, socket: `${run}/sockets/browser/${socket}`, library: page + '/node_modules/playwright-core'}));
    return JSON.parse(await text(child.stdout));
  };
  return {
    // Both folders of the keeper: the page tool's own and the one that Chrome saves into.
    copies: () => copies(keeper),
    async job(id) {
      const work = `${run}/${id}`, {target} = await helper({action: 'open', viewport: {width: 800, height: 600}});
      await tool(work, ['attach', 'keep', '--session=job'], script('own-tabs.cjs'), target);
      return {
        saved: () => copies(work + '/.playwright-cli').length,
        run: (...args) => tool(work, ['-s=job', ...args]),
        async close() {
          assert.equal((await helper({action: 'close', own: target})).result, 'CLOSED');
          await tool(work, ['-s=job', 'detach']);
        },
      };
    },
    list: () => tool(keeper, ['list', '--all']),
    close: () => tool(keeper, ['-s=keep', 'close']),
  };
}

test('only the job keeps its download', {timeout: 200000}, async t => {
  const waiting = [];
  const server = createServer((request, response) => {
    if (request.url === '/') {
      response.setHeader('content-type', 'text/html');
      return response.end('<a id=now href=/now>now</a> <a id=later href=/later>later</a> <a id=tab href=/now target=_blank>tab</a> <a id=popup href=/ target=_blank>popup</a>');
    }
    // Chrome also asks for an icon with each page.
    if (!['/now', '/later'].includes(request.url)) { response.statusCode = 404; return response.end(); }
    response.setHeader('content-disposition', `attachment; filename="${FILE}"`);
    response.setHeader('cache-control', 'no-store');
    if (request.url === '/now') return response.end(body);
    response.write(body.subarray(0, 100000));
    waiting.push(() => response.end(body.subarray(100000)));
  }).listen(0, '127.0.0.1');
  await once(server, 'listening');
  const address = `http://127.0.0.1:${server.address().port}/`;
  const closers = [];
  t.after(async () => {
    for (const close of closers.reverse()) await close().catch(() => {});
    server.close();
    server.closeAllConnections();
    clean();
  });
  fs.mkdirSync(page);
  for (const name of ['package.json', 'package-lock.json']) fs.copyFileSync(`${assets}home/playwright/${name}`, `${page}/${name}`);
  const install = spawn('npm', ['ci', '--prefer-offline', '--ignore-scripts', '--no-audit', '--no-fund', '--prefix', page], {stdio: 'inherit'});
  assert.equal((await once(install, 'exit'))[0], 0);
  const complete = async (job, count = 1) => {
    await until(() => job.saved() >= count, `complete download ${count} of the job`);
    assert.equal(job.saved(), count);
  };

  await t.test('two jobs on one profile', async () => {
    const shared = await profile('a', script('keeper.cjs'));
    closers.push(shared.close);
    // slop reads these two lines. The second one keeps it from removing files while a job runs.
    const open = /^- keep:\n  - status: open$/m, attached = /^  - browser-type: .* \(attached\)$/m;
    assert.match(await shared.list(), open);
    assert.doesNotMatch(await shared.list(), attached);
    const [first, second] = [await shared.job('1'), await shared.job('2')];
    await first.run('goto', address);
    await second.run('goto', address);
    await second.run('click', '#later');
    await until(() => waiting.length, 'running download');
    await first.run('click', '#now');
    await complete(first);
    await first.run('click', '#tab');
    await complete(first, 2);
    // A new tab that shows a page first and saves a file later.
    await first.run('click', '#popup');
    await first.run('tab-select', '1');
    await first.run('click', '#now');
    await complete(first, 3);
    await first.close();
    assert.match(await shared.list(), attached);
    // Nothing of the first job is left, although the browser stays open for the second.
    assert.deepEqual(shared.copies(), []);
    waiting.pop()();
    await complete(second);
    await second.close();
    assert.doesNotMatch(await shared.list(), attached);
    assert.deepEqual(shared.copies(), []);
  });

  // This also shows that the check above finds a copy.
  for (const [name, part] of [['b', 'page.context('], ['c', 'page.removeAllListeners(']]) await t.test(`a keeper script that fails at ${part} stops neither the page nor the download`, async () => {
    const broken = script('keeper.cjs').replace(part, 'page.missing(');
    assert.notEqual(broken, script('keeper.cjs'));
    const shared = await profile(name, broken);
    closers.push(shared.close);
    const job = await shared.job('1');
    await job.run('goto', address);
    await job.run('click', '#now');
    await complete(job);
    await until(() => shared.copies().some(path => path.endsWith('/.playwright-cli/' + FILE)), 'copy in the keeper');
    await job.close();
  });
});
