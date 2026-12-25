import {readFile, realpath} from 'node:fs/promises';
import {createHash} from 'node:crypto';
import {fileURLToPath} from 'node:url';
import {join, resolve, sep} from 'node:path';

export const runtimeFiles = ['activity.mjs','app.mjs','board.mjs','camera.mjs','card.mjs','child-procs.mjs','cloud.mjs','collect.mjs','decisions-api.mjs','decisions-form.mjs','decisions-keys.mjs','decisions-md.mjs','decisions-view.mjs','decisions.css','decisions.mjs','demo.mjs','draw.mjs','facts.mjs','fling.mjs','frames.mjs','gl.mjs','icons.mjs','labels.mjs','pick.mjs','platform.mjs',
  'index.html','live-state.mjs','manage.mjs','metadata.mjs','native-children.mjs','native-reader.mjs','progress-cache.mjs','progress-history.mjs','progress-merge.mjs','progress.mjs',
  'receive.mjs','release.mjs','rings.mjs','routes.mjs','send.mjs','server.mjs','sheets.mjs','sim.mjs','snapshot.mjs','source-bots.mjs','source.mjs','style.css','sender.sh','theme.mjs','token-discovery.mjs','token-reader.mjs','ui-state.mjs','ui.mjs','world-text.mjs','world.mjs'];

const SAFE_NAME = /^[a-zA-Z0-9][a-zA-Z0-9._-]{0,127}$/;

export async function releaseManifest(directory, revision) {
  if (!/^[a-f0-9]{40}$/.test(revision)) throw Error('Full Git revision required');
  const files = {};
  for (const name of runtimeFiles) files[name] = createHash('sha256').update(await readFile(join(directory, name))).digest('hex');
  return {revision, files,content:createHash('sha256').update(JSON.stringify(files)).digest('hex')};
}

export async function releaseVersion(directory) {
  try {
    const expected = JSON.parse(await readFile(join(directory, 'MANIFEST.json'), 'utf8'));
    const revision = (await readFile(join(directory, 'REVISION'), 'utf8')).trim();
    const actual = await releaseManifest(directory, revision);
    return {revision, content:actual.content,integrity: expected.revision === revision && runtimeFiles.every(name => expected.files?.[name] === actual.files[name])};
  } catch { return {revision: 'unreleased', integrity: false}; }
}

// Verify a previously installed release against its own MANIFEST.json file list so rollback succeeds after a file-adding release.
export async function verifyStoredRelease(directory) {
  try {
    const root = await realpath(directory);
    const expected = JSON.parse(await readFile(join(root, 'MANIFEST.json'), 'utf8'));
    const revision = (await readFile(join(root, 'REVISION'), 'utf8')).trim();
    if (!/^[a-f0-9]{40}$/.test(revision) || expected.revision !== revision) return {revision: 'unreleased', integrity: false};
    if (!expected.files || typeof expected.files !== 'object' || Array.isArray(expected.files)) return {revision, integrity: false};
    const names = Object.keys(expected.files);
    if (!names.length || !names.includes('server.mjs') || !names.includes('manage.mjs')) return {revision, integrity: false};
    const files = {};
    for (const name of names) {
      if (!SAFE_NAME.test(name) || name === 'MANIFEST.json' || name === 'REVISION') return {revision, integrity: false};
      const target = join(root, name), actualPath = await realpath(target);
      if (actualPath !== resolve(target) || !actualPath.startsWith(root + sep)) return {revision, integrity: false};
      files[name] = createHash('sha256').update(await readFile(actualPath)).digest('hex');
      if (files[name] !== expected.files[name]) return {revision, integrity: false};
    }
    const content = createHash('sha256').update(JSON.stringify(files)).digest('hex');
    return {revision, content, integrity: expected.content === content};
  } catch { return {revision: 'unreleased', integrity: false}; }
}

const entry = process.argv[1] ? await realpath(process.argv[1]).catch(() => '') : '';
if (entry === fileURLToPath(import.meta.url)) {
  try { process.stdout.write(JSON.stringify(await releaseManifest(fileURLToPath(new URL('./', import.meta.url)), process.argv[2])) + '\n'); }
  catch { process.stderr.write('Cannot build release manifest\n'); process.exitCode = 1; }
}
