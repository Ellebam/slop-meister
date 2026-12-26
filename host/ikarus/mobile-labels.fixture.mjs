import {SNAPSHOT_VERSION} from './snapshot.mjs';

const PNG = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==', 'base64').toString('base64');

export function liveFixtures(now) {
  const macBots = ['Bobbin', 'Arlo', 'Emery', 'Bark', 'FERN', 'HAZEL', 'OAK', 'KELP'].map(name => ({
    id: 'mac:bot:' + name, host: 'mac', name, tool: 'Codex',
    role: name === 'Bobbin' ? 'dispatcher' : 'bot', status: 'connected', plot: 'bots',
    icon: PNG, ...(name === 'Bobbin' ? {} : {manager: 'Bobbin', managerHost: 'mac'}),
  }));
  const macSessions = [
    ...macBots,
    {id: 'mac:w-hollow-1', host: 'mac', name: 'hollow-1', tool: 'Antigravity', status: 'connected', plot: 'hollow', turn: 'open'},
    {id: 'mac:w-hollow-2', host: 'mac', name: 'hollow-2', tool: 'Claude Code', status: 'connected', plot: 'hollow', turn: 'ended'},
    {id: 'mac:w-meadow-1', host: 'mac', name: 'meadow-1', tool: 'Codex', status: 'connected', plot: 'meadow', turn: 'open', mode: 'freeform', todoDone: 3, todoTotal: 4},
    {id: 'mac:w-self-1', host: 'mac', name: 'self-check', tool: 'Claude Code', status: 'connected', plot: 'self', turn: 'open'},
    {id: 'mac:w-unk-1', host: 'mac', name: 'lost-1', tool: 'Claude Code', status: 'orphaned', plot: 'unknown'},
    {id: 'mac:w-unk-2', host: 'mac', name: 'lost-2', tool: 'Claude Code', status: 'orphaned'},
    {id: 'mac:w-faded-1', host: 'mac', name: 'old-clover', tool: 'Codex', status: 'orphaned', plot: 'clover'},
  ];
  const spruceSessions = [
    {id: 'spruce:bot:Cedar', host: 'spruce', name: 'Cedar', tool: 'Codex', role: 'bot', status: 'connected', plot: 'bots', icon: PNG, manager: 'Bobbin', managerHost: 'mac'},
    {id: 'spruce:w-hollow-3', host: 'spruce', name: 'hollow-3', tool: 'Codex', status: 'connected', plot: 'hollow', turn: 'open'},
  ];
  const hostMeta = id => ({id, status: 'live', sampledAt: new Date(now).toISOString(), sources: {terminals: true, runs: true, inbox: true}});
  return {
    mac: {version: SNAPSHOT_VERSION, epoch: 'mac', sequence: 0, aliases: {}, contexts: [], events: [], sessions: macSessions, host: hostMeta('mac')},
    spruce: {version: SNAPSHOT_VERSION, epoch: 'spruce', sequence: 0, aliases: {}, contexts: [], events: [], sessions: spruceSessions, host: hostMeta('spruce')},
  };
}

// The clock runs here and not in the page, so a page that hangs cannot hold it.
const within = (work, ms, late) => { let timer; return Promise.race([work, new Promise((done, fail) => { timer = setTimeout(() => late(done, fail), ms); })]).finally(() => clearTimeout(timer)); };

// One picture moves the page by at most 0.1 s, however long it takes to draw, so a slow machine needs the same pictures and more time. This wait gives up only when both are used up: `timeout` and `pictures`. A page that draws almost nothing fails at `end`.
export function waitDrawn(page, done, arg = null, {timeout = 15000, pictures = 60, end = 150000} = {}) {
  const frames = () => page.evaluate(() => window.__ikarus.frames), began = performance.now();
  const wait = async () => {
    for (const from = await frames(); ;) {
      try { return await page.waitForFunction(done, arg, {timeout}); } catch (error) {
        if (error.name !== 'TimeoutError') throw error;
        const drawn = await frames() - from;
        if (drawn >= pictures) throw new Error(`not done after ${drawn} pictures in ${((performance.now() - began) / 1000).toFixed(0)} s`, {cause: error});
      }
    }
  };
  return within(wait(), end, (_, fail) => fail(new Error(`fewer than ${pictures} pictures and not done in ${end / 1000} s`)));
}

// The page draws its labels less often than it moves the camera, and a label can still change its place in the next picture.
export async function waitSettled(page, label, {minDist = 0, maxDist = 1e9} = {}) {
  try {
    await waitDrawn(page, ({minDist, maxDist}) => {
      const {cam, placed, W} = window.__ikarus, last = window.lastPicture;
      if (last?.id === placed[0]) return false;
      const names = new Set([...W.projects.map(o => o.name.toUpperCase()), ...Object.values(W.hubs).map(o => o.name)]);
      const camera = ['yaw', 'pitch', 'dist', 'tx', 'ty', 'tz', 'ox', 'oy'].map(k => cam[k].toFixed(3)).join(' ');
      const labels = placed.filter(r => names.has(r[4])).map(r => `${r[4]} ${r.slice(0, 4).map(Math.round)}`).join(', ');
      window.lastPicture = {id: placed[0], camera, labels, before: last && {camera: last.camera, labels: last.labels}};
      return cam.dist > minDist && cam.dist < maxDist && last?.camera === camera && last.labels === labels;
    }, {minDist, maxDist});
  } catch (error) {
    const last = await within(page.evaluate(() => window.lastPicture), 5000, done => done('the page does not answer'));
    throw new Error(`${label}: camera or labels did not settle, ${error.message}, last two pictures: ${JSON.stringify(last)}`, {cause: error});
  }
}
