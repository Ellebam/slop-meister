import {execFile} from 'node:child_process';
import {promisify} from 'node:util';
import {createHash} from 'node:crypto';
import {gunzipSync} from 'node:zlib';
import {readdir, readFile, realpath, symlink, rename, unlink, lstat} from 'node:fs/promises';
import {join, resolve, dirname, isAbsolute, normalize} from 'node:path';
import {fileURLToPath} from 'node:url';
import {releaseVersion, releaseManifest, verifyStoredRelease} from './release.mjs';
import {configuration} from './server.mjs';

const execute = promisify(execFile);
const units = ['ikarus.service', 'ikarus-collector.service'];
const run = (binary, args) => execute(binary, args, {timeout: 10000, maxBuffer: 65536});

export async function activate(root, revision, {rollback: isRollback = false} = {}) {
  if (!/^[a-f0-9]{40}$/.test(revision)) throw Error('Full Git revision required');
  const release = join(root, 'releases', revision);
  if (await realpath(release) !== resolve(release) || (await readFile(join(release, 'REVISION'), 'utf8')).trim() !== revision) throw Error('Release provenance mismatch');
  const check = isRollback ? verifyStoredRelease : releaseVersion;
  if (!(await check(release)).integrity) throw Error('Release checksum mismatch');
  const current = join(root, 'current'), info = await lstat(current).catch(() => null);
  if (info && !info.isSymbolicLink()) throw Error('Current release is not a symlink');
  const previous = info ? await realpath(current) : null;
  if (previous && dirname(previous) !== resolve(root, 'releases')) throw Error('Previous release outside managed root');
  if (previous && previous !== release) {
    const old = join(root, 'previous'), oldInfo = await lstat(old).catch(() => null);
    if (oldInfo && !oldInfo.isSymbolicLink()) throw Error('Previous release is not a symlink');
    const temporary = join(root, `.previous-${process.pid}`); await symlink(previous, temporary);
    try { await rename(temporary, old); } catch (error) { await unlink(temporary); throw error; }
  }
  const temporary = join(root, `.current-${process.pid}`); await symlink(release, temporary);
  try { await rename(temporary, current); } catch (error) { await unlink(temporary); throw error; }
}

export async function rollback(root) {
  const previous = await realpath(join(root, 'previous'));
  await activate(root, previous.split('/').at(-1), {rollback: true});
}

async function checkEmbedded(origin, version) {
  const root = new URL('../../assets/web/', import.meta.url);
  const files = new Map(), hash = createHash('sha256');
  const add = (name, bytes) => hash.update(name).update(createHash('sha256').update(bytes).digest('hex'));
  for (const dir of ['dil', 'ikarus']) {
    const entries = await readdir(new URL(dir + '/', root), {withFileTypes: true});
    for (const entry of entries) {
      if (!entry.isFile() || !/^[a-z0-9.-]+$/.test(entry.name)) throw Error('Invalid web asset');
      const name = dir + '/' + entry.name;
      files.set(name, await readFile(new URL(name, root)));
    }
  }
  for (const name of [...files.keys()].sort()) add(name, files.get(name));
  const renderer = await readFile(new URL('../dil/bloom.js.gz', import.meta.url));
  add('/dil/renderer.js', renderer);
  const content = hash.digest('hex');
  if (version.content !== content || version.revision !== content.slice(0, 40)) throw Error('Viewer integrity mismatch');

  // Use only reviewed paths. Compare decoded bytes so a different gzip compressor is harmless.
  const signal = AbortSignal.timeout(30000);
  async function check(path, expected, encoding = 'identity') {
    const reply = await fetch(new URL(path, origin), {signal, redirect: 'error', headers: {'Accept-Encoding': encoding}});
    const error = Error('Viewer asset mismatch at ' + path);
    if (!reply.ok || (reply.headers.get('content-encoding') ?? 'identity') !== encoding) {
      await reply.body?.cancel();
      throw error;
    }
    let offset = 0;
    for await (const chunk of reply.body) {
      if (!expected.subarray(offset, offset + chunk.length).equals(chunk)) throw error;
      offset += chunk.length;
    }
    if (offset !== expected.length) throw error;
  }
  const prefix = '/v/' + content.slice(0, 12) + '/';
  const index = files.get('ikarus/index.html').toString().replaceAll('./', '.' + prefix);
  await check('/', Buffer.from(index));
  for (const [name, bytes] of files) {
    if (name.startsWith('dil/')) await check('/' + name, bytes);
    else if (name !== 'ikarus/index.html') {
      const path = prefix + name.slice('ikarus/'.length);
      await check(path, bytes);
      await check(path, bytes, 'gzip');
    }
  }
  await check('/dil/renderer.js', gunzipSync(renderer), 'gzip');
}

export async function inspect(command, revision, env = process.env) {
  if (command === 'status') {
    if(process.platform==='darwin'){
      const {stdout}=await run('/bin/launchctl',['print',`gui/${process.getuid()}/local.ikarus`]);
      process.stdout.write(stdout.split('\n').filter(line=>/^\s*(state|pid|runs|last exit code) = /.test(line)).join('\n')+'\n');return;
    }
    const {stdout} = await run('/usr/bin/systemctl', ['show', ...units, '--property=Id,ActiveState,SubState,MemoryCurrent,CPUUsageNSec']);
    process.stdout.write(stdout); return;
  }
  if (command === 'doctor') {
    // The viewer's own settings name its address, so a sending host gives IKARUS_ORIGIN and the viewer host needs none.
    const url=new URL('/api/version',configuration(env).origin);
    const response = await fetch(url, {signal: AbortSignal.timeout(5000),redirect:'error'});
    let body='';for await(const chunk of response.body){body+=Buffer.from(chunk).toString('utf8');if(Buffer.byteLength(body)>1024)throw Error('Version response limit');}
    const value = JSON.parse(body);
    if (!response.ok || value?.integrity !== true || typeof value.revision !== 'string' || !/^[a-f0-9]{40}$/.test(value.revision)) throw Error('Viewer health, content or integrity mismatch');
    if (revision === '--embedded') await checkEmbedded(url.origin, value);
    else {
      const expected = await releaseManifest(fileURLToPath(new URL('./', import.meta.url)), revision);
      if (value.content !== expected.content) throw Error('Viewer health, content or integrity mismatch');
    }
    process.stdout.write('Ikarus viewer health, runtime content and integrity match\n'); return;
  }
  throw Error('Unsupported read');
}

// The role passes its install root, so no layout is written here.
const installRoot = (root = process.env.IKARUS_ROOT) => { if (!root || !isAbsolute(root) || normalize(root) !== root) throw Error('IKARUS_ROOT must be a normal absolute path'); return root; };

const entry = process.argv[1] ? await realpath(process.argv[1]).catch(() => '') : '';
if (entry === fileURLToPath(import.meta.url)) {
  try {
    const [command, revision] = process.argv.slice(2);
    if (['status', 'doctor'].includes(command)) await inspect(command, revision);
    else if (command === 'activate') await activate(installRoot(), revision);
    else if (command === 'rollback') await rollback(installRoot());
    else throw Error('Unsupported operation');
  } catch { process.stderr.write('Ikarus operation failed; inspect the documented prerequisites\n'); process.exitCode = 1; }
}
