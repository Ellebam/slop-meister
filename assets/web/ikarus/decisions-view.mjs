// What Decisions shows: the queue, the question in the pane, the receipt bar under the header, and the short part in the card of an agent that asks.
// Every text of a question goes through decisions-md.mjs, and every name through esc, so the board can put no markup into the page.
import {esc, inline, table, md} from './decisions-md.mjs';
import {planetName, shownName} from './sim.mjs';
import {LIMIT, KIND, count, form, foot, keys} from './decisions-form.mjs';

const {min, max, round, floor} = Math;
const TINT = ['#2fe0cf', '#ff7fc0', '#9d8bff', '#ffb45e', '#5fa8ff']; // the plot colours of theme.mjs, which keeps them to itself
const DEVICE = {mac: 'this Mac', phone: 'this phone', none: 'this browser'};
// The page takes styles from its own files only, so a style attribute in markup is refused. A value for one element goes in through its style object.
const paint = root => { for (const el of root.querySelectorAll('[data-css]')) for (const rule of el.dataset.css.split(';')) { const at = rule.indexOf(':'); el.style.setProperty(rule.slice(0, at), rule.slice(at + 1)); } };
// Ikarus draws a plot as a star cluster in one of five colours, so the plot mark is a small cluster in that colour.
const cluster = c => `<svg class="pm" viewBox="0 0 16 16" aria-hidden="true"${c ? ` data-css="color:${c}"` : ''}><circle cx="8.2" cy="8" r="2.7"/><circle cx="3" cy="5" r="1.3"/><circle cx="12.8" cy="3.6" r="1"/><circle cx="12.4" cy="12.6" r="1.4"/><circle cx="4.2" cy="12.4" r=".9"/></svg>`;
// how long a question waits, from the time the board got it
const age = q => { const s = max(0, Date.now() / 1000 - q.posted); return !q.posted ? '' : s < 3600 ? `${max(1, floor(s / 60))} min` : s < 172800 ? `${floor(s / 3600)} h` : `${floor(s / 86400)} d`; };

