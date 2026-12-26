// Ikarus details card renderer. All text goes in through textContent.
import {planetName, shownName} from './sim.mjs';

// Keep originals selectable on touch screens without putting them in the default view.
export function identifiers(el, names) {
  const box = el('details', 'identifiers');
  box.append(el('summary', '', 'Exact names'));
  for (const name of new Set(names)) box.append(el('div', '', name));
  return box;
}

const TOOLS = {claude: 'Claude Code', codex: 'Codex', antigravity: 'Antigravity'};
const TOK_TOOLS = [['claude', 'Claude Code'], ['codex', 'Codex'], ['antigravity', 'Antigravity']];
const fmtTok = n => n < 1000 ? String(n)
  : n < 999950 ? (n / 1000).toFixed(1).replace(/\.0$/, '') + 'k'
  : n < 999950000 ? (n / 1e6).toFixed(1).replace(/\.0$/, '') + 'M'
  : (n / 1e9).toFixed(1).replace(/\.0$/, '') + 'B';
const WAIT_WHY = {
  question: 'The agent asked you a question and waits for the answer.',
  approval: 'The agent waits for your approval.',
  stuck: 'The agent made no progress for a while.',
  failed: 'The last step failed. The agent waits.',
  plan: 'The agent sent its plan and waits for your answer.',
  accept: 'The task is done. The agent waits for your acceptance.',
};
const HUB_SUB = {
  claude: 'Model. Agents send questions here and answers come back.',
  gemini: 'Model. Agents send questions here and answers come back.',
  gpt: 'Model. Agents send questions here and answers come back.',
  vault: 'The notes that all agents share.',
  github: 'Code host. Pushes, reviews and pull requests land here.',
  web: 'Searches and page fetches go here.',
  you: 'You. Questions and approvals arrive here, and your answers leave from here.',
};

// Why Orca did not open a session, and what to do next. The words come from SHOW_REASONS in show.mjs.
const NOT_OPENED = {
  gone: 'This session is closed in Orca. Choose another agent.',
  timeout: 'Orca on the Mac did not answer in time. Try again in a moment.',
  offline: 'Orca cannot be reached now. Check that the Mac and the host of this agent are on, then try again.',
  busy: 'Orca still opens another agent. Try again in a moment.',
  failed: 'Orca could not open it. Look for the agent in Orca on the Mac.',
};

// The viewer answers within 8 seconds. After this time the connection hangs.
const SHOW_WAIT_MS = 12000;

// Map a live non-bot agent to the Orca host and terminal handle already carried in its session id (no paths or new snapshot fields).
const TERMINAL_HANDLE = /^[A-Za-z0-9][A-Za-z0-9_-]{0,127}$/;
export function orcaTerminalTarget(o) {
  if (!o || o.type !== 'agent' || o.bot || o.state === 'gone' || !['connected', 'stale'].includes(o.status)) return null;
  const host = o.machine?.id;
  if (!host || typeof o.id !== 'string' || !o.id.startsWith(host + ':')) return null;
  const handle = o.id.slice(host.length + 1);
  return TERMINAL_HANDLE.test(handle) && handle !== 'remote' ? {host, handle} : null;
}

