import test from 'node:test';
import assert from 'node:assert/strict';
import {UI_STATE_KEY, LEGACY_DZ_WIDTH_KEY, sanitizeUiState, createUiState} from './ui-state.mjs';

function memoryStorage(initial = {}) {
  const data = new Map(Object.entries(initial));
  return {
    data,
    getItem: k => data.has(k) ? data.get(k) : null,
    setItem: (k, v) => { data.set(k, String(v)); },
  };
}

test('ui-state sanitizes corrupt or out-of-range values, migrates legacy width and sheet size, and survives blocked storage', () => {
  const fresh = createUiState(memoryStorage());
  assert.deepEqual(fresh.get(), {
    panel: null,
    board: {height: null, full: false, sort: 'group'},
    dz: {full: false, width: 0.5, height: null, sort: 'wait'},
    card: {height: null, full: false, id: null},
    view: {mode: 'project', auto: true, labels: true},
  });

  // One-way read fallback from legacy ikarus-decisions-width and legacy 3-step board/card size.
  const legacyStore = memoryStorage({
    [LEGACY_DZ_WIDTH_KEY]: '0.625',
    [UI_STATE_KEY]: JSON.stringify({board: {size: 1}, card: {size: 2}}),
  });
  const migrated = createUiState(legacyStore);
  assert.equal(migrated.get().dz.width, 0.625);
  assert.equal(migrated.get().board.height, 0.7);
  assert.equal(migrated.get().board.full, false);
  assert.equal(migrated.get().card.full, true);
  migrated.update(s => { s.dz.full = true; s.panel = 'dz'; });
  assert.equal(JSON.parse(legacyStore.data.get(UI_STATE_KEY)).dz.width, 0.625);
  assert.equal(legacyStore.data.get(LEGACY_DZ_WIDTH_KEY), '0.625');

  // Corrupt JSON, prototype pollution keys, and out-of-range values fall back safely.
  const hostile = JSON.parse('{"__proto__":{"polluted":true},"panel":"evil","board":{"height":9,"full":"yes","sort":"x"},"dz":{"full":"yes","width":2.5,"height":-1,"sort":"bad"},"card":{"height":0,"full":1,"id":"' + 'a'.repeat(300) + '"},"view":{"mode":"nope","auto":0,"labels":"no"}}');
  assert.deepEqual(sanitizeUiState(hostile, '0'), fresh.get());
  assert.equal(sanitizeUiState({dz: {width: 0.00001}}, '0.00001').dz.width, 0.5);
  assert.equal(({}).polluted, undefined);
  assert.deepEqual(createUiState(memoryStorage({[UI_STATE_KEY]: '{not-json'})).get(), fresh.get());

  // Blocked storage degrades to in-memory without throwing.
  const blocked = createUiState({getItem() { throw Error('SecurityError'); }, setItem() { throw Error('QuotaExceeded'); }});
  blocked.update(s => { s.panel = 'board'; s.board.height = 0.65; s.board.full = true; s.view.mode = 'boss'; });
  assert.equal(blocked.get().panel, 'board');
  assert.equal(blocked.get().board.height, 0.65);
  assert.equal(blocked.get().board.full, true);
  assert.equal(blocked.get().view.mode, 'boss');
});
