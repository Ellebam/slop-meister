// Pure formatting and text helpers for the live Ikarus world.
export const STAGES = ['resume', 'frame', 'answer', 'plan-review', 'implement', 'proof', 'test-guide', 'tester', 'ship', 'diff-review', 'fix-pass', 'accept', 'finalize'];
export const DONE = STAGES.indexOf('accept');

// A total counts the sessions on the Board that have a known bar. Managers, sessions that wait for their start and ended sessions stay out.
export const counts = a => !a.hidden && !a.faded && a.state !== 'gone' && !a.lead && typeof a.own === 'number' && a.weight > 0;
// Each session weighs with its expected working time, so a long task moves the total more than a short one. null when none counts.
export const total = list => { let sum = 0, n = 0; for (const a of list) if (counts(a)) { sum += a.own * a.weight; n += a.weight; } return n ? sum / n : null; };
export const span = s => s < 60 ? 'under 1 min' : s < 3600 ? Math.floor(s / 60) + ' min' : Math.floor(s / 3600) + ' h ' + String(Math.floor(s % 3600 / 60)).padStart(2, '0') + ' min';

export function addWorldText(W, {clock, getHostsLive}) {
  const hm = seconds => { const d = new Date(seconds * 1000), day = d.toDateString() === new Date(clock()).toDateString() ? '' : d.toLocaleDateString('en-GB', {day: 'numeric', month: 'short'}) + ' ';
    return day + String(d.getHours()).padStart(2, '0') + ':' + String(d.getMinutes()).padStart(2, '0'); };
  const earlier = n => n + (n === 1 ? ' earlier session' : ' earlier sessions'), open = a => STAGES.indexOf(a.stage) < DONE;
  const projectName = t => t.project === null ? 'private project' : t.project === '' ? 'no repository' : t.project;

  W.projProgress = p => total(W.agents.filter(a => a.project === p));
  W.groupProgress = total;
  W.fleetProgress = () => total(W.agents);
  // Working: an action in the last 45 s by its event time, since the replay clock only paces the flights, an open turn, or bot chat activity in the last 2 min.
  W.busy = () => W.agents.filter(a => !a.faded && (a.state === 'work' || a.state === 'think')).length;
  W.needs = () => W.agents.filter(a => !a.faded && a.state === 'wait');
  W.countText = list => { const on = list.filter(a => !a.hidden && !a.faded && a.state !== 'gone'), n = test => on.filter(test).length;
    const late = n(a => counts(a) && a.late), finished = n(a => counts(a) && !open(a)), managers = n(a => a.lead), unknown = n(a => !a.lead && !counts(a) && a.mode !== 'freeform');
    return [late && late + ' late', finished && finished + ' finished', managers && managers + (managers === 1 ? ' manager' : ' managers'), unknown && unknown + ' unknown'].filter(Boolean).join(', '); };
  W.projText = p => { const words = W.countText(W.agents.filter(a => a.project === p)); return p.total + (p.total === 1 ? ' session' : ' sessions') + (words ? ', ' + words : ''); };
  W.since = at => at ? span(Math.max(0, clock() / 1000 - at)) : 'unknown';
  const hasFreeFinish = a => a.mode === 'freeform' && !a.stage && a.finishAt && a.basis > 0;
  // At and after acceptance the reading reports zero earlier sessions without reading history, so the handoff is named first.
  W.finishText = a => !open(a) ? 'handoff reached' : (!a.stage && !hasFreeFinish(a)) || a.basis === null ? 'finish unknown' : a.basis === 0 ? 'no estimate · no earlier sessions' :
    !a.finishAt ? 'finish unknown' : (a.finishAt > clock() / 1000 ? 'done about ' : 'overdue since ') + hm(a.finishAt) + ' · ' + earlier(a.basis);
  // Bots and untracked sessions omit inapplicable stage/finish "unknown" stacks and show only relevant repo names.
  W.metaText = a => {
    const repos = (a.repos || []).join(', ');
    if (a.bot || !W.link) return repos;
    if (!a.stage) {
      if (!hasFreeFinish(a)) return repos;
      const parts = ['freeform'];
      if (a.startAt) parts.push(W.since(a.startAt));
      if (a.late && typeof a.own === 'number') parts.push('late, usually ' + span(a.usual));
      const fin = W.finishText(a);
      if (fin && fin !== 'finish unknown') parts.push(fin);
      if (repos) parts.push(repos);
      return parts.join(' · ');
    }
    const parts = [(a.lead ? 'own ' : '') + a.stage];
    if (a.stepAt) parts.push(W.since(a.stepAt) + ' in step');
    if (a.late && typeof a.own === 'number') parts.push('late, step usually ' + span(a.usual));
    const fin = W.finishText(a);
    if (fin && fin !== 'finish unknown') parts.push(fin);
    if (repos) parts.push(repos);
    return parts.join(' · ');
  };
  W.projRepos = p => [...new Set(W.agents.filter(a => a.project === p).flatMap(a => a.repos || []))].sort();
  // A group finishes with its last open member and rests on at least the fewest samples among them. Omit "finish unknown" when untracked.
  W.groupFinish = all => { const list = all.filter(a => !a.faded), members = list.some(a => !a.lead) ? list.filter(a => !a.lead) : list, rest = members.filter(open);
    if (!members.length) return ''; if (!rest.length) return 'handoff reached'; if (rest.some(a => !a.finishAt || !a.basis)) return '';
    const last = Math.max(...rest.map(a => a.finishAt));
    return (last > clock() / 1000 ? 'last finish about ' : 'overdue since ') + hm(last) + ' · at least ' + earlier(Math.min(...rest.map(a => a.basis))); };
  W.lastFinish = () => W.groupFinish(W.agents.filter(counts));
  // A host without a fresh snapshot reads unknown, never as a host without work.
  W.hostText = m => !W.link || !m.feed || m.feed.status === 'unavailable' ? 'host unknown' : m.feed.status + ' · progress ' + (m.progress === 'kept' ? 'kept from the last reading' : m.progress);
  W.progressKnown = a => W.link && a.machine.feed?.status !== 'unavailable' && ['read', 'kept'].includes(a.machine.progress);
  W.doneToday = () => { const midnight = new Date(clock()); midnight.setHours(0, 0, 0, 0);
    const hosts = W.machines.map(m => ({m, status: !W.link || !m.feed || m.feed.status === 'unavailable' ? 'unknown' : m.finished?.status ?? 'unavailable'}));
    const tasks = hosts.filter(h => h.status === 'read').flatMap(h => h.m.finished.tasks.filter(t => t.end * 1000 >= midnight.getTime() && t.end * 1000 <= clock()).map(t => ({...t, machine: h.m})))
      .sort((a, b) => a.end - b.end);
    return {hosts, tasks, complete: hosts.every(h => h.status === 'read')}; };
  W.doneHost = (h, tasks) => h.m.name + ' · ' + (h.status === 'unknown' ? 'host unknown' : h.status !== 'read' ? 'history ' + h.status :
    tasks.filter(t => t.machine === h.m).length + ' harvested');
  W.doneText = t => [t.tool, t.machine.name, projectName(t), hm(t.start) + ' to ' + hm(t.end), (t.earlier ? 'at least ' : '') + span(t.seconds) + ' worked',
    t.earlier && 'started earlier'].filter(Boolean).join(' · ');
  W.doneSums = ({tasks, complete}) => { const sums = new Map();
    for (const t of tasks) { const key = projectName(t), sum = sums.get(key) ?? {n: 0, seconds: 0, earlier: false}; sums.set(key, {n: sum.n + 1, seconds: sum.seconds + t.seconds, earlier: sum.earlier || t.earlier}); }
    return [...sums].map(([key, sum]) => key + ' · ' + sum.n + (sum.n === 1 ? ' task' : ' tasks') + ' · ' + (!complete || sum.earlier ? 'at least ' : '') + span(sum.seconds)); };
  W.waveText = lead => { const workers = W.workersOf(lead).filter(a => !a.faded), unknown = workers.filter(a => typeof a.own !== 'number' && a.mode !== 'freeform').length,
      stopped = workers.filter(a => a.status === 'connected' && (a.turn === 'ended' || a.turn === 'asks') && a.stage && open(a)).length;
    return [unknown && unknown + ' unknown', stopped && stopped + ' stopped before acceptance', lead.state === 'wait' && 'manager needs you'].filter(Boolean).join(' · '); };
  // Mode badge (#world) already displays Live / Reconnecting / Demo, so #tag omits the duplicate prefix.
  W.tag = () => { if (!W.link) return 'no connection to the feed'; const apm = W.apm(); return getHostsLive() + ' of ' + W.machines.length + ' hosts · ' + (apm === 0 ? 'quiet' : apm + ' / min'); };
}
