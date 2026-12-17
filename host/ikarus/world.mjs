// Ikarus page, part 5: the live world. Every object is a session, a project or a host of the live state.
// Every flight is one event of the feed. Nothing else flies.
import {createWorld} from './sim.mjs';
import {clamp} from './gl.mjs';
import {STAGES, DONE, total, span, addWorldText} from './world-text.mjs';

export {STAGES};
// An event that arrives this late is history: it is counted, it does not fly. A future-dated start or end waits at most HOLD.
const LATE = 60000, HOLD = 30000;
// seconds between two lights that catch up, seconds an agent reads as working after its last action, and seconds an ended agent stays for its last picture
// BOT_WORK: seconds a bot reads as working after its last chat activity, which the collector reads about every 40 s. FADED: the sight of a session out of the counts.
const GAP = .12, WORK = 45, LINGER = 10, SEEN_LIMIT = 6000, BOT_WORK = 120, FADED = .55;
// feed kind to light colour, target and word. Only these fixed words become page text.
const ACT = {command: ['run', 'local', 'command'], 'file read': ['files', 'local', 'read · file'], 'file edit': ['files', 'local', 'edit · file'],
  'vault read': ['files', 'vault', 'read · vault note'], 'vault edit': ['files', 'vault', 'edit · vault note'], 'external tool': ['world', 'web', 'external tool'],
  subagent: ['run', 'local', 'subagent'], tool: ['run', 'local', 'tool']};
// a command with a known step and a file of a known class get a closer word, and the step its own target
const STEP = {merge: ['world', 'github', 'merge · GitHub'], 'pull request': ['world', 'github', 'pull request · GitHub'], push: ['world', 'github', 'push · GitHub'],
  'remove worktree': ['run', 'local', 'remove · worktree'], 'delete branch': ['run', 'local', 'delete · branch'], 'vault commit': ['files', 'vault', 'commit · vault']};
const FILE = {code: 'code file', test: 'test file', document: 'document', config: 'config file', data: 'data file', image: 'image'};
const TALK = {launch: 'launch', message: 'message', dispatch: 'dispatch', 'plan answer': 'plan answer', 'pull request': 'pull request · message', finished: 'finished', request: 'question'};
const RESULT = new Set(['completed', 'failed', 'running']), LIFE = new Set(['session start', 'session end']), TURN = new Set(['open', 'quiet', 'ended', 'asks', 'approval']);
const TOOL = {'Claude Code': 'claude', Codex: 'codex', Antigravity: 'antigravity'};
const STATUS = {stale: 'no fresh data', disconnected: 'disconnected', orphaned: 'orphaned'};
// why a session without a manager waits for the operator, by the stage its question came in.
// The timing reading enters answer when the first turn of a spine session ends, and that turn sends the plan.
const NEED = {answer: 'plan', accept: 'accept'};
const text = (value, limit = 80) => typeof value === 'string' ? value.slice(0, limit) : '';
const time = value => Number.isFinite(value) && value > 0 ? value : null;
const amount = n => n < 1000 ? String(n) : (n / 1000).toFixed(1) + 'k';
const TOKEN_TOTAL_LIMIT = 1e12, TOKEN_TOOLS = ['claude', 'codex', 'antigravity'];
const tokenUseOf = value => {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return null;
  const out = {};
  for (const key of TOKEN_TOOLS) if (Number.isSafeInteger(value[key]) && value[key] > 0 && value[key] <= TOKEN_TOTAL_LIMIT) out[key] = value[key];
  return Object.keys(out).length ? out : null;
};

