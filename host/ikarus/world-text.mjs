// Pure formatting, lookup tables and text helpers for the live Ikarus world.
import {planetName} from './sim.mjs';

export const STAGES = ['resume', 'frame', 'answer', 'plan-review', 'implement', 'proof', 'test-guide', 'tester', 'ship', 'diff-review', 'fix-pass', 'accept', 'finalize'];
export const DONE = STAGES.indexOf('accept');
export const ACT = {command: ['run', 'local', 'command'], 'file read': ['files', 'local', 'read · file'], 'file edit': ['files', 'local', 'edit · file'],
  'vault read': ['files', 'vault', 'read · vault note'], 'vault edit': ['files', 'vault', 'edit · vault note'], 'external tool': ['world', 'web', 'external tool'],
  subagent: ['run', 'local', 'subagent'], tool: ['run', 'local', 'tool']};
export const STEP = {merge: ['world', 'github', 'merge · GitHub'], 'pull request': ['world', 'github', 'pull request · GitHub'], push: ['world', 'github', 'push · GitHub'],
  'remove worktree': ['run', 'local', 'remove · worktree'], 'delete branch': ['run', 'local', 'delete · branch'], 'vault commit': ['files', 'vault', 'commit · vault']};
export const FILE = {code: 'code file', test: 'test file', document: 'document', config: 'config file', data: 'data file', image: 'image'};
export const TALK = {launch: 'launch', message: 'message', dispatch: 'dispatch', 'plan answer': 'plan answer', 'pull request': 'pull request · message', finished: 'finished', request: 'question'};
export const TOOL = {'Claude Code': 'claude', Codex: 'codex', Antigravity: 'antigravity'};
export const STATUS = {stale: 'no fresh data', disconnected: 'disconnected', orphaned: 'orphaned'};
export const NEED = {answer: 'plan', accept: 'accept'};
const TOKEN_TOTAL_LIMIT = 1e12, TOKEN_TOOLS = ['claude', 'codex', 'antigravity'];
export const tokenUseOf = value => {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return null;
  const out = {};
  for (const key of TOKEN_TOOLS) if (Number.isSafeInteger(value[key]) && value[key] > 0 && value[key] <= TOKEN_TOTAL_LIMIT) out[key] = value[key];
  return Object.keys(out).length ? out : null;
};

// A total counts the sessions on the Board that have a known bar. Managers, sessions that wait for their start and ended sessions stay out.
export const counts = a => !a.hidden && !a.faded && a.state !== 'gone' && !a.lead && typeof a.own === 'number';
// The plain average of the sessions that count. null when none counts.
export const total = list => { const known = list.filter(counts); return known.length ? known.reduce((sum, a) => sum + a.own, 0) / known.length : null; };
export const span = s => s < 60 ? 'under 1 min' : s < 3600 ? Math.floor(s / 60) + ' min' : Math.floor(s / 3600) + ' h ' + String(Math.floor(s % 3600 / 60)).padStart(2, '0') + ' min';

