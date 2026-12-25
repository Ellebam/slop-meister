import {execFileSync, spawn} from 'node:child_process';
import {mkdtemp, readFile, rename, rm, writeFile} from 'node:fs/promises';
import {once} from 'node:events';
import {createInterface} from 'node:readline';
import {setTimeout as delay} from 'node:timers/promises';
import {fileURLToPath} from 'node:url';
import {join} from 'node:path';
import {publishSnapshot} from '../../host/ikarus/snapshot.mjs';

const root = fileURLToPath(new URL('../../', import.meta.url));
export const slop = process.env.IKARUS_TEST_BINARY ?? join(root, 'target/debug/slop');
if (!process.env.IKARUS_TEST_BINARY) {
  // On a fresh Linux runner, parallel test files start rustup before Cargo can take its build lock.
  const [command, ...args] = process.platform === 'linux' ? ['flock', 'rust-toolchain.toml', 'cargo'] : ['cargo'];
  execFileSync(command, [...args, 'build', '--locked', '-p', 'slop'], {cwd: root, stdio: 'inherit'});
}

export async function viewer(directory, live, config, port = 0) {
  const child = spawn(slop, ['serve', 'ikarus', '--port', String(port)], {
    env: {IKARUS_HOST: live.viewer, IKARUS_SENDERS: live.names.slice(0, -1).join(','),
      IKARUS_STATE_DIR: directory, IKARUS_LABELS: JSON.stringify(live.labels),
      IKARUS_COLOURS: JSON.stringify(config.colours ?? {}), IKARUS_OVERSEES: JSON.stringify(config.oversees ?? {}),
      IKARUS_BOARD_ORIGIN: config.board ?? '', ...config.planets && {IKARUS_PLANETS: JSON.stringify(config.planets)}},
    stdio: ['ignore', 'pipe', 'inherit'],
  });
  const exited = once(child, 'exit');
  const stop = async () => { if (child.exitCode === null && !child.signalCode) child.kill(); await exited; };
  const lines = createInterface({input: child.stdout});
  const first = await Promise.race([once(lines, 'line'), exited]);
  lines.close();
  const match = /^Ikarus viewer started on (http:\/\/127\.0\.0\.1:\d+)$/.exec(first[0]);
  if (!match) { await stop(); throw Error('Embedded viewer did not start'); }
  config.origin = match[1]; config.host = new URL(config.origin).host;
  async function sync() {
    await live.read(directory);
    const expected = live.value();
    for (let n = 0; n < 100; n++) {
      const current = await (await fetch(config.origin + '/api/state')).json();
      if (expected.hosts.every((h, i) => h.status === current.hosts[i].status && h.sampledAt === current.hosts[i].sampledAt) &&
          current.sessions.length === expected.sessions.length) return;
      await delay(50);
    }
    throw Error('Embedded viewer did not apply the published snapshots');
  }
  return {sync, stop};
}

// The Node writer drops the state of Orca and the bot id, which the Rust collector sends. This puts them back for the page tests. The viewer reads each sequence once, so it must never see the file without them.
export async function publish(directory, snapshot) {
  const draft = await mkdtemp(join(directory, '.state-')), name = snapshot.host.id + '.json', file = join(draft, name);
  try {
    await publishSnapshot(draft, snapshot);
    const value = JSON.parse(await readFile(file, 'utf8')), given = new Map(snapshot.sessions.map(s => [s.id, s]));
    for (const session of value.sessions) for (const key of ['state', 'botId']) if (given.get(session.id)?.[key]) session[key] = given.get(session.id)[key];
    await writeFile(file, JSON.stringify(value)); await rename(file, join(directory, name));
  } finally { await rm(draft, {recursive: true}); }
}
