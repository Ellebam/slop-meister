// What the operator does in Decisions: presses, fields, sliders, keys, and the width of the panel.
// A send goes through D.send in decisions.mjs, which holds the rules that protect a decision.
import {esc, inline} from './decisions-md.mjs';
import {LIMIT, count, foot, ansOf, recDraft, approval, fields, quick} from './decisions-form.mjs';

const CRYPTIC = 'Super cryptic, did not understand anything.';
const {min, max, round} = Math, HALF = .5, MINW = 360;
const SWIPE = 60, REST = 500; // a swipe is at least 60 px long, and starts within half a second

export function input(D) { const {S, $, dz, dq, scroll, grip, chip, card} = D, uiState = D.E.uiState;
  // ---- the width of the panel outside Full screen: a share of the window, so it follows the window, set with the grip at its edge
  let share = uiState ? uiState.get().dz.width : HALF;
  const widest = () => innerWidth - 32, width = () => max(min(MINW, widest()), min(widest(), round(innerWidth * share - 24)));
  function size(keepIt) { const w = width(); dz.style.setProperty('--w', w + 'px'); grip.setAttribute('aria-valuenow', round(w / innerWidth * 100)); grip.setAttribute('aria-valuetext', `${w} px, ${round(w / innerWidth * 100)} percent of the window`);
    if (keepIt) { share = (w + 24) / innerWidth; uiState?.update(s => { s.dz.width = share; }); D.keep(null, true); } }
  grip.addEventListener('pointerdown', e => { if (e.button) return; e.preventDefault(); grip.focus({preventScroll: true}); grip.setPointerCapture(e.pointerId); const off = dz.getBoundingClientRect().right - e.clientX; document.body.classList.add('dz-drag');
    const move = v => { share = (v.clientX + off + 8) / innerWidth; size(); };
    grip.addEventListener('pointermove', move); grip.addEventListener('lostpointercapture', () => { grip.removeEventListener('pointermove', move); document.body.classList.remove('dz-drag'); size(true); }, {once: true}); });
  grip.addEventListener('dblclick', () => { share = HALF; size(true); });
  grip.addEventListener('keydown', e => { const k = e.key, step = (e.shiftKey ? 96 : 24) / innerWidth; if (k === 'ArrowLeft') share = (width() + 24) / innerWidth - step; else if (k === 'ArrowRight') share = (width() + 24) / innerWidth + step; else if (k === 'Home') share = 0; else if (k === 'End') share = 1; else if (k === 'Enter') share = HALF; else if (k === 'Escape') { e.stopPropagation(); return D.into(); } else return; e.preventDefault(); e.stopPropagation(); size(true); });
  addEventListener('resize', () => { size(); D.keep(null, true); });
  size();

  // ---- presses
  const refoot = q => { D.foot.innerHTML = foot(D, q); D.hint(); }; // while a field or a slider is in use, only the actions change
  document.addEventListener('click', e => {
    const t = e.target.closest('#g-dz,#dz button,#cq button'); if (!t) { if (e.target.closest('#dq')) D.unlock(); return; } const ds = t.dataset; // a press on the question itself is an act
    if (t.id === 'g-dz') return D.toggle();
    if (t.id === 'dz-close') return D.toggle(false);
    if (t.id === 'dz-full') return D.keep(() => { S.full = !S.full; uiState?.update(s => { s.dz.full = S.full; }); });
    if ('sort' in ds) return D.keep(() => { S.sort = ds.sort; uiState?.update(s => { s.dz.sort = S.sort; }); });
    if ('list' in ds) { D.keep(() => { S.list = !S.list; }); return D.into(); }
    if ('nav' in ds) return D.nav(+ds.nav);
    if ('q' in ds) return D.show(D.byN(+ds.q), !!t.closest('#dq-foot')); // the button "Next" stands where Send stands, so its question starts locked
    if ('dz' in ds) return D.toggle(true);
    if ('undo' in ds) { const h = D.heldOf(+ds.undo); if (!h) return; D.keep(() => D.undo(h)); scroll.scrollTop = 0; return D.into(); }
    const q = D.shown(); if (!q || S.sent[q.n] || q.closed) return; const d = D.draft(q), note = d.note.trim(), was = D.locked(q);
    const sends = 'cryptic' in ds || 'rec' in ds || 'approve' in ds || 'only' in ds || 'send' in ds || ds.remove === '2';
    if (!sends && t.closest('#dq')) D.unlock();
    if ('raw' in ds) return D.keep(() => { S.raw = S.raw === q.n ? 0 : q.n; });
    // an option changes in its place, so its mark moves softly and the rest of the pane stays
    if ('rank' in ds) { const i = +ds.rank, r = d.rank.indexOf(i); r >= 0 ? d.rank.splice(r, 1) : d.rank.push(i);
      for (const b of scroll.querySelectorAll('.rk')) { const at = d.rank.indexOf(+b.dataset.rank); b.classList.toggle('on', at >= 0); b.setAttribute('aria-pressed', String(at >= 0)); b.firstElementChild.textContent = at >= 0 ? at + 1 : ''; }
      return refoot(q); }
    if ('step' in ds) return D.keep(() => { d.num = d.num === null ? q.min : min(q.max, max(q.min, d.num + +ds.step)); });
    if ('rstep' in ds) return D.keep(() => { const [k, s] = ds.rstep.split(','); d.lo ??= q.min; d.hi ??= q.max; d[k] = min(q.max, max(q.min, d[k] + +s)); if (d.lo > d.hi) k === 'lo' ? d.hi = d.lo : d.lo = d.hi; });
    if ('clear' in ds) return D.keep(() => { d.num = d.lo = d.hi = null; });
    if ('remove' in ds && ds.remove !== '2') { D.keep(() => { S.confirm = ds.remove === '1' ? q.n : 0; }); (S.confirm ? D.foot.querySelector('[data-remove="0"]') : scroll.querySelector('[data-remove="1"]'))?.focus({preventScroll: true}); return; }
    if (!D.armed()) return 'shot' in ds ? undefined : D.into(); // every press below sends. A press inside the guard only puts the focus on the question. An open screenshot keeps the focus.
    if (was) { for (const b of D.foot.querySelectorAll('[data-lock]')) b.setAttribute('data-hold', ''); D.guard(); return D.unlock(); } // the first press on a locked button switches it on and sends nothing. The guard holds it, so a double press sends nothing too.
    if ('cryptic' in ds) return D.keep(() => D.send(q, 'quick', '', CRYPTIC, fields(q, {note: CRYPTIC, text: CRYPTIC}, 'only')));
    if ('rec' in ds) return D.keep(() => D.send(q, 'sent', inline(ansOf(q, recDraft(q))), note, fields(q, d, 'rec')));
    if ('approve' in ds) return D.keep(() => D.send(q, 'approved', esc(approval(q, ds.approve)), note, fields(q, d, ds.approve)));
    if ('only' in ds) return D.keep(() => D.send(q, 'sent', '', note, fields(q, d, 'only')));
    if ('send' in ds) return D.keep(() => D.send(q, 'sent', q.kind === 'text' ? esc(d.text.trim()) : inline(ansOf(q, d)), q.kind === 'text' ? '' : note, fields(q, d, 'send')));
    if ('remove' in ds) return D.keep(() => D.send(q, 'removed', '', '', []));
  });

  // ---- fields and sliders
  function live(q, d) { // a slider stays under the finger: only the readouts change until the drag ends
    const w = q.max - q.min, pc = v => (v - q.min) / w * 100, b = scroll.querySelectorAll('.read b');
    b.forEach(x => x.className = '');
    if (q.kind === 'number') { b[0].textContent = d.num; const r = scroll.querySelector('[data-num]'); r.className = ''; r.style.setProperty('--p', pc(d.num)); }
    else { b[0].textContent = d.lo; b[1].textContent = d.hi; const dual = scroll.querySelector('.dual'); dual.style.setProperty('--a', pc(d.lo)); dual.style.setProperty('--b', pc(d.hi)); scroll.querySelectorAll('[data-r]').forEach(i => { i.className = ''; i.value = d[i.dataset.r]; }); scroll.querySelector('[data-r=lo]').style.zIndex = pc(d.lo) > 50 ? 2 : 0; }
    refoot(q);
  }
  dq.addEventListener('change', e => { if ('num' in e.target.dataset || 'r' in e.target.dataset) D.keep(); });
  dq.addEventListener('input', e => {
    const t = e.target, q = D.shown(), ds = t.dataset; if (!q) return; const d = D.draft(q);
    D.unlock();
    if ('one' in ds) { d.one = +ds.one; return refoot(q); }
    if ('many' in ds) { const i = +ds.many, at = d.many.indexOf(i); if (t.checked && at < 0) d.many.push(i); else if (!t.checked && at >= 0) d.many.splice(at, 1); d.many.sort((a, b) => a - b); return refoot(q); }
    if ('num' in ds) { d.num = +t.value; return live(q, d); }
    if ('r' in ds) { d.lo ??= q.min; d.hi ??= q.max; d[ds.r] = +t.value; if (d.lo > d.hi) ds.r === 'lo' ? d.lo = d.hi : d.hi = d.lo; return live(q, d); }
    if ('note' in ds || 'text' in ds) { d['note' in ds ? 'note' : 'text'] = t.value; D.grow(t); t.nextElementSibling.outerHTML = count(t.value.length, S.cut[q.n], 'text' in ds); refoot(q); D.reveal(t); }
  });
  // a paste that does not fit is cut at the limit, and the count line says so
  dq.addEventListener('paste', e => { const t = e.target, q = D.shown(); if (q && t.tagName === 'TEXTAREA') S.cut[q.n] = (e.clipboardData?.getData('text') || '').length > LIMIT - t.value.length + t.selectionEnd - t.selectionStart; });
  // the key line names the keys of the place where the focus is
  dq.addEventListener('focusin', e => { D.hint(); if (e.target.tagName === 'TEXTAREA') D.reveal(e.target); }); dq.addEventListener('focusout', () => setTimeout(D.hint));
  // a scroll of the question, or the mouse pointer on its text, is an act. A pointer that rests on the Send button is none.
  // A sideways swipe or a sideways wheel reads nothing, so it is no act. The pointer counts by its distance from where it was, so a hand that trembles on the mouse is no act.
  let touch = null;
  scroll.addEventListener('wheel', e => { if (Math.abs(e.deltaY) > Math.abs(e.deltaX)) D.unlock(); }, {passive: true});
  scroll.addEventListener('touchstart', e => { const t = e.touches[0]; touch = [t.clientX, t.clientY]; }, {passive: true});
  scroll.addEventListener('touchmove', e => { if (!touch) return; const t = e.touches[0], dx = Math.abs(t.clientX - touch[0]), dy = Math.abs(t.clientY - touch[1]); if (dy >= 10 && dy > dx) D.unlock(); }, {passive: true});
  scroll.addEventListener('pointermove', e => { if (!S.lock || e.pointerType !== 'mouse') return; D.from ??= [e.clientX, e.clientY]; if (Math.hypot(e.clientX - D.from[0], e.clientY - D.from[1]) >= 16) D.unlock(); });

  // ---- flip: one finger that moves sideways, or a left or right arrow key, shows the next or the one before and stops at both ends. It answers nothing and is no act.
  // What a finger can move sideways itself keeps its gesture: a field, the number control and content wider than its box. A second finger, a finger that rested and a zoomed page flip nothing.
  const calm = matchMedia('(prefers-reduced-motion:reduce)'), own = t => { if (t.closest('textarea,.num,[data-dil],[role=separator]')) return true;
    for (let e = t; e && e !== dz; e = e.parentElement) if (e.scrollWidth > e.clientWidth + 1 && /auto|scroll/.test(getComputedStyle(e).overflowX)) return true; return false; };
  D.own = own;
  D.slide = (els, x) => { if (x && !calm.matches) for (const el of els) el.animate([{transform: `translateX(${x}px)`}, {transform: 'none'}], {duration: 160, easing: 'ease-out'}); };
  D.swipe = (el, els, turn) => { let mine = false; el.addEventListener('touchmove', e => { if (mine && e.cancelable) e.preventDefault(); }, {passive: false}); // without it Chromium takes a swipe for a fling and drops the next tap
   el.addEventListener('touchstart', e => { const t = e.target, {clientX: x, clientY: y} = e.touches[0], was = S.sel; if (e.touches.length > 1 || visualViewport.scale > 1.01 || own(t)) return;
    let dx = 0, dy = 0; const stop = new AbortController(), on = (type, fn) => t.addEventListener(type, fn, {passive: true, capture: true, signal: stop.signal}); // on the target, because a new render can take it out of the page
    const pull = v => { for (const c of els()) c.style.transform = v ? `translateX(${v}px)` : ''; };
    const done = go => { stop.abort(); if (!mine) return; mine = false; if (!calm.matches) pull(0); if (!go || S.sel !== was || Math.abs(dx) < max(SWIPE, Math.abs(dy)) || !turn(dx < 0 ? 1 : -1)) D.slide(els(), dx); };
    on('touchmove', m => { if (m.touches.length > 1) return done(false); dx = m.touches[0].clientX - x; dy = m.touches[0].clientY - y;
      if (!mine) { if (Math.hypot(dx, dy) < 10) return; if (Math.abs(dx) <= Math.abs(dy) || m.timeStamp - e.timeStamp > REST) return done(false); mine = true; }
      if (!calm.matches) pull(dx); });
    on('touchend', u => done(!u.touches.length)); on('touchcancel', () => done(false)); }, {passive: true}); };
  const flip = dir => D.nav(dir, true) && (D.slide(scroll.children, dir * 80), true);
  D.swipe(scroll, () => scroll.children, flip);
  visualViewport.addEventListener('resize', () => document.body.classList.toggle('zoomed', visualViewport.scale > 1.01)); // a zoomed page moves under one finger (decisions.css)

  // ---- keys for a row of quick answers: a digit chooses, Enter sends once for each press, J and K and the arrows change the question, F is Full screen. Enter never approves.
  // Escape undoes the nearest thing first: a card as in Ikarus, the field, the Remove question, the queue in place of the question, Full screen, and last Decisions.
  let here = false, pressed = null; const at = on => { if (on === here) return; here = D.here = on; if (!document.body.classList.contains('touch')) D.hint(); }; // touch hides .keys, so skipping hint avoids mutating the DOM inside pointerdown on mobile Safari
  addEventListener('pointerdown', e => { pressed = e.target; at(dz.contains(e.target) || chip.contains(e.target)); }, true); addEventListener('focusin', e => { if (!D.auto) at(dz.contains(e.target)); }, true);
  addEventListener('click', e => { if (chip.contains(e.target)) at(true); }, true); // Enter on the chip is a press of the operator too, and a click comes after the focus that a press sets
  addEventListener('keydown', e => {
    if (dz.hidden || e.target === grip) return; const t = e.target, typing = t.tagName === 'TEXTAREA', press = s => { const b = dz.querySelector(s); if (b) b.click(); };
    const k = e.key.length === 1 ? e.key.toLowerCase() : e.key; // a letter key works with Shift and with Caps Lock too
    if (here && !D.oneColumn() && !e.repeat && !e.ctrlKey && !e.metaKey && !['Enter', ' ', 'Escape', 'Shift', 'Control', 'Alt', 'Meta', 'Tab', 'CapsLock', 'ArrowLeft', 'ArrowRight', 'z', 'f', 'j', 'k'].includes(k)) D.unlock(); // a key for the question is an act, where the question is on the screen. Enter and Space go to the button in focus: a button of the question unlocks first, a queue row opens its question and reads nothing. Tab, F, J, K and the sideways arrows move the view and read nothing.
    if (k === 'Escape') { if (!card.hidden) return; e.stopImmediatePropagation();
      if (typing) D.into(); else if (S.confirm) D.keep(() => { S.confirm = 0; }); else if (D.oneColumn()) { D.keep(() => { S.list = false; }); D.into(); } else if (S.full) D.keep(() => { S.full = false; uiState?.update(s => { s.dz.full = false; }); }); else D.toggle(false);
      return; }
    if (e.altKey || (typing ? !(k === 'Enter' && (e.ctrlKey || e.metaKey)) : e.ctrlKey || e.metaKey)) return;
    if (k === 'j' || k === 'k') return D.nav(k === 'j' ? 1 : -1);
    if (k === 'f') { if (!e.repeat) D.keep(() => { S.full = !S.full; uiState?.update(s => { s.dz.full = S.full; }); }); return; }
    if (k === 'z' && S.held.length && !typing) { if (!e.repeat) { D.keep(() => D.undo(S.held.find(h => h.n === S.sel) || S.held.at(-1))); scroll.scrollTop = 0; D.into(); } return; }
    if (D.oneColumn() || !here) return; // the question is not on the screen, or the operator works in the scene, so no key answers it
    // Without a focus the browser scrolls the place of the last press, so that place decides whether the arrow is free.
    if (k === 'ArrowLeft' || k === 'ArrowRight') { if (e.shiftKey || own(t === document.body && pressed || t)) return; e.preventDefault(); e.stopImmediatePropagation(); if (!e.repeat) flip(k === 'ArrowLeft' ? -1 : 1); return; }
    if (k === 'Enter') { if (!dz.contains(t) || t.tagName === 'A') return; if (t.tagName === 'BUTTON' && !t.classList.contains('rk')) { if (e.repeat) e.preventDefault(); return; } e.preventDefault(); const b = quick(D, typing); if (!e.repeat && b && !b.hasAttribute('data-hold')) b.click(); return; } // Enter sends only from inside Decisions; a held Enter on a button answers nothing
    if (k === ' ' && e.repeat && dz.contains(t) && t.tagName === 'BUTTON') { e.preventDefault(); return; }
    if (k === 'a' || k === 'w') { const f = k === 'a' ? D.foot.querySelector('[data-approve]') : dq.querySelector('textarea'); if (f) { e.preventDefault(); f.focus(); } return; }
    if ((k === '+' || k === '=' || k === '-') && t.id !== 'ov') return press(`#dq-scroll [data-step="${k === '-' ? -1 : 1}"]`);
    if (k >= '1' && k <= '9') press(`#dq-scroll .opts > :nth-child(${k})`);
  }, true);
}