export function liveWorld(opts, clock = Date.now) {
  const W = createWorld(opts), agents = new Map(), projects = new Map(), seen = new Map(), life = new Map(), stats = {events: 0, flights: 0, returns: 0, history: 0, unplaced: 0};
  let aliases = {}, queue = [], nextAt = 0, hostsLive = 0; W.epoch = clock() / 1000;
  const agentOf = id => agents.get(text(Object.hasOwn(aliases, id) ? aliases[id] : id, 200));
  const keep = s => { seen.set(s.id, s); if (seen.size > SEEN_LIMIT) seen.delete(seen.keys().next().value); return s; };

  // what the session says about itself. A value outside the fixed lists reads unknown.
  // A session that asks waits for an answer. The time of a question is no work, so the bar pauses. The feed cannot tell a manager's own answer from one it relays.
  // Each closed wait keeps its span, so a step start that the reading reports after the answer counts only the waits before it.
  const waitedAt = (a, t) => a.waits.reduce((sum, [from, to]) => sum + Math.max(0, Math.min(to, t) - from), 0) + (a.askFrom ? Math.max(0, t - a.askFrom) : 0);
  function facts(a, s, now) {
    const stage = STAGES.includes(s.stage) ? s.stage : '', rank = STAGES.indexOf(stage), rounds = Number.isSafeInteger(s.rounds) && s.rounds >= 0 ? s.rounds : null;
    // more rounds than before: the session repeated a step. A stage that reaches acceptance: the task is done.
    if (rounds !== null) { const more = rounds > a.rounds; a.rounds = a.over = rounds; if (more) W.overFx(a); }
    if (a.rank < DONE && rank >= DONE) W.doneFx(a);
    if (rank >= 0) a.rank = rank;
    const turn = TURN.has(s.turn) ? s.turn : '', stepAt = time(s.stepStartedAt), t = now / 1000;
    // Pauses are taken here, not in the drive loop, which stops while the page is hidden.
    const asking = turn === 'asks' || turn === 'approval';
    if (a.askFrom && !asking) { a.waits.push([a.askFrom, t]); a.askFrom = null; } else if (!a.askFrom && asking) a.askFrom = t;
    // the waits before the current step are no work of the task so far
    if (stepAt !== a.stepAt) a.stepWait = stepAt ? waitedAt(a, Math.min(t, stepAt)) : 0;
    const mode = s.mode === 'freeform' ? 'freeform' : s.mode === 'spine' ? 'spine' : '';
    const todoTotal = Number.isSafeInteger(s.todoTotal) && s.todoTotal > 0 ? s.todoTotal : null;
    const todoDone = todoTotal !== null && Number.isSafeInteger(s.todoDone) && s.todoDone >= 0 && s.todoDone <= todoTotal ? s.todoDone : null;
    // A freeform session starting a fresh checklist at zero after reaching 100% resets its held bar; growing or reopened lists never go back.
    if (mode === 'freeform' && rank < 0 && a.shown >= 1 && a.todoDone > 0 && todoDone === 0) a.shown = null;
    Object.assign(a, {model: text(s.model, 64), mode, stage, stepAt, finishAt: time(s.expectedFinishAt), startAt: time(s.startedAt),
      basis: Number.isSafeInteger(s.estimateSessions) && s.estimateSessions >= 0 ? s.estimateSessions : null,
      stepUsual: Number.isSafeInteger(s.stepUsualSeconds) && s.stepUsualSeconds >= 0 ? s.stepUsualSeconds : null,
      stepUsualSessions: Number.isSafeInteger(s.stepUsualSessions) && s.stepUsualSessions >= 0 ? s.stepUsualSessions : null, todoDone, todoTotal, overP: null, turn,
      activeAt: ['dispatcher', 'bot'].includes(s.role) ? time(s.activeAt) : null, botId: text(s.botId, 128), tokenUse: tokenUseOf(s.tokenUse), mgr: text(s.manager, 128), mgrHost: text(s.managerHost, 28), icon: /^[a-f0-9]{12}$/.test(s.iconRevision) ? s.iconRevision : '', manages: ['manager', 'dispatcher', 'bot'].includes(s.role), bot: ['dispatcher', 'bot'].includes(s.role), dispatcher: s.role === 'dispatcher'});
  }
  // the manager of a session is the one other session with the manager's name on the manager's host. None or several: no manager.
  function links() {
    let changed = false;
    for (const a of W.agents) { const found = a.mgr ? W.agents.filter(b => b !== a && b.state !== 'gone' && b.machine.id === a.mgrHost && b.name === a.mgr) : [], boss = found.length === 1 ? found[0] : null;
      if (a.boss !== boss) { a.boss = boss; changed = true; } }
    for (const a of W.agents) { const lead = a.manages || W.agents.some(b => b.boss === a); if (a.lead !== lead) { a.lead = lead; a.r *= lead ? 1.6 / 1.35 : 1.35 / 1.6; changed = true; } }
    if (changed) { W.relink(); if (W.onAdd) W.onAdd(null); }
  }
  function tidy() {
    for (const [name, p] of projects) { const all = W.agents.filter(a => a.project === p); p.total = all.filter(a => !a.faded).length; if (!all.length) { projects.delete(name); W.remove(p); } }
    links();
  }
  function sessions(state, now) {
    const contexts = Array.isArray(state.contexts) ? state.contexts : [], names = new Map(contexts.map(c => [c?.id, text(c?.name)])), live = new Set();
    // the repositories of a session: its own project and every companion project that lists it
    const listed = new Map(); for (const c of contexts) if (c?.kind === 'project' && Array.isArray(c.agents)) for (const id of c.agents) listed.set(id, [...listed.get(id) || [], text(c.name)]);
    for (const s of state.sessions) { const id = text(s?.id, 200), machine = W.machines.find(m => m.id === s?.host); if (!id || !machine) continue;
      // a session groups by its own plot, never by a context the host cap may have cut
      const plot = text(s.plot, 64), name = plot && plot !== 'unknown' ? plot : 'plot unknown'; let p = projects.get(name), a = agents.get(id); const start = !a && life.get('session start:' + id);
      if (!p) projects.set(name, p = W.addProject({id: '#p:' + name, name}));
      if (!a) agents.set(id, a = Object.assign(W.addAgent({id, name: '', project: p, machine, tool: '', state: 'idle'}), {waits: [], askFrom: null, stepWait: 0, stepAt: null, shown: null}));
      if (a.project !== p) { a.project = p; if (W.onAdd) W.onAdd(null); }
      a.repos = [...new Set([names.get(s.projectId), ...listed.get(id) || []])].filter(Boolean);
      a.name = text(s.name) || 'unnamed'; a.tool = TOOL[s.tool] || 'unknown'; a.orphan = s.status === 'orphaned' || (s.status === 'stale' && a.orphan === true); if (s.status !== 'stale') a.wasConnected = s.status === 'connected'; a.status = text(s.status); a.leaving = null; live.add(id); facts(a, s, now);
      // a session that starts stays dark until the replay reaches its start or its first light
      if (start) { life.delete('session start:' + id); a.hidden = true; a.tvis = 0; a.bornAt = Math.min(start.at, now + HOLD); } }
    // An orphaned terminal, also while its host's snapshot is stale, and a second copy of one session fade and leave the counts. Of the copies with one host, name and tool, a connected one stays (or the one that was connected before going stale), else the first that is not orphaned.
    const kept = new Map(), order = state.sessions.map(s => agents.get(text(s?.id, 200))).filter(a => a && live.has(a.id)), copy = a => a.machine.id + '\n' + a.name + '\n' + a.tool;
    const rank = a => a.status === 'connected' ? 2 : (a.status === 'stale' && a.wasConnected) ? 1 : 0;
    for (const a of order) { const best = kept.get(copy(a)); if (!a.orphan && (!best || rank(a) > rank(best))) kept.set(copy(a), a); }
    for (const a of order) { a.faded = kept.get(copy(a)) !== a; if (!a.hidden) a.tvis = a.faded ? FADED : 1; }
    // a session that ends stays until the replay reaches its end. Without an end event it leaves at once.
    for (const [id, a] of agents) if (!live.has(id) && !a.leaving) { const end = !a.hidden && life.get('session end:' + id); life.delete('session end:' + id);
      if (end) a.leaving = {at: Math.min(end.at, now + HOLD), harvest: end.harvest}; else { agents.delete(id); W.remove(a); } }
    tidy();
  }
  const reveal = a => { if (a.hidden) { a.hidden = false; W.born(a); a.tvis = a.faded ? FADED : 1; if (W.onAdd) W.onAdd(null); } };
  function leave(a) { const harvest = a.leaving.harvest; a.leaving = null; agents.delete(a.id); W.die(a, harvest ? 'harvest' : 'delete', harvest ? '' : 'ended');
    W.pending.push({at: W.t + LINGER, fn() { W.remove(a); tidy(); }}); }
  // one feed event. A result has the id of its request: it starts the way back, never a second way out.
  function note(e, now) {
    const id = text(e?.id, 300), at = Date.parse(e?.time), done = e?.status !== 'requested'; if (!id || !Number.isFinite(at)) return;
    const old = seen.get(id);
    // a start or an end is no flight: it changes the picture of its session
    if (LIFE.has(e.kind)) { if (!old) { keep({id, kind: e.kind}); if (now - at <= LATE) life.set(e.kind + ':' + text(e.sender, 200), {at, harvest: e.reason === 'harvest'}); } return; }
    if (!old) { const s = keep({id, kind: text(e.kind), result: done && RESULT.has(e.status), flown: false, arrived: false, returned: false, history: false}); stats.events++;
      // a fresh event waits for its turn however long the queue is. Only a late arrival or a full queue makes history.
      if (now - at > LATE || queue.length >= SEEN_LIMIT) { s.history = true; stats.history++; } else queue.push({at, s, e}); }
    else if (!old.result && done && RESULT.has(e.status)) { old.result = 'wait'; queue.push({at, s: old, back: true}); }
  }
  function ends(e) {
    const from = agentOf(e.sender), act = Object.hasOwn(ACT, e.kind) ? ACT[e.kind] : null; if (!from) return null;
    // Choose model hub from event or session model name on Antigravity planner_response (claude->Claude, gpt->GPT, gemini/other->Gemini).
    if (e.kind === 'model call') {
      const m = (e.model || from.model || '').toLowerCase();
      const [hub, label] = e.rawType === 'token_count' ? ['gpt', 'GPT']
        : e.rawType === 'planner_response' ? (m.includes('claude') ? ['claude', 'Claude'] : m.includes('gpt') ? ['gpt', 'GPT'] : ['gemini', 'Gemini'])
        : ['claude', 'Claude'];
      return [from, W.hubs[hub], 'model', label + (Number.isSafeInteger(e.tokens) ? ' · ' + amount(e.tokens) + ' tokens' : '')]; }
    if (act) { const command = e.kind === 'command', step = command && Object.hasOwn(STEP, e.step) ? STEP[e.step] : null, program = command && /^[a-z0-9]{1,12}$/.test(e.program || '') ? 'run · ' + e.program : '';
      const [kc, target, word] = step || act, place = key => key === 'local' ? W.local(from) : W.hubs[key];
      if (!step && program && e.github === true) return [from, W.hubs.github, 'world', program + ' · GitHub'];
      return [from, place(target), kc, step ? word : program || (e.kind.startsWith('file ') && Object.hasOwn(FILE, e.fileClass) ? e.kind.slice(5) + ' · ' + FILE[e.fileClass] : word)]; }
    const to = agentOf(e.receiver); return Object.hasOwn(TALK, e.kind) && to && to !== from ? [from, to, 'talk', TALK[e.kind]] : null;
  }
  const back = s => { if (s.backSent || !W.objs.includes(s.from) || !W.objs.includes(s.to)) return; s.backSent = true; W.launchBack(s.to, s.from, s.kc, s.rec, () => { s.returned = true; stats.returns++; }); };
  function release(q, now) {
    const s = q.s;
    if (q.back) { s.result = true; if (s.arrived) back(s); return false; }
    const end = ends(q.e); if (end) { reveal(end[0]); reveal(end[1]); }
    const f = end && W.launch(end[0], end[1], end[2], end[3], {noReturn: true, onArrive() { s.arrived = true; if (s.result === true) back(s); }});
    if (!f) { stats.unplaced++; return false; }
    Object.assign(s, {flown: true, flownAt: clock(), from: end[0], to: end[1], kc: end[2], rec: f.rec}); stats.flights++; return true;
  }
  // The share of the task that is done, its weight in a total and whether its step runs past its usual length.
  // The reading gives the start of the task, the start of its step and the expected finish: earlier sessions took finish minus step start from this stage to acceptance.
  // The work so far plus that rest is the expected working time. The reading has no length per step yet, so each step left gets an equal share of the rest.
  // Time fills the bar up to the usual end of the step and then holds. Stale data, a lost feed or a missing time reads unknown.
  function own(a, t) {
    const rank = STAGES.indexOf(a.stage), none = {value: null, weight: 0, late: false};
    if (a.status !== 'connected' || !W.link) return none;
    const before = a.startAt && a.stepAt ? a.stepAt - a.startAt - a.stepWait : 0;
    if (rank >= 0) {
      // a finished task weighs with the working time it took. A minute is the least, so an instant handoff or one without times still counts.
      if (rank >= DONE) return {value: 1, weight: Math.max(60, before), late: false};
      const rest = a.finishAt - a.stepAt, whole = before + rest;
      if (a.startAt && a.stepAt && a.finishAt && rest > 0 && whole > 0) {
        const stepLen = a.stepUsual !== null && a.stepUsualSessions > 0 ? a.stepUsual : rest / (DONE - rank);
        const worked = t - a.startAt - waitedAt(a, t), usual = before + stepLen;
        // never the whole task before acceptance
        return {value: clamp(Math.min(worked, usual) / whole, 0, .98), weight: whole, late: worked > usual, usual: stepLen};
      }
    }
    // Freeform sessions and zero-history spine sessions prefer bounded checklist counts when present.
    if (a.todoTotal > 0 && a.todoDone !== null) {
      const cap = a.mode === 'freeform' && rank < 0 ? 1 : .98;
      return {value: clamp(a.todoDone / a.todoTotal, 0, cap), weight: Math.max(60, before), late: false};
    }
    // Freeform sessions without a checklist fall back to elapsed working time against historical freeform median duration.
    if (a.mode === 'freeform' && rank < 0 && a.startAt && a.finishAt && a.finishAt > a.startAt) {
      const whole = a.finishAt - a.startAt, worked = Math.max(0, t - a.startAt - waitedAt(a, t));
      return {value: clamp(Math.min(worked, whole) / whole, 0, .98), weight: whole, late: worked > whole, usual: whole};
    }
    return none;
  }
  // state, why it waits for the operator, and the word of a state that the shared words do not name. A recent action counts before an ended or waiting turn.
  // Only a question needs the operator. A manager answers the questions of its workers, but only the operator answers a permission prompt.
  const liveMood = (a, refNow) => a.turn === 'approval' ? ['wait', 'approval'] : a.turn === 'asks' && !a.boss ? ['wait', NEED[a.stage] || 'question']
    : a.stage === 'finalize' ? ['harvest'] : a.lastAt !== undefined && refNow - a.lastAt < WORK * 1000 ? ['work']
    : a.bot && a.activeAt ? (refNow / 1000 - a.activeAt < BOT_WORK ? ['work'] : ['idle', '', 'last active ' + span(refNow / 1000 - a.activeAt)])
    : (a.turn === 'asks' || a.turn === 'ended') ? (a.stage === 'accept' ? ['done'] : ['idle', '', a.turn === 'asks' ? 'waits for manager' : 'turn ended'])
    : a.turn === 'quiet' ? ['idle', '', 'quiet'] : a.turn === 'open' ? ['think', '', 'turn open'] : ['idle'];
  // During a sender or stream outage keep the last known state animated instead of freezing to idle.
  const mood = (a, now) => a.status === 'disconnected' || a.status === 'orphaned' ? ['idle']
    : a.status === 'stale' || !W.link ? (a.lastMood || liveMood(a, Number.isFinite(a.machine?.staleSince) ? a.machine.staleSince : now))
    : (a.lastMood = liveMood(a, now));
  const markRecent = (events, now) => { for (const e of events) { const from = agentOf(e?.sender), at = Date.parse(e?.time); if (from && !LIFE.has(e.kind) && at <= now && now - at <= LATE) from.lastAt = Math.max(from.lastAt ?? 0, at); } };
  const ingest = (events, now) => { for (const e of events) note(e, now); queue.sort((a, b) => a.at - b.at); for (const [key, change] of life) if (now - change.at > LATE) life.delete(key); };
  W.apply = state => {
    if (!state || !Array.isArray(state.sessions) || !Array.isArray(state.events)) return;
    const now = clock(); aliases = state.aliases && typeof state.aliases === 'object' ? state.aliases : {};
    const hosts = Array.isArray(state.hosts) ? state.hosts : []; W.setMachines(hosts);
    hostsLive = hosts.filter(h => h?.status === 'live' || h?.status === 'partial').length;
    for (const machine of W.machines) {
      const host = hosts.find(h => h?.id === machine.id), staleMs = host?.staleSince ? Date.parse(host.staleSince) : NaN;
      machine.staleSince = Number.isFinite(staleMs) ? staleMs : null;
      machine.feed = {status: ['live', 'partial'].includes(host?.status) ? host.status : 'unavailable',
        sources: Object.fromEntries(['terminals', 'runs', 'inbox'].map(key => [key, host?.sources?.[key] === true]))};
      machine.progress = ['read', 'kept'].includes(host?.progress?.status) ? host.progress.status : 'unknown';
      machine.finished = host?.finished?.status === 'read' && Array.isArray(host.finished.tasks) ? {status: 'read', tasks: host.finished.tasks}
        : {status: host?.finished?.status === 'off' ? 'off' : 'unavailable', tasks: []};
    }
    W.canShow = state.canShow === true;
    ingest(state.events, now); sessions(state, now); markRecent(state.events, now); W.hasState = true;
  };
  W.applyEvents = delta => { if (!delta || !Array.isArray(delta.events) || !delta.events.length) return; const now = clock(); ingest(delta.events, now); markRecent(delta.events, now); };
  W.drive = () => {
    const now = clock();
    while (queue.length && queue[0].at <= now && W.t >= nextAt) if (release(queue.shift(), now)) nextAt = W.t + GAP;
    for (const a of W.agents) { if (a.state === 'gone') continue;
      if (a.hidden && now >= a.bornAt) reveal(a);
      if (a.leaving && now >= a.leaving.at && !(queue.length && queue[0].at <= a.leaving.at)) { leave(a); continue; }
      const [state, why, word] = mood(a, now); if (a.state !== state) { a.state = state; a.since = W.t; } a.why = why || ''; a.note = word || '';
      // The bar never goes back: a later estimate that ends lower stops the fill and keeps the value shown. While the session asks, the shown value holds,
      // also when the estimate changes, until the task is done. A session before its start replay shows nothing yet, so it holds nothing.
      const bar = own(a, now / 1000), held = a.askFrom && a.shown !== null && bar.value < 1; a.weight = bar.weight; a.late = bar.late; a.usual = bar.usual;
      a.own = bar.value === null ? null : a.hidden ? bar.value : a.shown = held ? a.shown : Math.max(a.shown ?? 0, bar.value); }
    // a manager shows the progress of its workers
    for (const a of W.agents) a.progress = a.lead ? total(W.workersOf(a).filter(w => !w.faded)) ?? a.own : a.own;
  };
  const word = W.stateWord;
  W.stateWord = a => a.status === 'disconnected' || a.status === 'orphaned' ? STATUS[a.status]
    : (a.status === 'stale' ? 'stale · ' : '') + (a.note && a.state !== 'gone' ? a.note + (a.over ? ' · overage ' + a.over : '') : word(a));
  addWorldText(W, {clock, getHostsLive: () => hostsLive});
  W.link = false; W.hasState = false;
  W.stats = stats; W.traced = id => seen.get(id) || null;
  return W;
}
