// Ikarus page, Demo mode: an invented fleet with a random driver. It shows what the picture can do.
// Nothing here comes from the feed, and nothing here proves the feed or the live picture.
import {createWorld} from './sim.mjs';
import {addPlatform} from './platform.mjs';
import {floor, max} from './gl.mjs';

export const DEMO_TAG = 'invented data, not the live fleet';
const PROJECTS = [['atlas', 12, 7, 410], ['harbor', 8, 3, 75], ['lumen', 10, 6, 200], ['quill', 5, 1, 30], ['tundra', 9, 4, 8]];
// Six invented computers, two of them with agents. They go through the same block as the live ones, docs/ikarus-live-data.md describes it.
const HOSTS = [{id: 'laptop', label: 'Laptop', role: 'sender'}, {id: 'pine', label: 'Pine', role: 'viewer'}];
const COMPUTERS = [['laptop', 'Laptop', 24, 58], ['pine', 'Pine', 41, 16], ['oak', 'Oak', 3, 21], ['elm', 'Elm', null, null], ['birch', 'Birch', 5, 10], ['willow', 'Willow', 72, 12]];
const JOBS = ['passed', 'failed', 'running', 'running', 'queued'], EVENTS = ['run started', 'push', 'run passed', 'pull request', 'run failed', 'merge'], SEND = 9;
const AGENTS = [['atlas', 'laptop', 'claude', 1], ['atlas', 'laptop', 'codex'], ['atlas', 'laptop', 'claude'], ['atlas', 'laptop', 'codex'], ['harbor', 'laptop', 'claude', 1], ['harbor', 'laptop', 'codex'], ['harbor', 'laptop', 'claude'],
  ['lumen', 'laptop', 'codex'], ['lumen', 'laptop', 'claude'], ['quill', 'laptop', 'claude'], ['tundra', 'pine', 'claude', 1], ['tundra', 'pine', 'codex'], ['tundra', 'pine', 'claude'], ['lumen', 'pine', 'codex']];

