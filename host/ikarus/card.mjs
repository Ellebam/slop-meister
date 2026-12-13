// Ikarus details card renderer. All text goes in through textContent.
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

export function makeCardFiller(E, {$, el, setTxt, pct, fill, KINDS}) {
  const {W, THEME} = E, round = Math.round, cardBody = $('card-body');
  const kv = (k, v) => { const d = el('div', 'kv'); d.append(el('span', 'k', k), el('span', 'v', v)); return d; };
  const pbar = p => { const b = el('div', 'pbar'); b.append(el('i')); fill(b, p); return b; };
  const kdot = k => { const i = el('i', 'kd'); i.style.setProperty('--k', THEME.colors[k]); return i; };
  const repoSuffix = o => {
    const repos = o.repos || [];
    if (!repos.length || (repos.length === 1 && repos[0] === o.project.name)) return '';
    return (repos.length === 1 ? ' · repository ' : ' · repositories ') + repos.join(', ');
  };

  return function fillCard() {
    const o = W.sel; if (!o) return;
    setTxt($('card-title'), o.name);
    const out = [];
    if (o.type === 'agent') {
      out.push(el('p', 'sub', (o.bot ? 'Orca bot · ' : '') + (TOOLS[o.tool] || 'unknown tool') + ' · ' + o.machine.name + ' · plot ' + o.project.name + repoSuffix(o)));
      out.push(el('p', 'st' + (o.state === 'wait' ? (['failed', 'approval'].includes(o.why) ? ' fail' : ' need') : ''), W.stateWord(o)));
      if (o.state === 'wait' && WAIT_WHY[o.why]) out.push(el('p', 'sub', WAIT_WHY[o.why]));
      if (o.state === 'done') out.push(el('p', 'sub', 'The task is done. Next comes the harvest, or more work.'));
      else if (o.state === 'harvest') out.push(el('p', 'sub', 'Harvest: merge, note, report, then the worktree and the branch go.'));

      if (o.bot) {
        if (typeof o.progress === 'number') out.push(kv('Team progress', pct(o.progress)), pbar(o.progress));
        if (o.model) out.push(kv('Model', o.model));
      } else {
        const tracked = typeof o.progress === 'number' || Boolean(o.stage) || Boolean(o.stepAt) || Boolean(o.startAt) || Boolean(o.finishAt);
        if (tracked) {
          if (typeof o.progress === 'number') out.push(kv(o.lead ? 'Team progress' : 'Ticket progress', pct(o.progress)), pbar(o.progress));
          if (o.stage) out.push(kv(o.lead ? 'Own stage' : 'Stage', o.stage));
          if (o.model) out.push(kv('Model', o.model));
          if (W.finishText) {
            if (o.stepAt) out.push(kv('Time in step', W.since(o.stepAt)));
            if (o.startAt) out.push(kv('Total time', W.since(o.startAt)));
            const fin = (o.stage || (o.mode === 'freeform' && o.finishAt && o.basis > 0)) ? W.finishText(o) : '';
            if (fin && fin !== 'finish unknown') out.push(kv('Expected finish', fin));
          }
        } else {
          out.push(el('p', 'sub', 'No tracked ticket timing'));
          if (o.model) out.push(kv('Model', o.model));
        }
      }
      if (o.over) out.push(kv('Overage', 'round ' + o.over + (o.overP === null ? '' : ' · ' + round(o.overP * 100) + ' %')), el('p', 'sub', 'Rounds repeated after errors, review findings or blockers.'));
      out.push(kv('Reports to', o.boss ? o.boss.name : 'You'));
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
      out.push(el('p', 'sub', 'Plot · ' + mine.length + (mine.length === 1 ? ' agent' : ' agents')), kv('Work', W.projText(o)));
      if (typeof p === 'number') out.push(kv('Progress', pct(p)), pbar(p));
      if (mine.length) {
        const ul = el('ul');
        for (const a of mine) { const li = el('li'), tm = el('time', '', W.stateWord(a)); li.append(document.createTextNode(a.name), tm); ul.append(li); }
        out.push(el('h3', '', 'Agents'), ul);
      }
    } else if (o.type === 'machine') {
      const mine = W.agents.filter(a => a.machine === o && !a.faded);
      out.push(el('p', 'sub', 'Machine'), kv('Agents', String(mine.length)), kv('Busy now', String(mine.filter(a => a.state === 'work' || a.state === 'think').length)), kv('Need you', String(mine.filter(a => a.state === 'wait').length)));
      if (o.feed) {
        out.push(kv('Host feed', o.feed.status));
        for (const [key, label] of [['terminals', 'Orca terminals'], ['runs', 'Orca runs'], ['inbox', 'Orca inbox']]) out.push(kv(label, o.feed.sources[key] ? 'available' : 'unavailable'));
      }
    } else if (o.type === 'core') {
      out.push(el('p', 'sub', 'All agents together. The cloud gets wilder when the fleet does more.'), kv('Actions per minute', String(W.apm())), kv('Working', W.busy() + ' of ' + W.agents.filter(a => !a.faded).length), el('p', 'sub', 'Working: an action in the last 45 s, an open turn, or bot chat activity in the last 2 min.'));
    } else {
      out.push(el('p', 'sub', HUB_SUB[o.key] || ''), kv('Arrivals so far', String(o.hits)));
    }
    cardBody.replaceChildren(...out);
  };
}
