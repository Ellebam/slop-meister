// Shared phone bottom-sheet vertical resize handle and Full screen toggle for #board, #card, and #dz.
const MIN_FRAC = 0.24, MAX_FRAC = 0.88;
const clamp = (v, lo, hi) => v < lo ? lo : v > hi ? hi : v;
const round = Math.round;

export function attachSheet({panel, grip, fullBtn, defaultFrac, initialHeight, initialFull, onChange, onLayout}) {
  let frac = typeof initialHeight === 'number' ? clamp(initialHeight, MIN_FRAC, MAX_FRAC) : defaultFrac;
  let full = Boolean(initialFull);
  // Decisions owns its own #dz-full toggle and data-full attribute; read live DOM state when no fullBtn is attached here.
  const isFull = () => fullBtn ? full : panel.dataset.full === '1';

  const bounds = () => {
    const vh = Math.max(200, innerHeight), rect = panel.getBoundingClientRect();
    const bottomGap = Math.max(8, vh - rect.bottom);
    const maxPx = Math.max(200, Math.min(round(vh * MAX_FRAC), vh - bottomGap - 64));
    const minPx = Math.min(maxPx, Math.max(180, round(vh * MIN_FRAC)));
    return {vh, minPx, maxPx};
  };

  function apply(save = false) {
    const {vh, minPx, maxPx} = bounds();
    const px = clamp(round(vh * frac), minPx, maxPx);
    const pct = round(px / vh * 100);
    panel.style.setProperty('--sh', px + 'px');
    if (fullBtn) {
      panel.dataset.full = full ? '1' : '0';
      fullBtn.setAttribute('aria-pressed', String(full));
    }
    if (grip) {
      grip.setAttribute('aria-valuenow', String(pct));
      grip.setAttribute('aria-valuetext', `${px} px, ${pct} percent of screen height`);
    }
    if (save) {
      frac = Math.round((px / vh) * 1e4) / 1e4;
      onChange?.({height: frac, full: isFull()});
    }
    onLayout?.();
  }

  if (grip) {
    grip.addEventListener('pointerdown', e => {
      if (e.button || isFull()) return;
      e.preventDefault();
      grip.focus({preventScroll: true});
      grip.setPointerCapture(e.pointerId);
      const startY = e.clientY, startH = panel.getBoundingClientRect().height;
      document.body.classList.add('sheet-drag');
      const move = ev => {
        const vh = Math.max(200, innerHeight);
        frac = clamp((startH + (startY - ev.clientY)) / vh, MIN_FRAC, MAX_FRAC);
        apply(false);
      };
      const done = () => {
        grip.removeEventListener('pointermove', move);
        document.body.classList.remove('sheet-drag');
        apply(true);
      };
      grip.addEventListener('pointermove', move);
      grip.addEventListener('lostpointercapture', done, {once: true});
    });
    grip.addEventListener('dblclick', () => { if (isFull()) return; frac = defaultFrac; apply(true); });
    grip.addEventListener('keydown', e => {
      if (isFull()) return;
      const k = e.key, step = (e.shiftKey ? 96 : 32) / Math.max(200, innerHeight);
      if (k === 'ArrowUp') frac = clamp(frac + step, MIN_FRAC, MAX_FRAC);
      else if (k === 'ArrowDown') frac = clamp(frac - step, MIN_FRAC, MAX_FRAC);
      else if (k === 'Home') frac = MIN_FRAC;
      else if (k === 'End') frac = MAX_FRAC;
      else if (k === 'Enter') frac = defaultFrac;
      else return;
      e.preventDefault(); e.stopPropagation();
      apply(true);
    });
  }

  if (fullBtn) {
    fullBtn.addEventListener('click', () => { full = !full; apply(true); });
  }

  addEventListener('resize', () => apply(false));
  apply(false);

  return {
    apply: () => apply(false),
    isFull,
    setFull(v, save = true) { full = Boolean(v); if (!fullBtn) panel.dataset.full = full ? '1' : '0'; apply(save); },
    setHeight(h, save = true) { frac = typeof h === 'number' ? clamp(h, MIN_FRAC, MAX_FRAC) : defaultFrac; apply(save); },
    getState: () => ({height: frac, full: isFull()}),
  };
}
