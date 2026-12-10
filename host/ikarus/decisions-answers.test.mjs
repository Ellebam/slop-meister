import test from 'node:test';
import assert from 'node:assert/strict';
import {standInBoard, startIkarus, question} from './decisions-board.fixture.mjs';

// Every text of a question can come from an agent that read something hostile, so each one carries markup that must show as text.
const BAD = '<img src=x onerror="window.hacked=1">';
const push = {kind: 'push', text: '', target: {branch: 'task-1', directory: '/work/repo', head: 'a'.repeat(40), remote: 'https://forge.example.test/team/repo.git'}, command: 'python3 /work/repo/deliver.py --push-only --cwd /work/repo'};
const merge = {kind: 'merge', text: '', target: {base: 'main', branch: 'main', forge: 'github', head: 'b'.repeat(40), pull_request: 7, repository: 'team/repo'}, command: `gh pr merge 7 --repo team/repo --merge ${BAD}`};
const QUESTIONS = () => [
  question(1, {title: `Which day? ${BAD} [spec](https://example.test/spec)`, context: `The release waits.\n\n- one ${BAD}\n- **two**`, recommendation: `Take **Tuesday**. ${BAD}`, options: ['Tuesday', `Thursday ${BAD}`], table: {headers: ['Day', BAD], rows: [['Tuesday', 'free']]}}),
  question(2, {title: 'Which hosts?', options: ['north', 'south', 'west'], input: {type: 'multiple'}}),
  question(3, {title: 'Which order?', options: ['docs', 'tests', 'code'], input: {type: 'rank'}}),
  question(4, {title: 'How many workers?', input: {type: 'number', min: 1, max: 9}}),
  question(5, {title: 'Which range?', input: {type: 'range', min: 0, max: 100}}),
  question(6, {title: 'What is the name?'}),
  question(7, {title: 'Approve the push and the merge', actions: [push, merge], approve_all: true}),
  question(8, {title: 'Approve one of two', actions: [push, merge], approve_all: true}),
  question(9, {title: 'Keep the route?', recommendation: 'Keep the route.', options: ['Keep', 'Drop']}),
  question(10, {title: 'Which colour?', options: ['Red', 'Blue']}),
  question(11, {title: 'Approve the merge', actions: [merge]}),
  question(12, {title: 'Note on number?', input: {type: 'number', min: 2, max: 8}}),
  question(13, {title: 'Note on range?', input: {type: 'range', min: 10, max: 20}}),
];
const STORED = {1: 'token=token-1&choice=2&note=because+%3Cb%3Eplain%3C%2Fb%3E', 2: 'token=token-2&value=1&value=3&note=', 3: 'token=token-3&value=3&value=1&value=2&note=', 4: 'token=token-4&value=3&use=yes&note=',
  5: 'token=token-5&value=1&value=100&use=yes&note=', 6: 'token=token-6&note=Call+it+gale.', 7: 'token=token-7&action=all&note=', 8: 'token=token-8&action=2&note=', 9: 'token=token-9&choice=1&note=', 10: 'token=token-10&note=later',
  11: 'token=token-11&action=1&note=', 12: 'token=token-12&value=2&note=keep+min', 13: 'token=token-13&value=10&value=20&note=keep+bounds'};

