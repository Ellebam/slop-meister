// Ikarus page, part 5: the live world. Every object is a session, a project or a host of the live state.
// Every flight is one event of the feed. Nothing else flies.
import {createWorld} from './sim.mjs';
import {addPlatform} from './platform.mjs';
import {STAGES, DONE, ACT, STEP, FILE, TALK, TOOL, STATUS, NEED, tokenUseOf, total, addWorldText} from './world-text.mjs';

export {STAGES};
const LATE = 60000, HOLD = 30000;
const GAP = .12, LINGER = 10, SEEN_LIMIT = 6000, FADED = .55;
const RESULT = new Set(['completed', 'failed', 'running']), LIFE = new Set(['session start', 'session end']), TURN = new Set(['open', 'quiet', 'ended', 'asks', 'approval']);
const text = (value, limit = 80) => typeof value === 'string' ? value.slice(0, limit) : '';
const time = value => Number.isFinite(value) && value > 0 ? value : null;
const amount = n => n < 1000 ? String(n) : (n / 1000).toFixed(1) + 'k';

export function liveWorld(opts, clock = Date.now) {
  const W = createWorld(opts), agents = new Map(), projects = new Map(), seen = new Map(), life = new Map(), stats = {events: 0, flights: 0, returns: 0, history: 0, unplaced: 0};
  let aliases = {}, queue = [], nextAt = 0, hostsLive = 0, stateDirty = true, lastDriveMs = -1e9, lastLink = false; W.epoch = clock() / 1000;
  const agentOf = id => agents.get(text(Object.hasOwn(aliases, id) ? aliases[id] : id, 200));
  addPlatform(W, clock, id => agentOf(id));
  const keep = s => { seen.set(s.id, s); if (seen.size > SEEN_LIMIT) seen.delete(seen.keys().next().value); return s; };

  function facts(a, s) {
    a.name = text(s.name, 200) || 'unnamed'; a.tool = TOOL[s.tool] || 'unknown'; a.status = text(s.status);
    fade(a, a.status === 'orphaned' || a.status === 'stale' && a.faded === true);
    const stage = STAGES.includes(s.stage) ? s.stage : '', rank = STAGES.indexOf(stage), rounds = Number.isSafeInteger(s.rounds) && s.rounds >= 0 ? s.rounds : null;
    if (rounds !== null) { const more = rounds > a.rounds; a.rounds = a.over = rounds; if (more) W.overFx(a); }
    if (a.rank < DONE && rank >= DONE) W.doneFx(a);
    if (rank >= 0) a.rank = rank;
    const turn = TURN.has(s.turn) ? s.turn : '';
    const mode = s.mode === 'freeform' ? 'freeform' : s.mode === 'spine' ? 'spine' : '';
    const todoTotal = Number.isSafeInteger(s.todoTotal) && s.todoTotal > 0 ? s.todoTotal : null;
    const todoDone = todoTotal !== null && Number.isSafeInteger(s.todoDone) && s.todoDone >= 0 && s.todoDone <= todoTotal ? s.todoDone : null;
    Object.assign(a, {model: text(s.model, 64), mode, stage, stepAt: time(s.stepStartedAt), startAt: time(s.startedAt),
      todoDone, todoTotal, overP: null, turn,
      live: ['working', 'waiting'].includes(s.state) ? s.state : '', botId: text(s.botId, 128), tokenUse: tokenUseOf(s.tokenUse), mgr: text(s.manager, 128), mgrHost: text(s.managerHost, 28), icon: /^[a-f0-9]{12}$/.test(s.iconRevision) ? s.iconRevision : '', manages: ['manager', 'dispatcher', 'bot'].includes(s.role), bot: ['dispatcher', 'bot'].includes(s.role), dispatcher: s.role === 'dispatcher'});
  }
  function links() {
    const byKey = new Map();
    for (const b of W.agents) {
      if (b.state === 'gone') continue;
      const k = b.machine.id + '\0' + b.name, cur = byKey.get(k);
      byKey.set(k, cur === undefined ? b : null);
    }
    let changed = false;
    const hasReports = new Set();
    for (const a of W.agents) {
      const hit = a.mgr ? byKey.get(a.mgrHost + '\0' + a.mgr) : null;
      const boss = hit && hit !== a ? hit : null;
      if (a.boss !== boss) { a.boss = boss; changed = true; }
      if (boss) hasReports.add(boss);
    }
    for (const a of W.agents) {
      const lead = a.manages || hasReports.has(a);
      if (a.lead !== lead) { a.lead = lead; a.r *= lead ? 1.6 / 1.35 : 1.35 / 1.6; changed = true; }
    }
    if (changed) { W.relink(); if (W.onAdd) W.onAdd(null); }
  }
  function tidy() {
    const byProj = new Map();
    for (const a of W.agents) {
      let c = byProj.get(a.project); if (!c) byProj.set(a.project, c = [0, 0]);
      c[0]++; if (!a.faded) c[1]++;
    }
    for (const [name, p] of projects) {
      const c = byProj.get(p); p.total = c ? c[1] : 0;
      if (!c) { projects.delete(name); W.remove(p); }
    }
    links();
  }
  const updateHosts = hosts => {
    const hostById = new Map(hosts.map(h => [h?.id, h]));
    for (const machine of W.hosts) {
      const host = hostById.get(machine.id); if (!host) continue;
      machine.feed = {status: ['live', 'partial'].includes(host.status) ? host.status : 'unavailable',
        sources: Object.fromEntries(['terminals', 'runs', 'inbox'].map(key => [key, host.sources?.[key] === true]))};
      machine.progress = ['read', 'kept'].includes(host.progress?.status) ? host.progress.status : 'unknown';
      machine.finished = host.finished?.status === 'read' && Array.isArray(host.finished.tasks) ? {status: 'read', tasks: host.finished.tasks}
        : {status: host.finished?.status === 'off' ? 'off' : 'unavailable', tasks: []};
    }
    hostsLive = W.hosts.filter(m => m.feed?.status === 'live' || m.feed?.status === 'partial').length;
    if (hostsLive) W.hasState = true;
  };
  // An orphaned terminal and a session that left the snapshot fade and leave the counts.
  const fade = (a, faded) => { a.faded = faded; if (!a.hidden) a.tvis = faded ? FADED : 1; };
  function sessions(state, now) {
    const contexts = Array.isArray(state.contexts) ? state.contexts : [], names = new Map(contexts.map(c => [c?.id, text(c?.name, 200)])), live = new Set();
    const listed = new Map(); for (const c of contexts) if (c?.kind === 'project' && Array.isArray(c.agents)) for (const id of c.agents) listed.set(id, [...listed.get(id) || [], text(c.name, 200)]);
    const machById = new Map(W.hosts.map(m => [m.id, m]));
    for (const s of state.sessions) { const id = text(s?.id, 200), machine = machById.get(s?.host); if (!id || !machine) continue;
      const plot = text(s.plot, 64), name = plot && plot !== 'unknown' ? plot : 'planet unknown'; let p = projects.get(name), a = agents.get(id); const start = !a && life.get('session start:' + id);
      if (!p) projects.set(name, p = W.addProject({id: '#p:' + name, name}));
      if (!a) agents.set(id, a = W.addAgent({id, name: '', project: p, machine, tool: '', state: 'idle'}));
      if (a.project !== p) { a.project = p; if (W.onAdd) W.onAdd(null); }
      a.repos = [...new Set([names.get(s.projectId), ...listed.get(id) || []])].filter(Boolean);
      a.leaving = null; live.add(id); facts(a, s);
      if (start) { life.delete('session start:' + id); a.hidden = true; a.tvis = 0; a.bornAt = Math.min(start.at, now + HOLD); } }
    for (const [id, a] of agents) if (!live.has(id) && !a.leaving) { const end = !a.hidden && life.get('session end:' + id); life.delete('session end:' + id);
      if (end) { a.leaving = {at: Math.min(end.at, now + HOLD), harvest: end.harvest}; fade(a, true); } else { agents.delete(id); W.remove(a); } }
    tidy();
  }
  const reveal = a => { if (a.hidden) { a.hidden = false; W.born(a); a.tvis = a.faded ? FADED : 1; if (W.onAdd) W.onAdd(null); } };
  function leave(a) { const harvest = a.leaving.harvest; a.leaving = null; agents.delete(a.id); W.die(a, harvest ? 'harvest' : 'delete', harvest ? '' : 'ended');
    W.pending.push({at: W.t + LINGER, fn() { W.remove(a); tidy(); }}); }
  function note(e, now) {
    const id = text(e?.id, 300), at = Date.parse(e?.time), done = e?.status !== 'requested'; if (!id || !Number.isFinite(at)) return false;
    const old = seen.get(id);
    if (LIFE.has(e.kind)) { if (!old) { keep({id, kind: e.kind}); if (now - at <= LATE) life.set(e.kind + ':' + text(e.sender, 200), {at, harvest: e.reason === 'harvest'}); } return false; }
    let outOfOrder = false;
    if (!old) { const s = keep({id, kind: text(e.kind), result: done && RESULT.has(e.status), flown: false, arrived: false, returned: false, history: false}); stats.events++;
      // A fresh event waits for its turn however long the queue is; only a late arrival or a full queue makes history.
      if (now - at > LATE || queue.length >= SEEN_LIMIT) { s.history = true; stats.history++; } else { if (queue.length && at < queue[queue.length - 1].at) outOfOrder = true; queue.push({at, s, e}); } }
    else if (!old.result && done && RESULT.has(e.status)) { old.result = 'wait'; if (queue.length && at < queue[queue.length - 1].at) outOfOrder = true; queue.push({at, s: old, back: true}); }
    return outOfOrder;
  }
  function ends(e) {
    const from = agentOf(e.sender), act = Object.hasOwn(ACT, e.kind) ? ACT[e.kind] : null; if (!from) return null;
    if (e.kind === 'model call') {
      const m = (e.model || from.model || '').toLowerCase();
      // Choose model hub from event or session model name on Antigravity planner_response (claude->Claude, gpt->GPT, gemini/other->Gemini).
      const [hub, label] = e.rawType === 'token_count' ? ['gpt', 'GPT']
        : e.rawType === 'planner_response' ? (m.includes('claude') ? ['claude', 'Claude'] : m.includes('gpt') ? ['gpt', 'GPT'] : ['gemini', 'Gemini'])
        : ['claude', 'Claude'];
      return [from, W.hubs[hub], 'model', label + (Number.isSafeInteger(e.tokens) ? ' · ' + amount(e.tokens) + ' tokens' : '')]; }
    if (act) { const command = e.kind === 'command', step = command && Object.hasOwn(STEP, e.step) ? STEP[e.step] : null, program = command && /^[a-z0-9]{1,12}$/.test(e.program || '') ? 'run · ' + (e.program === 'slop' || e.program === 'slopmeister' ? 'ikarus' : e.program) : '';
      const [kc, target, word] = step || act, place = key => key === 'local' ? W.local(from) : W.hubs[key];
      if (!step && program && e.github === true) return [from, W.hubs.github, 'world', program + ' · GitHub'];
      return [from, place(target), kc, step ? word : program || (e.kind.startsWith('file ') && Object.hasOwn(FILE, e.fileClass) ? e.kind.slice(5) + ' · ' + FILE[e.fileClass] : word)]; }
    const to = agentOf(e.receiver); return Object.hasOwn(TALK, e.kind) && to && to !== from ? [from, to, 'talk', TALK[e.kind]] : null;
  }
  const back = s => { if (s.backSent || !W.objs.includes(s.from) || !W.objs.includes(s.to)) return; s.backSent = true; W.launchBack(s.to, s.from, s.kc, s.rec, () => { s.returned = true; stats.returns++; }); };
  function release(q) {
    const s = q.s;
    if (q.back) { s.result = true; if (s.arrived) back(s); return false; }
    const end = ends(q.e); if (end) { reveal(end[0]); reveal(end[1]); }
    const f = end && W.launch(end[0], end[1], end[2], end[3], {noReturn: true, onArrive() { s.arrived = true; if (s.result === true) back(s); }});
    if (!f) { stats.unplaced++; return false; }
    Object.assign(s, {flown: true, flownAt: clock(), from: end[0], to: end[1], kc: end[2], rec: f.rec}); stats.flights++; stateDirty = true; return true;
  }
  // The share of the finished steps on the way to acceptance. A freeform session has its own checklist in place of the steps. Without either, or on a stale host, nothing is known.
  function own(a) {
    if (a.status !== 'connected' || !W.link) return null;
    if (a.stage) return Math.min(1, STAGES.indexOf(a.stage) / DONE);
    return a.mode === 'freeform' && a.todoTotal > 0 && a.todoDone !== null ? a.todoDone / a.todoTotal : null;
  }
  // Orca says who works, never a guess from the last action. Of those that wait, only a permission prompt or a question without a manager needs the operator.
  const liveMood = a => a.turn === 'approval' ? ['wait', 'approval'] : a.live === 'working' ? ['work'] : a.turn !== 'asks' && a.live !== 'waiting' ? ['idle']
    : a.boss ? ['idle', '', 'waits for manager'] : ['wait', NEED[a.stage] || 'question'];
  const mood = a => a.status === 'disconnected' || a.status === 'orphaned' ? ['idle']
    : a.status === 'stale' || !W.link ? (a.lastMood || liveMood(a)) : (a.lastMood = liveMood(a));
  const ingest = (events, now) => {
    let sortNeeded = false;
    for (const e of events) if (note(e, now)) sortNeeded = true;
    if (sortNeeded) queue.sort((a, b) => a.at - b.at);
    for (const [key, change] of life) if (now - change.at > LATE) life.delete(key);
  };
  W.apply = state => {
    if (!state || !Array.isArray(state.sessions) || !Array.isArray(state.events)) return;
    W.canShow = state.canShow === true;
    const now = clock(); aliases = state.aliases && typeof state.aliases === 'object' ? state.aliases : {};
    const hosts = Array.isArray(state.hosts) ? state.hosts : []; W.setPlatform(state); W.setMachines(hosts, W.computers); updateHosts(hosts);
    ingest(state.events, now); sessions(state, now); W.hasState ||= agents.size > 0; stateDirty = true;
  };
  W.applyPatch = patch => {
    if (!patch || typeof patch !== 'object') return;
    if (typeof patch.canShow === 'boolean') W.canShow = patch.canShow;
    const now = clock();
    if (Array.isArray(patch.hosts) && patch.hosts.length) updateHosts(patch.hosts);
    if (Array.isArray(patch.events) && patch.events.length) ingest(patch.events, now);
    if (Array.isArray(patch.sessions) && patch.sessions.length) {
      let structChanged = false;
      for (const s of patch.sessions) {
        const a = agents.get(text(s?.id, 200)); if (!a) continue;
        const prevName = a.name, prevTool = a.tool, prevStatus = a.status, prevMgr = a.mgr, prevMgrHost = a.mgrHost, prevPlot = a.project?.name, prevManages = a.manages;
        const plot = text(s.plot, 64), plotName = plot && plot !== 'unknown' ? plot : 'planet unknown';
        if (plotName !== prevPlot) {
          let p = projects.get(plotName);
          if (!p) projects.set(plotName, p = W.addProject({id: '#p:' + plotName, name: plotName}));
          a.project = p; structChanged = true; if (W.onAdd) W.onAdd(null);
        }
        facts(a, s);
        if (a.name !== prevName || a.tool !== prevTool || a.status !== prevStatus || a.mgr !== prevMgr || a.mgrHost !== prevMgrHost || a.manages !== prevManages) structChanged = true;
      }
      if (structChanged) tidy();
    }
    stateDirty = true;
  };
  W.applyEvents = delta => { if (!delta || !Array.isArray(delta.events) || !delta.events.length) return; const now = clock(); ingest(delta.events, now); stateDirty = true; };
  W.drive = () => {
    const now = clock();
    while (queue.length && queue[0].at <= now && W.t >= nextAt) if (release(queue.shift())) nextAt = W.t + GAP;
    if (!stateDirty && W.link === lastLink && Math.abs(now - lastDriveMs) < 100) return;
    stateDirty = false; lastDriveMs = now; lastLink = W.link;
    const byBoss = new Map();
    for (const a of W.agents) { if (a.state === 'gone') continue;
      if (a.hidden && now >= a.bornAt) reveal(a);
      if (a.leaving && now >= a.leaving.at && !(queue.length && queue[0].at <= a.leaving.at)) { leave(a); continue; }
      const [state, why, word] = mood(a); if (a.state !== state) { a.state = state; a.since = W.t; } a.why = why || ''; a.note = word || '';
      a.own = own(a);
      if (a.boss && !a.faded) { let list = byBoss.get(a.boss); if (!list) byBoss.set(a.boss, list = []); list.push(a); }
    }
    // A manager shows the progress of its workers.
    for (const a of W.agents) a.progress = a.lead ? total(byBoss.get(a) || []) ?? a.own : a.own;
  };
  const word = W.stateWord;
  W.stateWord = a => a.status === 'disconnected' || a.status === 'orphaned' ? STATUS[a.status]
    : (a.status === 'stale' ? 'stale · ' : '') + (a.note && a.state !== 'gone' ? a.note + (a.over ? ' · overage ' + a.over : '') : word(a));
  addWorldText(W, {clock, getHostsLive: () => hostsLive});
  W.link = false; W.hasState = false; W.canShow = false;
  W.stats = stats; W.traced = id => seen.get(id) || null;
  return W;
}
