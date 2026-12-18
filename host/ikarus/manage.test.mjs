import test from 'node:test';
import assert from 'node:assert/strict';
import {mkdtemp, mkdir, writeFile, readFile, readlink, symlink, rm, copyFile, realpath} from 'node:fs/promises';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {activate, rollback, inspect} from './manage.mjs';
import {runtimeFiles, releaseManifest, releaseVersion, verifyStoredRelease} from './release.mjs';
import {createHash} from 'node:crypto';
import {assets} from './server.mjs';
import {fileURLToPath} from 'node:url';
import http from 'node:http';
import {once} from 'node:events';
import {gzipSync} from 'node:zlib';
import {startIkarus} from './decisions-board.fixture.mjs';

test('managed release activation preserves the old release and refuses path substitution', async () => {
  const root = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-release-')));
  const old = 'a'.repeat(40), next = 'b'.repeat(40);
  try {
    for(const [name] of assets.values())assert.ok(runtimeFiles.includes(name),`Unchecked served file: ${name}`);
    for (const revision of [old, next]) {
      await mkdir(join(root, 'releases', revision), {recursive: true});
      await writeFile(join(root, 'releases', revision, 'REVISION'), revision + '\n');
      for (const name of runtimeFiles) await copyFile(new URL(name, import.meta.url), join(root, 'releases', revision, name));
      await writeFile(join(root, 'releases', revision, 'MANIFEST.json'), JSON.stringify(await releaseManifest(join(root, 'releases', revision), revision)));
    }
    const poc = join(root, 'poc.service'); await writeFile(poc, 'Synthetic unchanged PoC unit');
    await activate(root, old); await activate(root, next);
    assert.equal(await readlink(join(root, 'current')), join(root, 'releases', next));
    assert.equal(await readlink(join(root, 'previous')), join(root, 'releases', old));
    await activate(root, old);
    assert.equal(await readlink(join(root, 'current')), join(root, 'releases', old));
    assert.equal(await readFile(poc, 'utf8'), 'Synthetic unchanged PoC unit');
    await assert.rejects(activate(root, '../outside'), /Full Git revision required/);
    const malicious = 'c'.repeat(40); await symlink(join(root, 'releases', old), join(root, 'releases', malicious));
    await assert.rejects(activate(root, malicious), /Release provenance mismatch/);
    await writeFile(join(root, 'releases', next, 'world.mjs'), '// changed after review');
    assert.equal((await releaseVersion(join(root, 'releases', next))).integrity, false);
    await assert.rejects(activate(root, next), /Release checksum mismatch/);
  } finally { await rm(root, {recursive: true}); }
});

test('rollback succeeds across a file-adding release and still rejects tampered previous releases', async () => {
  const root = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-rollback-')));
  const older = 'c'.repeat(40), newer = 'd'.repeat(40);
  try {
    // Build an older release missing one newer file (e.g., decisions.mjs) with its own valid MANIFEST.json.
    const olderDir = join(root, 'releases', older), newerDir = join(root, 'releases', newer);
    await mkdir(olderDir, {recursive: true}); await mkdir(newerDir, {recursive: true});
    await writeFile(join(olderDir, 'REVISION'), older + '\n');
    const olderNames = runtimeFiles.filter(name => name !== 'decisions.mjs');
    const olderFiles = {};
    for (const name of olderNames) {
      await copyFile(new URL(name, import.meta.url), join(olderDir, name));
      olderFiles[name] = createHash('sha256').update(await readFile(join(olderDir, name))).digest('hex');
    }
    const olderManifest = {revision: older, files: olderFiles, content: createHash('sha256').update(JSON.stringify(olderFiles)).digest('hex')};
    await writeFile(join(olderDir, 'MANIFEST.json'), JSON.stringify(olderManifest));
    await writeFile(join(newerDir, 'REVISION'), newer + '\n');
    for (const name of runtimeFiles) await copyFile(new URL(name, import.meta.url), join(newerDir, name));
    await writeFile(join(newerDir, 'MANIFEST.json'), JSON.stringify(await releaseManifest(newerDir, newer)));
    await symlink(olderDir, join(root, 'previous'));
    await symlink(newerDir, join(root, 'current'));
    // Forward releaseVersion rejects the older release (missing decisions.mjs), while rollback verifies against the older manifest.
    assert.equal((await releaseVersion(olderDir)).integrity, false);
    assert.equal((await verifyStoredRelease(olderDir)).integrity, true);
    await rollback(root);
    assert.equal(await readlink(join(root, 'current')), olderDir);
    assert.equal(await readlink(join(root, 'previous')), newerDir);
    // Tampering with a file inside the older release still causes rollback to refuse.
    await symlink(olderDir, join(root, '.prev-tmp'));
    await writeFile(join(olderDir, 'server.mjs'), '// tampered');
    assert.equal((await verifyStoredRelease(olderDir)).integrity, false);
    await assert.rejects(activate(root, older, {rollback: true}), /Release checksum mismatch/);
  } finally { await rm(root, {recursive: true}); }
});