export function view(D) { const {E, W, S, $, dz, scroll, bar, chip, cq, card} = D, nameOf = D.nameOf;
  const plotNameOf = q => {
    if (q.plot) return q.plot;
    const a = D.agent(q);
    if (a?.seat?.name && a.seat.name !== 'bots' && a.seat.name !== 'planet unknown') return a.seat.name;
    if (a?.project?.name && a.project.name !== 'bots' && a.project.name !== 'planet unknown') return a.project.name;
    const botName = (a?.bot ? a.name : q.run?.startsWith('bot:') ? q.run.slice(4) : '').toLowerCase();
    if (botName) { const match = W.projects.find(p => p.name.toLowerCase() === botName); if (match) return match.name; }
    return '';
  };
  const isKnownBot = q => Boolean(D.agent(q)?.bot || q.run?.startsWith('bot:'));
  const plotOf = q => { const name = plotNameOf(q); return name ? W.projects.find(p => p.name === name) : null; };
  const plotChip = q => { const name = plotNameOf(q); if (!name && isKnownBot(q)) return '';
    const p = plotOf(q); return `<span class="plot${p ? '' : ' np'}" title="${name ? 'Planet ' + esc(planetName(name)) : 'Asked from no planet'}">${cluster(p ? TINT[p.idx % 5] : '')}<span class="pn">${esc(name ? planetName(name) : 'no planet')}</span></span>`; };
  const plotMark = q => { const p = plotOf(q); return cluster(p ? TINT[p.idx % 5] : 'var(--mute)'); };
  // the bot that asks, or the bot that the asking agent works for, with its picture from the Ikarus server
  const botChip = q => { const a = D.agent(q), b = a && (a.bot ? a : a.boss?.bot ? a.boss : null), name = b && esc(b === a ? nameOf(q) : b.name.replace(/^bot:/, ''));
    return b?.icon ? `<span class="bot" title="${b === a ? `The bot ${name} asks` : `${esc(shownName(a))} works for the bot ${name}`}"><img src="./api/icon?id=${encodeURIComponent(b.id)}&amp;v=${b.icon}" alt="">${name}</span>` : ''; };
  const word = D.word = n => { const h = D.heldOf(n); return h ? (h.going ? 'leaves' : 'held') : S.sent[n].how === 'removed' ? 'removed' : 'sent'; }; // an answer counts as sent only when the board has it
  const stateOf = q => { const s = S.sent[q.n]; return s ? (s.how === 'removed' ? 'gone' : 'done') : q.closed ? 'gone' : q.kind === 'action' ? 'fail' : 'need'; };

  function list() { const cur = D.shown(), o = D.order(), s = D.Q.filter(q => S.sent[q.n]), shut = D.Q.filter(q => q.closed && !S.sent[q.n]);
    const tip = q => { const name = plotNameOf(q); return `${nameOf(q)} asks${name ? ' · planet ' + planetName(name) : isKnownBot(q) ? '' : ' · no planet'}`; };
    const row = q => `<button type="button" class="row qrow" data-q="${q.n}" data-state="${stateOf(q)}" aria-current="${q === cur}" title="${esc(tip(q) + ' · ' + KIND[q.kind])}"><i class="dot"></i>${plotMark(q)}<span class="n">${inline(q.title, false)}</span><span class="s">${S.sort === 'agent' ? '' : `<span class="who">${esc(nameOf(q))}</span>`}<span class="no">No. ${q.n}</span> · <span class="wd">${S.sent[q.n] ? word(q.n) : q.closed ? 'closed' : age(q)}</span></span></button>`;
    const grp = (t, m, rows) => `<section class="grp"><h3><span class="gt">${t}</span><span class="gm">${m}</span></h3>${rows}</section>`;
    return (S.sort === 'agent' ? [...new Set(o.map(D.whoKey))].map(k => { const l = o.filter(q => D.whoKey(q) === k); return grp(esc(nameOf(l[0])), `${l.length} open · ${age(l[0])}`, l.map(row).join('')); }).join('') : grp('Wait for you', `${o.length} open`, o.map(row).join('')))
      + (o.length ? '' : `<p class="none">${D.down ? 'Decisions cannot reach the board.' : 'No question waits for you.'}</p>`)
      + (shut.length ? grp('Closed on the board', shut.length, shut.map(row).join('')) : '')
      + (s.length ? grp('Answered', `${s.length} from this page`, s.map(row).join('')) : ''); }

  // One line for one answer, in a bar under the header that no view and no scroll hides. It names the question, so two answers to one agent differ.
  // The whole answer is one press away, in the Answered list.
  function receipt(n) { const q = D.byN(n), s = S.sent[n], h = D.heldOf(n), held = h && !h.going && h, more = S.held.length - 1, rm = s.how === 'removed';
    const what = rm ? `${esc(nameOf(q))} gets a notice` : `to ${esc(nameOf(q))}: ${[s.ans, s.note && 'Note: ' + esc(s.note)].filter(Boolean).join(' · ')}`;
    return `<p class="rcpt${held ? ' held' : ''}" role="status"${held ? ` data-css="--el:${((held.t - performance.now()) / 1000).toFixed(2)}s"` : ''}><b>✓</b><span><strong>No. ${n} ${held ? (rm ? 'removal held for 5 s' : 'held for 5 s') : h ? (rm ? 'removal goes to the board' : 'goes to the board') : rm ? 'removed' : 'sent'}</strong> · ${what}</span>${held && more > 0 ? `<small>+${more} held</small>` : ''}${held ? `<button type="button" class="pill undo" data-undo="${n}" title="Take it back. It leaves 5 seconds after your press. Key Z." aria-label="Undo No. ${n}: take back the ${rm ? 'removal' : 'answer'}">Undo No. ${n}</button>` : h || S.sel === n ? '' : `<button type="button" class="pill" data-q="${n}" aria-label="Show the answer to question ${n}">Show</button>`}</p>`; }
  // While an answer is held, the bar has its Undo: for the held answer in the pane, or else for the latest one. After the hold the bar stands only with the question that followed the answer.
  const top = q => { const n = q ? q.n : 0, h = D.heldOf(n) || S.held.at(-1); return h ? receipt(h.n) : S.last && S.sent[S.last.n] && n === S.last.at ? receipt(S.last.n) : ''; };
  // a board out of reach, and an answer that the board did not store, stand above the receipt until they are over
  const trouble = q => (D.down ? '<p class="rcpt fail" role="alert"><b>!</b><span><strong>Decisions cannot reach the board</strong> · Answer in the chat of the agent until the board is back.</span></p>' : '')
    + (S.fail ? `<p class="rcpt fail" role="alert"><b>!</b><span><strong>No. ${S.fail} not stored</strong> · ${esc((S.why[S.fail] ?? '').replace(/^Not stored:\s*/i, ''))}</span>${q?.n === S.fail ? '' : `<button type="button" class="pill" data-q="${S.fail}" aria-label="Show question ${S.fail}">Show</button>`}</p>` : '');
  let seenR = '';
  D.setBar = q => { bar.innerHTML = trouble(q) + top(q); paint(bar); const r = bar.querySelector('.rcpt:not(.fail)'), id = r ? r.className + '|' + (r.querySelector('strong')?.textContent || '') : ''; if (r && id !== seenR) r.classList.add('in'); seenR = id; }; // a new receipt fades in, a new render of the same one does not

  function pane(q) {
    if (!q) {
      const answered = Object.keys(S.sent).length;
      const sub = D.down ? 'Answer in the chat of the agent until the board is back.' : answered ? `${answered} answered from this page. The Answered list in the queue has each answer.` : '';
      return [`<p class="qt" id="dq-title" tabindex="-1" role="heading" aria-level="3">${D.down ? 'Decisions cannot reach the board.' : 'No question waits for you.'}</p>${sub ? `<p class="sub">${sub}</p>` : ''}`, ''];
    }
    const s = S.sent[q.n], a = D.agent(q), h = D.heldOf(q.n), who = esc(nameOf(q)), bot = botChip(q), device = DEVICE[D.device];
    const from = `<p class="from">${plotChip(q)}${a?.bot && bot ? '' : `<span class="ag">${who}</span>`}${bot}<span class="qm"><span class="w">Question </span><span class="h">No. </span>${q.n}<span class="w"> · ${KIND[q.kind]}</span> · ${s ? (h ? (h.going ? 'leaves' : 'held') : s.how === 'removed' ? 'removed' : 'answered') : q.closed ? 'closed' : age(q)}</span></p>`;
    const title = `<p class="qt" id="dq-title" tabindex="-1" role="heading" aria-level="3">${inline(q.title)}</p>`;
    if (s) return [`${from}${title}<p class="st ${s.how === 'removed' ? '' : 'ok'}">${h?.going ? 'Goes to the board' : h ? 'Held for 5 s' : s.how === 'removed' ? 'Removed from the board' : s.how === 'approved' ? '✓ Approved' : '✓ Answer sent'}</p>
${s.ans ? `<h3>${h?.going ? 'Your answer' : h ? 'Your answer, held' : 'You sent'}</h3><p class="ans">${s.ans}</p>` : ''}${s.note ? `<h3>Your note</h3><p class="ans">${esc(s.note)}</p>` : ''}
<p class="sub">${h?.going ? `${s.how === 'removed' ? 'The removal' : 'The answer'} is on its way to the board.` : h ? `Nothing left this page yet. ${s.how === 'removed' ? 'The removal' : 'The answer'} leaves 5 s after your press. Undo No. ${q.n} above takes it back.` : s.how === 'removed' ? `No answer was sent. ${who} gets a notice that you removed the question.` : `Sent from ${device}. ${who} picks the answer up.`}</p>`, foot(D, q)];
    const d = D.draft(q), why = S.why[q.n];
    return [`${from}${title}${why ? `<p class="st fail" role="alert">${esc(why)}</p>` : ''}
${!q.document && q.shots.length ? `<div class="blk b-img">${q.shots.map((p, i) => `<button type="button" class="shot" data-shot aria-label="Show screenshot ${i + 1} whole"><img alt="Screenshot ${i + 1} of ${q.shots.length}" data-img="${q.n}/${p}"></button>`).join('')}</div>` : ''}
${q.document ? '<div data-dil></div>' : q.ctx ? `<div class="blk b-ctx md">${md(q.ctx, S.raw === q.n)}</div>` : ''}
${q.rec ? `<div class="blk b-rec"><h3>Recommendation</h3><div class="md">${md(q.rec, S.raw === q.n)}</div></div>` : ''}
${q.table ? `<div class="blk b-tab">${table(q.table)}</div>` : ''}
<div class="blk b-ans"><h3>${q.kind === 'action' ? 'Approval' : 'Your answer'}</h3>${form(q, d, S.cut[q.n], S.raw === q.n)}
${q.kind === 'text' || q.kind === 'none' ? '' : `<textarea aria-label="Your own answer or a note" rows="1" maxlength="${LIMIT}" placeholder="${q.kind === 'action' ? 'Add a note' : 'Write your own answer, or add a note'}" data-note>${esc(d.note)}</textarea>${count(d.note.length, S.cut[q.n])}`}</div>
${q.closed ? '' : `<p class="sub src"><span>${a ? '' : 'The agent that asks has no session in the scene. '}Goes to the decision board as an answer from ${device}.</span><button type="button" class="pill" data-remove="1" aria-pressed="${S.confirm === q.n}">Remove</button></p>`}`, foot(D, q)];
  }
  // the card of an asker leads to its question. Fleet Heart and You lead to the whole queue only when open questions exist.
  function lead() { const o = W.sel, all = D.order(); if (card.hidden || !o) return '';
    if (o.type === 'core' || o === W.hubs.you) return all.length ? `<h3>Decisions</h3><p>${all.length === 1 ? 'One question waits' : all.length + ' questions wait'} for your decision. The oldest waits for ${age(all[0])}.</p><button type="button" class="da" data-dz>Open Decisions</button>` : '';
    const l = all.filter(q => D.agent(q) === o); return l.length ? `<h3>Decisions</h3><p>${l.length === 1 ? 'One question' : l.length + ' questions'} of ${esc(shownName(o))} wait${l.length === 1 ? 's' : ''} for your decision, for ${age(l[0])}.</p><button type="button" class="da" data-q="${l[0].n}">Answer</button>` : ''; }

  const vv = visualViewport, root = document.documentElement;
  D.grow = t => { t.style.height = 'auto'; t.style.height = min(t.scrollHeight + 2, max(120, round(vv.height * .4))) + 'px'; }; // a field is as high as its text, up to a part of the visible screen
  // iOS lays the keyboard and its input bar over the page and shrinks only the visual viewport. While it is open, the sheet fits into the visible part (decisions.css).
  let seenK = 0;
  function fit() { const kh = max(0, round(root.clientHeight - vv.height * vv.scale)), s = dz.style; // a pinch zoom shrinks the visible part too, but no keyboard covers the screen
    dz.toggleAttribute('data-kb', kh > 0);
    if (kh) for (const [k, v] of [['--kb', root.clientHeight - vv.height - vv.offsetTop], ['--vt', vv.offsetTop], ['--vh', vv.height]]) s.setProperty(k, max(0, v) + 'px');
    else for (const k of ['--kb', '--vt', '--vh']) s.removeProperty(k);
    if (kh !== seenK) { scroll.querySelectorAll('textarea').forEach(D.grow); if (!kh) dispatchEvent(new Event('resize')); seenK = kh; } // the sheet height and the scene margins measure again
    const t = document.activeElement; if (t?.tagName === 'TEXTAREA' && scroll.contains(t)) D.reveal(t); }
  // Only the text of the question scrolls, never the page, while the keyboard is open, until the whole field is clear of the fades. A field higher than the text area keeps its last line in view.
  D.reveal = t => { if (!dz.hasAttribute('data-kb')) return; const a = scroll.getBoundingClientRect(), b = t.getBoundingClientRect(), down = b.bottom - (a.bottom - 48), up = b.top - (a.top + 12);
    if (down > 0) scroll.scrollTop += down; else if (up < 0) scroll.scrollTop += max(up, down); D.fade(); };
  vv.addEventListener('resize', fit); vv.addEventListener('scroll', fit);
  D.hint = () => { const q = D.shown(), p = D.foot.querySelector('.keys'); if (q && p) p.textContent = keys(D, q); }; // only the text changes, so a press on a button is never lost
  // Decisions as a part of the screen leaves the rest to the scene: the camera and the scene hint keep clear of it
  let edge = -1;
  function clear() { const w = !dz.hidden && !S.full && !E.phone ? dz.offsetWidth : 0;
    if (w !== edge) { edge = w; document.body.style.setProperty('--dze', w + 16 + 'px'); document.body.classList.toggle('dz-wide', !E.phone && innerWidth - w < 420); }
    E.margins(); }
  // the parts around the question: header, bar, queue, chip and card
  function frame() { const q = D.shown(), l = D.order(), n = l.length, at = l.indexOf(q), c = lead();
    dz.dataset.full = S.full ? 1 : 0; dz.dataset.view = S.list ? 'list' : 'q'; $('dz-full').setAttribute('aria-pressed', String(S.full)); $('dz-queue').setAttribute('aria-pressed', String(S.list));
    document.body.classList.toggle('dz-half', !dz.hidden && !S.full);
    const navs = $('dz-navs'); if (navs) navs.hidden = n === 0 && !q;
    $('dz-pos').textContent = at < 0 ? (q ? (S.sent[q.n] ? 'answered' : 'closed') : '') : `${at + 1} of ${n}`;
    for (const b of dz.querySelectorAll('.nv')) b.disabled = n <= (at < 0 ? 0 : 1);
    D.setBar(q); cq.hidden = !c; cq.innerHTML = c;
    const limit = $('card-limit'), r = card.hidden ? null : D.reviewOf(W.sel), n0 = r ? String(r.n) : '';
    if (limit.dataset.n !== n0) { if (limit.dataset.n && n0) D.guard(); limit.dataset.n = n0; limit.querySelector('[role=alert]').hidden = true; }
    limit.hidden = !r; if (r) limit.querySelector('p').textContent = r.ctx;
    chip.firstElementChild.textContent = D.down ? '–' : n; chip.setAttribute('aria-pressed', String(!dz.hidden)); chip.classList.toggle('zero', !D.down && n === 0);
    const titleEl = $('dz-title'); titleEl.replaceChildren(document.createTextNode('Decisions'), Object.assign(document.createElement('span'), {className: 'dz-cnt', textContent: ` · ${n} open`}));
    for (const b of dz.querySelectorAll('[data-sort]')) b.setAttribute('aria-pressed', String(b.dataset.sort === S.sort));
    $('dz-body').innerHTML = list(); paint($('dz-body')); clear(); }
  let seenN = -1;
  // the text thins out above the actions only while more text is below, so the last line is whole at the end
  D.fade = () => scroll.classList.toggle('more', scroll.scrollHeight - scroll.scrollTop - scroll.clientHeight > 4); scroll.addEventListener('scroll', D.fade, {passive: true});
  function render() { const q = D.shown(), [body, ft] = pane(q);
    scroll.classList.toggle('in', (q ? q.n : 0) !== seenN); seenN = q ? q.n : 0; // a new question comes in softly, a new render of the same one does not
    D.unmount?.(); D.unmount = null;
    scroll.innerHTML = body; D.foot.innerHTML = ft; paint(scroll); D.fill(scroll); if (q?.document && !q.closed && !S.sent[q.n]) D.mount(q); D.hint(); scroll.querySelectorAll('textarea').forEach(D.grow); frame(); D.fade(); }
  // the keyboard focus goes into the question, or into the queue where the queue stands in its place
  D.auto = false; // a focus that the page sets by itself says nothing about where the operator works
  D.into = () => { const t = D.oneColumn() ? dz.querySelector('#dz-body .qrow[aria-current=true]') || $('dz-queue') : $('dq-title'); if (t) { D.auto = true; t.focus({preventScroll: true}); D.auto = false; } };
  // Render again and keep the scroll positions and, on the same question, the focused field. With `around`, the question itself stays as it is.
  D.keep = (fn, around) => { const was = D.shown(), at = [scroll.scrollTop, $('dz-body').scrollTop], a = document.activeElement, inside = a && dz.contains(a), k = inside && Object.keys(a.dataset)[0], sel = k && `#dz [data-${k}="${a.dataset[k]}"]`, caret = k && a.selectionStart;
    fn?.(); around ? frame() : render();
    scroll.scrollTop = was === D.shown() ? at[0] : 0; $('dz-body').scrollTop = at[1]; D.fade();
    const e = sel && was === D.shown() && document.querySelector(sel);
    if (e === a && document.activeElement === a) return;
    if (e && !e.disabled) { e.focus({preventScroll: true}); if (caret != null) try { e.setSelectionRange(caret, caret); } catch { /* not a text field */ } }
    else if (inside && !dz.hidden && !dz.contains(document.activeElement)) D.into(); };
}