export function addWorldText(W, {clock, getHostsLive}) {
  const hm = seconds => { const d = new Date(seconds * 1000), day = d.toDateString() === new Date(clock()).toDateString() ? '' : d.toLocaleDateString('en-GB', {day: 'numeric', month: 'short'}) + ' ';
    return day + String(d.getHours()).padStart(2, '0') + ':' + String(d.getMinutes()).padStart(2, '0'); };
  const open = a => STAGES.indexOf(a.stage) < DONE;
  const projectName = key => key === null ? 'private project' : key === '' ? 'no repository' : planetName(key);

  W.projProgress = p => total(W.agents.filter(a => a.project === p));
  W.groupProgress = total;
  W.fleetProgress = () => total(W.agents);
  W.busy = () => W.agents.filter(a => !a.faded && (a.state === 'work' || a.state === 'think')).length;
  W.needs = () => W.agents.filter(a => !a.faded && a.state === 'wait');
  W.countText = list => { const on = list.filter(a => !a.hidden && !a.faded && a.state !== 'gone'), n = test => on.filter(test).length;
    const finished = n(a => counts(a) && !open(a)), managers = n(a => a.lead), unknown = n(a => !a.lead && !counts(a) && a.mode !== 'freeform');
    return [finished && finished + ' finished', managers && managers + (managers === 1 ? ' manager' : ' managers'), unknown && unknown + ' unknown'].filter(Boolean).join(', '); };
  W.projText = p => { const words = W.countText(W.agents.filter(a => a.project === p)); return p.total + (p.total === 1 ? ' session' : ' sessions') + (words ? ', ' + words : ''); };
  W.since = at => at ? span(Math.max(0, clock() / 1000 - at)) : 'unknown';
  // A bot shows its repositories only, and a session without a recorded step says no more than that.
  W.metaText = a => {
    const step = a.bot || !W.link ? [] : a.stage ? [(a.lead ? 'own ' : '') + a.stage, a.stepAt && W.since(a.stepAt) + ' in step'] : a.mode === 'freeform' ? ['freeform', a.startAt && W.since(a.startAt)] : [];
    return [...step, (a.repos || []).map(planetName).join(', ')].filter(Boolean).join(' · ');
  };
  W.projRepos = p => [...new Set(W.agents.filter(a => a.project === p).flatMap(a => a.repos || []))].map(planetName).sort();
  // A host without a fresh snapshot reads unknown, never as a host without work.
  W.hostText = m => !W.link || !m.feed || m.feed.status === 'unavailable' ? 'host unknown' : m.feed.status + ' · progress ' + (m.progress === 'kept' ? 'kept from the last reading' : m.progress);
  W.doneToday = () => { const midnight = new Date(clock()); midnight.setHours(0, 0, 0, 0);
    const hosts = W.hosts.map(m => ({m, status: !W.link || !m.feed || m.feed.status === 'unavailable' ? 'unknown' : m.finished?.status ?? 'unavailable'}));
    const tasks = hosts.filter(h => h.status === 'read').flatMap(h => h.m.finished.tasks.filter(t => t.end * 1000 >= midnight.getTime() && t.end * 1000 <= clock()).map(t => ({...t, machine: h.m})))
      .sort((a, b) => a.end - b.end);
    return {hosts, tasks, complete: hosts.every(h => h.status === 'read')}; };
  W.doneHost = (h, tasks) => h.m.name + ' · ' + (h.status === 'unknown' ? 'host unknown' : h.status !== 'read' ? 'history ' + h.status :
    tasks.filter(t => t.machine === h.m).length + ' docked');
  W.doneText = t => [t.tool, t.machine.name, projectName(t.project), hm(t.start) + ' to ' + hm(t.end), (t.earlier ? 'at least ' : '') + span(t.seconds) + ' worked',
    t.earlier && 'started earlier'].filter(Boolean).join(' · ');
  W.doneSums = ({tasks, complete}) => { const sums = new Map();
    for (const t of tasks) { const key = t.project, sum = sums.get(key) ?? {n: 0, seconds: 0, earlier: false}; sums.set(key, {n: sum.n + 1, seconds: sum.seconds + t.seconds, earlier: sum.earlier || t.earlier}); }
    return [...sums].map(([project, sum]) => projectName(project) + ' · ' + sum.n + (sum.n === 1 ? ' task' : ' tasks') + ' · ' + (!complete || sum.earlier ? 'at least ' : '') + span(sum.seconds)); };
  W.waveText = lead => { const workers = W.workersOf(lead).filter(a => !a.faded), unknown = workers.filter(a => typeof a.own !== 'number' && a.mode !== 'freeform').length,
      stopped = workers.filter(a => a.status === 'connected' && a.live !== 'working' && (a.turn === 'ended' || a.turn === 'asks') && a.stage && open(a)).length;
    return [unknown && unknown + ' unknown', stopped && stopped + ' stopped before acceptance', lead.state === 'wait' && 'manager needs you'].filter(Boolean).join(' · '); };
  // Mode badge (#world) already displays Live / Reconnecting / Demo, so #tag omits the duplicate prefix.
  W.tag = () => { if (W.full) return 'open on too many pages · tap to go on here'; if (!W.link) return 'no connection to the feed'; if (!W.hasState) return 'no host has sent yet'; const apm = W.apm(); return getHostsLive() + ' of ' + W.hosts.length + ' hosts · ' + (apm === 0 ? 'quiet' : apm + ' / min'); };
}