test('doctor compares deployed runtime content across unrelated commits and rejects changed bytes',async t=>{
  const revision='a'.repeat(40),manifest=await releaseManifest(fileURLToPath(new URL('./',import.meta.url)),revision);
  assert.ok(runtimeFiles.includes('progress-history.mjs') && runtimeFiles.includes('progress-merge.mjs'));
  assert.ok(manifest.files['progress-history.mjs'] && manifest.files['progress-merge.mjs']);
  const remote={revision:'b'.repeat(40),integrity:true,content:manifest.content};
  const asked=[];t.mock.method(globalThis,'fetch',async url=>{asked.push(String(url));return new Response(JSON.stringify(remote));});
  await inspect('doctor',revision,{});
  await inspect('doctor',revision,{IKARUS_ORIGIN:'https://viewer.example.test:8444'});
  assert.deepEqual(asked,['http://127.0.0.1:8790/api/version','https://viewer.example.test:8444/api/version']);
  await assert.rejects(inspect('doctor',revision,{IKARUS_ORIGIN:'http://viewer.example.test'}),/Hosting requires HTTPS/);
  remote.content='0'.repeat(64);await assert.rejects(inspect('doctor',revision),/content or integrity mismatch/);
  remote.content=manifest.content;remote.integrity=false;await assert.rejects(inspect('doctor',revision),/content or integrity mismatch/);
});

test('embedded doctor checks the reviewed files even when the version claim looks right', async t => {
  const viewer = await startIkarus();
  t.after(() => viewer.stop());
  const version = await (await fetch(viewer.origin + '/api/version')).json();
  assert.equal(version.integrity, true);
  assert.match(version.content, /^[a-f0-9]{64}$/);
  assert.equal(version.revision, version.content.slice(0, 40));
  assert.ok(Number.isFinite(Date.parse(version.checkedAt)));
  await inspect('doctor', '--embedded', {IKARUS_PORT: new URL(viewer.origin).port});

  let claim = version, damage = '';
  const proxy = http.createServer((req, res) => {
    if (req.url === '/api/version') return res.end(JSON.stringify(claim));
    const encoding = req.headers['accept-encoding'];
    if (damage && req.url.endsWith('/app.mjs') && damage === encoding) {
      if (damage === 'gzip') res.setHeader('content-encoding', 'gzip');
      return res.end(damage === 'gzip' ? gzipSync('changed') : 'changed');
    }
    http.get(viewer.origin + req.url, {headers: {'accept-encoding': encoding}}, upstream => {
      res.writeHead(upstream.statusCode, upstream.headers);
      upstream.pipe(res);
    }).on('error', () => res.destroy());
  }).listen(0, '127.0.0.1');
  await once(proxy, 'listening');
  t.after(() => proxy.close());
  const check = () => inspect('doctor', '--embedded', {IKARUS_PORT: String(proxy.address().port)});
  await check();
  for (const change of [{revision: [version.revision]}, {content: '0'.repeat(64)}, {integrity: false}]) {
    claim = {...version, ...change};
    await assert.rejects(check, /integrity mismatch/);
  }
  claim = version;
  for (damage of ['identity', 'gzip']) await assert.rejects(check, /asset mismatch.*app\.mjs/);
});
