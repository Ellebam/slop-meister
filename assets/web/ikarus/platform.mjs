// Ikarus page: the computers, the outside services, our CI jobs and the GitHub events. Live and Demo hand in the same block, docs/ikarus-live-data.md describes it.
// Something is up only when the server says so and the page has seen it within the time below. Everything else is unknown, never healthy and never zero.
import {isHost} from './sim.mjs';

const COMPUTER_MS = 60000, SERVICE_MS = 120000, EVENT_MS = 60000, COMPUTERS = 33, JOBS = 50, EVENTS = 200, SEEN = 2000, STEP = .4, ID = 100;
const OUTSIDE = new Set(['claude', 'gpt', 'gemini', 'github', 'web']); // nothing else can be a service, so no block marks You or the Vault
const SIGNS = new Set(['queued', 'running', 'passed', 'failed']);
const WORDS = {'run started': 'CI started', 'run passed': 'CI passed', 'run failed': 'CI failed', 'run cancelled': 'CI cancelled', push: 'push', 'pull request': 'pull request', merge: 'merge'};
const list = (value, limit, ok = () => true) => Array.isArray(value) ? value.filter(v => v && typeof v === 'object' && ok(v)).slice(0, limit) : [];
const percent = value => typeof value === 'number' && value >= 0 && value <= 100 ? value : null;
const time = value => typeof value === 'string' ? Date.parse(value) : NaN;
const reading = v => ({up: v?.state === 'up', at: time(v?.sampledAt)});

// `clock` is the page's own clock and `agentOf` finds the agent of a session.
export function addPlatform(W, clock, agentOf) {
  let sent = NaN, got = 0, services = new Map(), ci = null; const seen = new Set();
  W.computers = []; W.ciHost = null;
  // The age counts on the clock of the server up to the moment of sending, and on the clock of the page from there. So a wrong clock on a phone changes nothing. A sample from the future is broken.
  const fresh = (r, limit) => { const before = sent - r.at; return r.up && before >= 0 && before + Math.max(0, clock() - got) <= limit; };
  W.setPlatform = state => { const block = state?.platform; if (!block || typeof block !== 'object') return;
    sent = time(state.sampledAt); got = clock(); const runner = W.ciHost;
    W.computers = list(block.computers, COMPUTERS, c => isHost(c.id)).map(c => ({id: c.id, label: c.label, ...reading(c), cpu: percent(c.cpu), memory: percent(c.memory)}));
    services = new Map(list(block.services, OUTSIDE.size, s => OUTSIDE.has(s.id)).map(s => [s.id, reading(s)]));
    ci = block.ci && typeof block.ci === 'object' ? {...reading(block.ci), jobs: list(block.ci.jobs, JOBS).map(j => j.state).filter(j => SIGNS.has(j))} : null;
    if (ci && !ci.jobs.length && !(Array.isArray(block.ci.jobs) && !block.ci.jobs.length)) ci.up = false; // a list without a readable job says nothing, so only an empty one is an idle CI
    W.ciHost = ci && typeof block.ci.computer === 'string' ? block.ci.computer : null;
    if (W.ciHost !== runner && W.onAdd) W.onAdd(null); // the computer that runs our CI has its own place
    let wait = 0; for (const e of list(block.events, EVENTS)) { if (typeof e.id !== 'string' || e.id.length > ID || typeof e.kind !== 'string' || !Object.hasOwn(WORDS, e.kind) || seen.has(e.id)) continue;
      seen.add(e.id); if (seen.size > SEEN) seen.delete(seen.values().next().value);
      const age = sent - time(e.at); if (!(age >= 0 && age <= EVENT_MS)) continue;
      W.pending.push({at: W.t + wait, fn: () => show(e)}); wait += STEP; } };
  // The light of an event flies from the GitHub block to its worker. Without a worker it is a short note at the block.
  function show(e) { const from = W.hubs.github, to = typeof e.session === 'string' ? agentOf(e.session) : null, label = WORDS[e.kind] + ' · GitHub';
    if (to && !to.hidden && W.launch(from, to, 'world', label, {hero: true, noReturn: true})) return;
    W.fx.push({type: 'note', o: from, kc: 'world', t0: W.t, life: 2.4, label: WORDS[e.kind], top: true}); }
  // The metrics of a computer, or null when it sends none.
  W.load = m => { const c = W.computers.find(x => x.id === m.id); return c ? {up: c.cpu !== null && c.memory !== null && fresh(c, COMPUTER_MS), cpu: c.cpu, memory: c.memory} : null; };
  // unknown, up or, for something that nobody measures, an empty word. A computer without metrics follows the feed of its agents.
  W.health = o => { if (o.type === 'machine') { const load = W.load(o), feed = W.link !== false && o.feed && o.feed.status !== 'unavailable'; return (load ? load.up : feed) ? 'up' : 'unknown'; }
    const s = o.type === 'hub' && services.get(o.key); return s ? fresh(s, SERVICE_MS) ? 'up' : 'unknown' : ''; };
  // The CI jobs of the computer that runs them: null on any other computer, 'unknown' without a fresh list.
  W.ciJobs = m => !ci || m.id !== W.ciHost ? null : fresh(ci, SERVICE_MS) ? ci.jobs : 'unknown';
}
