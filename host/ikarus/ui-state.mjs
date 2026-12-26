// Browser-local UI state for Ikarus panels and controls: one validated JSON object under localStorage.
export const UI_STATE_KEY = 'ikarus-ui-state';
export const LEGACY_DZ_WIDTH_KEY = 'ikarus-decisions-width';

const PANELS = new Set(['board', 'dz']);
const BOARD_SORTS = new Set(['group', 'state', 'name']);
const DZ_SORTS = new Set(['wait', 'agent']);
const MODES = new Set(['project', 'machine', 'boss']);
const MAX_ID = 256;

const obj = v => v && typeof v === 'object' && !Array.isArray(v) ? v : {};
const has = (o, k) => Object.prototype.hasOwnProperty.call(o, k);
const pick = (o, k, set, fallback) => has(o, k) && set.has(o[k]) ? o[k] : fallback;
const bool = (o, k, fallback) => has(o, k) && typeof o[k] === 'boolean' ? o[k] : fallback;
const legacyStep = (o, k) => has(o, k) && Number.isInteger(o[k]) && o[k] >= 0 && o[k] <= 2 ? o[k] : null;
const ratio = v => { const n = typeof v === 'number' ? v : typeof v === 'string' && v.trim() !== '' ? Number(v) : NaN;
  const r = Math.round(n * 1e4) / 1e4; return Number.isFinite(r) && r > 0 && r <= 1 ? r : null; };
const idOf = (o, k) => has(o, k) && typeof o[k] === 'string' && o[k].length > 0 && o[k].length <= MAX_ID ? o[k] : null;

// Migrate legacy 3-step size (0/1/2) cleanly into height/full only when new fields are absent.
const sheetHeight = o => { const h = ratio(has(o, 'height') ? o.height : null); if (h !== null) return h;
  return legacyStep(o, 'size') === 1 ? 0.7 : null; };
const sheetFull = o => has(o, 'full') ? bool(o, 'full', false) : legacyStep(o, 'size') === 2;

export function sanitizeUiState(raw, legacyWidth = null) {
  const root = obj(raw), board = obj(has(root, 'board') ? root.board : null), dz = obj(has(root, 'dz') ? root.dz : null);
  const card = obj(has(root, 'card') ? root.card : null), view = obj(has(root, 'view') ? root.view : null);
  return {
    panel: pick(root, 'panel', PANELS, null),
    board: {height: sheetHeight(board), full: sheetFull(board), sort: pick(board, 'sort', BOARD_SORTS, 'group')},
    dz: {full: bool(dz, 'full', false), width: ratio(has(dz, 'width') ? dz.width : null) ?? ratio(legacyWidth) ?? 0.5, height: ratio(has(dz, 'height') ? dz.height : null), sort: pick(dz, 'sort', DZ_SORTS, 'wait')},
    card: {height: sheetHeight(card), full: sheetFull(card), id: idOf(card, 'id')},
    view: {mode: pick(view, 'mode', MODES, 'project'), auto: bool(view, 'auto', true), labels: bool(view, 'labels', true)},
  };
}

function defaultStorage() {
  try { return globalThis.localStorage ?? null; } catch { return null; }
}

export function createUiState(storage = defaultStorage()) {
  let raw = null, legacy = null;
  if (storage) {
    try { const text = storage.getItem(UI_STATE_KEY); if (text) raw = JSON.parse(text); } catch { /* corrupt or blocked storage falls back to defaults */ }
    try { legacy = storage.getItem(LEGACY_DZ_WIDTH_KEY); } catch { /* blocked storage falls back to defaults */ }
  }
  let state = sanitizeUiState(raw, legacy);
  return {
    get: () => state,
    update(fn) {
      fn(state);
      state = sanitizeUiState(state);
      if (storage) try { storage.setItem(UI_STATE_KEY, JSON.stringify(state)); } catch { /* blocked or full storage degrades to in-memory */ }
      return state;
    },
  };
}