export function demoWorld(opts, clock = Date.now) {
  const W = createWorld(opts); addPlatform(W, clock, id => W.agents.find(a => a.id === id && a.state !== 'gone')); W.epoch = clock() / 1000;
  // One send in two carries an event of an agent, the next one an event that belongs to nobody.
  let sends = 0, nextSend = 0;
  function send() { const now = clock(), iso = ms => new Date(ms).toISOString(), n = sends++, up = {state: 'up', sampledAt: iso(now - 4000)}; nextSend = W.t + SEND;
    W.setPlatform({sampledAt: iso(now), platform: {services: [{id: 'github', ...up}], ci: {computer: 'willow', ...up, jobs: JOBS.map((state, i) => ({id: String(i), state}))},
      computers: COMPUTERS.map(([id, label, cpu, memory]) => ({id, label, cpu, memory, ...(cpu === null ? {state: 'unknown', sampledAt: null} : up)})),
      events: n ? [{id: 'demo:' + n, kind: EVENTS[n % EVENTS.length], at: iso(now), session: n % 2 ? 'a' + n % AGENTS.length : null}] : []}}); }
  send(); W.setMachines(HOSTS, W.computers);
  const {rnd, launch, setState, finish, moreWork, harvest, stop, birth, workersOf} = W, pick = a => a[floor(rnd() * a.length)];
  const projects = new Map(PROJECTS.map(([name, total, done, tick]) => [name, W.addProject({id: '#p:' + name, name, total, done, tick})]));
  AGENTS.forEach(([p, m, tool, lead], i) => { const P = projects.get(p), a = W.addAgent({id: 'a' + i, name: '', project: P, machine: W.machines.find(x => x.id === m), tool, lead, progress: .1 + rnd() * .75});
    Object.assign(a, {stateT: 4 + rnd() * 20, next: rnd() * 2, rate: lead ? .12 : .12 + rnd() * .13, ticket: lead ? 0 : ++P.tick}); a.name = lead ? p + '-lead' : p + '-' + a.ticket; });
  for (const a of W.agents) { a.boss = a.lead ? null : W.agents.find(x => x.lead && x.project === a.project) || null; a.rateNow = a.rate; }
  W.relink();

  function askModel(a) { const hub = a.tool === 'claude' ? W.hubs.claude : W.hubs.gpt, tok = (.4 + rnd() * 3.4).toFixed(1);
    launch(a, hub, 'model', 'ask ' + hub.name + ' · ' + tok + 'k tokens', {noReturn: true, onArrive() { W.pending.push({at: W.t + .5 + rnd() * 1.8, fn() { launch(hub, a, 'model', 'answer · ' + floor(120 + rnd() * 900) + ' tokens', {reply: true}); }}); }}); }
  function act(a) {
    const r = rnd(), L = W.local(a);
    if (a.lead) { const ws = workersOf(a);
      if (r < .5 && ws.length) launch(a, pick(ws), 'talk', 'message · worker'); else if (r < .72) askModel(a); else if (r < .88) launch(a, L, 'files', 'read · notes'); else launch(a, W.hubs.github, 'world', 'review · GitHub');
      return; }
    if (r < .24) launch(a, L, 'files', pick(['edit · code file', 'edit · test file', 'edit · config', 'write · notes']));
    else if (r < .46) launch(a, L, 'files', pick(['read · code file', 'read · docs', 'read · log']));
    else if (r < .68) launch(a, L, 'run', pick(['run · tests', 'run · git', 'run · build', 'run · lint']));
    else if (r < .81) askModel(a);
    else if (r < .88) { if (a.boss) launch(a, a.boss, 'talk', 'message · manager'); else launch(a, W.hubs.you, 'talk', 'report · you'); }
    else if (r < .92) launch(a, W.hubs.web, 'world', pick(['search · web', 'fetch · page']));
    else if (r < .96) launch(a, W.hubs.github, 'world', pick(['push · GitHub', 'comment · GitHub']));
    else launch(a, W.hubs.vault, 'files', pick(['read · vault note', 'write · vault note']));
    // overage: the task was done, then more work came. An extra round is shorter than the task.
    if (a.busy) return;
    if (a.over) { a.overP += .05 + rnd() * .05; if (a.overP >= 1) finish(a); } else { a.progress += .014 + rnd() * .014; if (a.progress >= 1) finish(a); }
  }
  function nextState(a) {
    if (a.state === 'wait') { a.stateT = 99; if (!a.resolving) { a.resolving = true;
        launch(W.hubs.you, a, 'you', {question: 'answer · you', approval: 'approve · you', stuck: 'nudge · you', failed: 'retry · you'}[a.why], {hero: true, onArrive() { a.resolving = false; if (a.state === 'wait') setState(a, 'work'); }}); } return; }
    if (a.state === 'done') { a.stateT = 99; if (a.busy) return; if (a.over < 2 && rnd() < (a.over ? .25 : .42)) moreWork(a); else harvest(a); return; }
    if (a.state === 'harvest' || a.state === 'gone') { a.stateT = 1e9; return; }
    if (a.busy) { a.stateT = 3; return; }
    if (a.state === 'work') { const r = rnd(), need = W.needs().length;
      if (r < .13 && need < 3 && W.t - W.lastNeed > 5) { const why = pick(['question', 'question', 'approval', 'approval', 'approval', 'stuck', 'failed']); setState(a, 'wait', why); W.lastNeed = W.t;
        if (why === 'question' || why === 'approval') launch(a, W.hubs.you, 'you', why + ' · you', {hero: true}); else W.fx.push({type: 'fail', o: a, kc: 'you', t0: W.t, life: 1.2}); return; }
      if (r > .985 && !a.over && a.progress < .6) { stop(a); return; }
      if (r < .72) { setState(a, 'think'); askModel(a); return; }
      setState(a, 'idle'); return; }
    setState(a, 'work');
  }
  // an agent that ended comes back with the next ticket of its project
  W.onGone = a => W.pending.push({at: W.t + 5 + rnd() * 5, fn() { birth(a); }});
  W.drive = dt => { if (W.t >= nextSend) send();
    for (const a of W.agents) { a.stateT -= dt; if (a.stateT <= 0) nextState(a); if (a.rateNow > 0) { a.next -= dt; if (a.next <= 0) { act(a); a.next = -Math.log(1 - rnd()) / a.rateNow; } } }
    for (const l of W.leads) { const ws = workersOf(l); l.progress = ws.reduce((s, w) => s + w.progress, 0) / max(1, ws.length); }
  };
  return W;
}