for (const viewport of [{width: 1440, height: 900}, {width: 390, height: 844}]) {
  test(`each answer type sends the form fields of the board contract, and question text shows as text, at ${viewport.width}x${viewport.height}`, {timeout: 240000}, async () => {
    const ikarus = await startIkarus(), board = await standInBoard(QUESTIONS(), [ikarus.origin]);
    ikarus.config.board = board.origin;
    try {
      const page = await ikarus.open(viewport), foot = page.locator('#dq-foot'), pane = page.locator('#dq-scroll');
      await page.waitForFunction(() => document.querySelector('#g-dz b').textContent === '13');
      await page.locator('#g-dz').click();
      // the queue gives each question by number. A press on the question is the act that switches Send on.
      const open = async number => { const row = page.locator(`#dz-body .qrow[data-q="${number}"]`); if (!await row.isVisible()) await page.locator('#dz-queue').click(); await row.click(); await page.locator('#dq-title').click(); };
      const press = selector => foot.locator(`${selector}:not([aria-disabled]):not([disabled])`).click();
      // the question that waits longest opens first, with its Markdown and with every tag of the question as text
      assert.match(await page.locator('#dq-title').innerText(), /^Which day\? <img src=x onerror="window\.hacked=1"> spec$/);
      assert.equal(await page.locator('#dq-title a').getAttribute('href'), 'https://example.test/spec');
      assert.equal(await page.locator('#dz button a').count(), 0, 'buttons never wrap an anchor element');
      assert.equal(await pane.locator('.b-ctx li b').innerText(), 'two');
      assert.equal(await pane.locator('.b-rec b').innerText(), 'Tuesday');
      assert.deepEqual(await pane.locator('.b-tab th').allInnerTexts(), ['Day', BAD]);
      await open(1); await pane.locator('.opt').nth(1).click(); await pane.locator('[data-note]').fill('because <b>plain</b>');
      assert.match(await foot.locator('[data-send]').innerText(), /^Send: Thursday <img src=x onerror="window\.hacked=1"> and your note$/);
      await press('[data-send]');
      // the receipt names the answer and the note as text too
      assert.match(await page.locator('#dz-bar').innerText(), /Thursday <img src=x onerror="window\.hacked=1"> · Note: because <b>plain<\/b>/);
      await open(2); await pane.locator('.opt').nth(0).click(); await pane.locator('.opt').nth(2).click(); await press('[data-send]');
      await open(3); for (const at of [2, 0, 1]) await pane.locator(`[data-rank="${at}"]`).click(); await press('[data-send]');
      await open(4); for (let i = 0; i < 3; i++) await pane.locator('[data-step="1"]').click(); await press('[data-send]');
      await open(5); await pane.locator('[data-rstep="lo,1"]').click(); await press('[data-send]');
      await open(6); await pane.locator('[data-text]').fill('Call it gale.'); await press('[data-send]');
      // an action question shows each stored action with its exact command and target, one button for each, and Approve all only when the board offers it
      await open(7);
      assert.deepEqual(await pane.locator('code.cmd').allInnerTexts(), [push.command, merge.command]);
      for (const part of ['team/repo', merge.target.head, 'pull request']) assert.ok((await pane.locator('.act').nth(1).innerText()).includes(part), part);
      assert.deepEqual(await foot.locator('[data-approve]').evaluateAll(all => all.map(button => button.dataset.approve)), ['1', '2', 'all']);
      await press('[data-approve="all"]');
      await open(8); await press('[data-approve="2"]');
      await open(9); assert.equal(await pane.locator('.opt em').innerText(), 'recommended'); await press('[data-rec]');
      // a single question without a recommendation offers no recommended tag or quick-send button; a note alone still stays available even when an option is selected
      await open(10); assert.equal(await pane.locator('.opt em').count(), 0); assert.equal(await foot.locator('[data-rec]').count(), 0);
      await pane.locator('.opt').nth(0).click(); await pane.locator('[data-note]').fill('later');
      assert.equal(await foot.locator('[data-send]').count(), 1); assert.equal(await foot.locator('[data-only]').count(), 1);
      await press('[data-only]');
      await open(11);
      assert.deepEqual(await foot.locator('[data-approve]').evaluateAll(all => all.map(button => button.dataset.approve)), ['1']);
      await press('[data-approve="1"]');
      await open(12); await pane.locator('[data-note]').fill('keep min'); await press('[data-only]');
      await open(13); await pane.locator('[data-note]').fill('keep bounds'); await press('[data-only]');
      await page.waitForFunction(() => document.querySelector('#g-dz b').textContent === '0');
      const deadline = Date.now() + 20000; while (board.answers.size < 13 && Date.now() < deadline) await new Promise(resolve => setTimeout(resolve, 100));
      assert.deepEqual(Object.fromEntries(board.answers), STORED);
      assert.equal(await page.evaluate(() => window.hacked), undefined);
      assert.equal(await page.locator('#dz img[src="x"], #dz script').count(), 0);
      assert.deepEqual(ikarus.errors, []);
    } finally { await ikarus.stop(); await board.stop(); }
  });
}

test('long unbroken text wraps inside the pane without clipping badges, and Send stays one line with ellipsis on desktop and phone', {timeout: 180000}, async () => {
  const long = c => c.repeat(220), q = question(1, {title: 'T_' + 'x'.repeat(180), context: `P_${long('p')}\n\n- L_${long('l')}`, recommendation: 'R_' + long('r'), options: ['OPT1_' + long('1'), 'OPT2_' + long('2')]});
  for (const viewport of [{width: 1440, height: 900}, {width: 390, height: 844}]) {
    const ikarus = await startIkarus(), board = await standInBoard([q], [ikarus.origin]);
    ikarus.config.board = board.origin;
    try {
      const page = await ikarus.open(viewport), pane = page.locator('#dq-scroll'), foot = page.locator('#dq-foot');
      await page.waitForFunction(() => document.querySelector('#g-dz b').textContent === '1');
      await page.locator('#g-dz').click();
      const box = await pane.evaluate(el => {
        const s = el.getBoundingClientRect(), em = el.querySelector('.opt em')?.getBoundingClientRect(), kbd = el.querySelector('.opt kbd')?.getBoundingClientRect();
        return {scrollW: el.scrollWidth, clientW: el.clientWidth, emRight: em?.right ?? 0, kbdRight: kbd?.right ?? 0, sRight: s.right};
      });
      assert.ok(box.scrollW <= box.clientW, `${viewport.width} overflow: ${box.scrollW} > ${box.clientW}`);
      assert.ok(box.emRight > 0 && box.emRight <= box.sRight + 1, `${viewport.width} em clipped: ${box.emRight} > ${box.sRight}`);
      if (viewport.width >= 720) assert.ok(box.kbdRight > 0 && box.kbdRight <= box.sRight + 1, `${viewport.width} kbd clipped: ${box.kbdRight} > ${box.sRight}`);
      const oneLine = async sel => foot.locator(sel).evaluate(b => { const s = getComputedStyle(b); return {h: Math.round(b.getBoundingClientRect().height), ws: s.whiteSpace, to: s.textOverflow, ox: s.overflowX}; });
      const rec = await oneLine('[data-rec]');
      assert.ok(rec.h <= 56, `rec wrapped to ${rec.h}px`); assert.deepEqual([rec.ws, rec.to, rec.ox], ['nowrap', 'ellipsis', 'hidden']);
      await pane.locator('.opt').nth(1).click(); await pane.locator('[data-note]').fill('note');
      const send = await oneLine('[data-send]');
      assert.ok(send.h <= 56, `send wrapped to ${send.h}px`); assert.deepEqual([send.ws, send.to, send.ox], ['nowrap', 'ellipsis', 'hidden']);
      assert.deepEqual(ikarus.errors, []);
    } finally { await ikarus.stop(); await board.stop(); }
  }
});