export function makeCardFiller(E, {$, el, setTxt, pct, fill, KINDS}) {
  const {W, THEME} = E, round = Math.round, cardBody = $('card-body');
  const kv = (k, v) => { const d = el('div', 'kv'); d.append(el('span', 'k', k), el('span', 'v', v)); return d; };
  const pbar = p => { const b = el('div', 'pbar'); b.append(el('i')); fill(b, p); return b; };
  const kdot = k => { const i = el('i', 'kd'); i.style.setProperty('--k', THEME.colors[k]); return i; };
  // The Orca controls stand outside the body, which is rebuilt several times a second, so a slow press still clicks them.
  const actions = $('card-actions'), orca = $('card-orca'), sessionBtn = $('card-orca-session'), orcaErr = $('card-orca-err');
  const canOpenSession = o => Boolean(W.link && W.canShow && orcaTerminalTarget(o));
  let errFor = null, showBusy = false;
  if (sessionBtn) {
    if (document.body.classList.contains('touch')) setTxt(sessionBtn, 'Open in Orca on Mac');
    sessionBtn.addEventListener('click', async () => {
      const o = W.sel, id = o?.id;
      if (showBusy || !canOpenSession(o)) return;
      showBusy = true; sessionBtn.setAttribute('aria-busy', 'true');
      if (orcaErr) { orcaErr.hidden = true; setTxt(orcaErr, ''); errFor = null; }
      let reply = null;
      try {
        reply = await (await fetch(new URL('./api/show', location.href), {
          method: 'POST', credentials: 'same-origin', cache: 'no-store', signal: AbortSignal.timeout(SHOW_WAIT_MS),
          headers: {'Content-Type': 'application/json'}, body: JSON.stringify({id}),
        })).json();
      } catch { /* No answer from the viewer. */ }
      finally { showBusy = false; sessionBtn.removeAttribute('aria-busy'); }
      if (reply?.ok !== true && orcaErr && W.sel?.id === id) {
        errFor = id; setTxt(orcaErr, NOT_OPENED[reply?.reason] ?? NOT_OPENED[reply ? 'failed' : 'offline']); orcaErr.hidden = false;
        if (actions) actions.hidden = false;
      }
    });
  }
  const botOf = o => o?.bot ? o : o?.boss;
  const botHref = bot => bot?.botId ? 'orca://bot/' + bot.botId : null;
  // A refresh can retarget the same anchor between pointer down and click.
  let pressedHref = null;
  orca.addEventListener('pointerdown', () => { pressedHref = orca.getAttribute('href'); });
  orca.addEventListener('click', event => {
    const href = orca.getAttribute('href');
    if (!href || href !== botHref(botOf(W.sel)) || (event.detail && href !== pressedHref)) event.preventDefault();
  });
  const orcaLink = o => {
    const bot = botOf(o), href = botHref(bot);
    const showSession = sessionBtn && canOpenSession(o);
    if (sessionBtn) sessionBtn.hidden = !showSession;
    orca.hidden = !href;
    if (href) {
      if (orca.getAttribute('href') !== href) orca.href = href;
      setTxt(orca, bot === o ? 'Open in Orca' : `Open ${bot.name} in Orca`);
    } else if (orca.hasAttribute('href')) {
      orca.removeAttribute('href');
    }
    if (orcaErr && errFor !== o?.id) { orcaErr.hidden = true; setTxt(orcaErr, ''); errFor = null; }
    const showErr = Boolean(orcaErr && errFor && errFor === o?.id && !orcaErr.hidden);
    if (actions) actions.hidden = !href && !showSession && !showErr;
  };
  const repoSuffix = o => {
    const repos = o.repos || [];
    if (!repos.length || (repos.length === 1 && repos[0] === o.project.name)) return '';
    return (repos.length === 1 ? ' · repository ' : ' · repositories ') + repos.map(planetName).join(', ');
  };

  const agentList = list => { const ul = el('ul');
    for (const a of list) { const li = el('li'), tm = el('time', '', W.stateWord(a)); li.append(document.createTextNode(shownName(a)), tm); ul.append(li); }
    return ul; };
  // What a computer says about itself. Without fresh data there is no number, only the word unknown.
  const loadLines = m => { const load = W.load(m), jobs = W.ciJobs(m), count = new Map(), lines = [['State', W.health(m)]];
    if (!load) lines.push(['This computer sends no CPU or memory data.']); else if (load.up) lines.push(['CPU', round(load.cpu) + ' %'], ['Memory', round(load.memory) + ' %']);
    if (jobs) { if (jobs !== 'unknown') for (const j of jobs) count.set(j, (count.get(j) || 0) + 1); lines.push(['Own CI', jobs === 'unknown' ? jobs : [...count].map(([j, n]) => n + ' ' + j).join(', ') || 'no jobs']); }
    return lines; };

  let lastCardKey = '';
  return function fillCard() {
    const o = W.sel; orcaLink(o); if (!o) { lastCardKey = ''; return; }
    setTxt($('card-title'), shownName(o)); $('card-title').classList.toggle('whole', o.type === 'project' || shownName(o) !== o.name);
    const sig = o.type === 'agent'
      ? [o.id, o.name, o.tool, o.machine.name, shownName(o.project), ...(o.repos || []), repoSuffix(o), o.state, o.why, W.stateWord(o), o.bot, typeof o.progress === 'number' ? round(o.progress * 100) : '', o.stage, o.model, o.stepAt ? W.since(o.stepAt) : '', o.startAt ? W.since(o.startAt) : '', o.over, o.overP, o.boss ? shownName(o.boss) : '', o.lead ? W.agents.filter(x => x.boss === o && !x.faded).length : 0, o.tokenUse ? `${o.tokenUse.claude || 0},${o.tokenUse.codex || 0},${o.tokenUse.antigravity || 0}` : '', ...KINDS.map(([k]) => o.cnt[k]), ...o.recent.slice(0, 4).map(r => r.label + ':' + round(W.t - r.t))].join('\0')
      : o.type === 'project'
        ? [o.id, o.name, W.projText(o), round((W.projProgress(o) ?? -1) * 100), ...W.agents.filter(a => a.project === o && !a.faded).map(a => shownName(a) + ':' + W.stateWord(a))].join('\0')
        : o.type === 'machine'
          ? [o.id, o.name, ...loadLines(o).flat(), o.feed?.status, o.feed?.sources?.terminals, o.feed?.sources?.runs, o.feed?.sources?.inbox, ...W.agents.filter(a => a.machine === o && !a.faded).map(a => shownName(a) + ':' + W.stateWord(a))].join('\0')
          : o.type === 'core'
            ? [o.id, W.hasState, W.apm(), W.busy(), W.agents.filter(a => !a.faded).length].join('\0')
            : [o.id, o.hits, W.health(o)].join('\0');
    if (sig === lastCardKey) return;
    lastCardKey = sig;
    const out = [];
    if (o.type === 'agent') {
      out.push(el('p', 'sub', (o.bot ? 'Orca bot · ' : '') + (TOOLS[o.tool] || 'unknown tool') + ' · ' + o.machine.name + ' · planet ' + shownName(o.project) + repoSuffix(o)));
      out.push(el('p', 'st' + (o.state === 'wait' ? (['failed', 'approval'].includes(o.why) ? ' fail' : ' need') : ''), W.stateWord(o)));
      if (o.state === 'wait' && WAIT_WHY[o.why]) out.push(el('p', 'sub', WAIT_WHY[o.why]));
      if (o.state === 'done') out.push(el('p', 'sub', 'The task is done. Next it docks, or gets more work.'));
      else if (o.state === 'harvest') out.push(el('p', 'sub', 'Docking: merge, note, report, then the worktree and the branch go.'));

      if (o.bot) {
        if (typeof o.progress === 'number') out.push(kv('Team progress', pct(o.progress)), pbar(o.progress));
        if (o.model) out.push(kv('Model', o.model));
      } else {
        if (typeof o.progress === 'number') out.push(kv(o.lead ? 'Team progress' : 'Ticket progress', pct(o.progress)), pbar(o.progress));
        else out.push(el('p', 'sub', 'No steps recorded'));
        if (o.stage) out.push(kv(o.lead ? 'Own stage' : 'Stage', o.stage));
        if (o.model) out.push(kv('Model', o.model));
        if (o.stepAt) out.push(kv('Time in step', W.since(o.stepAt)));
        if (o.startAt) out.push(kv('Total time', W.since(o.startAt)));
      }
      if (o.over) out.push(kv('Overage', 'round ' + o.over + (o.overP === null ? '' : ' · ' + round(o.overP * 100) + ' %')), el('p', 'sub', 'Rounds repeated after errors, review findings or blockers.'));
      out.push(kv('Reports to', o.boss ? shownName(o.boss) : 'You'));
      if (o.lead) { const n = W.agents.filter(x => x.boss === o && !x.faded).length; out.push(kv('Manages', n + (n === 1 ? ' worker' : ' workers'))); }
      if (o.tokenUse) {
        const rows = TOK_TOOLS.filter(([k]) => o.tokenUse[k] > 0);
        if (rows.length) {
          const total = rows.reduce((sum, [k]) => sum + o.tokenUse[k], 0);
          const head = kv('Token use', fmtTok(total)); head.classList.add('tok-total');
          const list = el('div', 'tok-list');
          for (const [k, name] of rows) {
            const row = kv(name, fmtTok(o.tokenUse[k])); row.classList.add('tok-row'); list.append(row);
          }
          out.push(head, list);
        }
      }
      if (KINDS.some(([k]) => o.cnt[k] > 0)) {
        const ks = el('div', 'kinds');
        for (const [k, word] of KINDS) { const s = el('span'); s.title = word; s.append(kdot(k), document.createTextNode(o.cnt[k] + ' ' + word)); ks.append(s); }
        out.push(el('h3', '', 'Actions so far'), ks);
      }
      if (o.recent.length) {
        const ul = el('ul');
        for (const r of o.recent.slice(0, 4)) { const li = el('li'), tm = el('time', '', round(W.t - r.t) + ' s ago'); li.append(kdot(r.kc), document.createTextNode(r.label), tm); ul.append(li); }
        out.push(el('h3', '', 'Last actions'), ul);
      }
    } else if (o.type === 'project') {
      const mine = W.agents.filter(a => a.project === o && !a.faded), p = W.projProgress(o);
      out.push(el('p', 'sub', 'Planet · ' + mine.length + (mine.length === 1 ? ' agent' : ' agents')), kv('Work', W.projText(o)));
      if (typeof p === 'number') out.push(kv('Progress', pct(p)), pbar(p));
      if (mine.length) {
        out.push(el('h3', '', 'Agents'), agentList(mine));
      }
    } else if (o.type === 'machine') {
      const mine = W.agents.filter(a => a.machine === o && !a.faded);
      out.push(el('p', 'sub', 'Computer'), ...loadLines(o).map(([k, v]) => v ? kv(k, v) : el('p', 'sub', k)), kv('Agents', String(mine.length)), kv('Busy now', String(mine.filter(a => a.state === 'work' || a.state === 'think').length)), kv('Need you', String(mine.filter(a => a.state === 'wait').length)));
      if (o.feed) {
        out.push(kv('Host feed', o.feed.status));
        for (const [key, label] of [['terminals', 'Orca terminals'], ['runs', 'Orca runs'], ['inbox', 'Orca inbox']]) out.push(kv(label, o.feed.sources[key] ? 'available' : 'unavailable'));
      }
      if (mine.length) out.push(el('h3', '', 'Running here'), agentList(mine));
    } else if (o.type === 'core') {
      out.push(el('p', 'sub', 'All agents together. The cloud gets wilder when the fleet does more.'), kv('Actions per minute', W.hasState === false ? 'unknown' : String(W.apm())), kv('Working', W.hasState === false ? 'unknown' : W.busy() + ' of ' + W.agents.filter(a => !a.faded).length), el('p', 'sub', 'Working: Orca says that the agent is in a turn.'));
    } else {
      const health = W.health(o); out.push(el('p', 'sub', HUB_SUB[o.key] || ''), ...(health ? [kv('State', health)] : []), kv('Arrivals so far', String(o.hits)));
    }
    if (o.type === 'agent') {
      const names = [o.name, o.project.name, ...(o.repos || [])];
      if (shownName(o) !== o.name || names.some(n => n.length > 80) || names.slice(1).some(n => planetName(n) !== n)) {
        const box = identifiers(el, names), previous = cardBody.querySelector('details');
        box.open = previous?.dataset.agent === o.id && previous.open;
        box.dataset.agent = o.id;
        out.push(box);
      }
    }
    cardBody.replaceChildren(...out);
  };
}
