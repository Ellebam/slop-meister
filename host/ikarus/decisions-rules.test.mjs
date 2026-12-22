import test from 'node:test';
import assert from 'node:assert/strict';
import {md} from './decisions-md.mjs';
import {standInBoard, startIkarus, launchBrowser, question} from './decisions-board.fixture.mjs';

test('decisions-md keeps an escaped pipe in its table cell and a section word inside its link', () => {
  const cells = src => [...md(src).matchAll(/<td>(.*?)<\/td>/g)].map(m => m[1]);
  assert.deepEqual(cells('| Key | Value |\n| --- | --- |\n| a \\| b | c |'), ['a | b', 'c']);
  const link = md('See [Read this. Command: run](https://example.test/run) first. Target: main');
  assert.match(link, /<a href="https:\/\/example\.test\/run"[^>]*>Read this\. Command: run<\/a>/);
  assert.match(link, /<h4>Target<\/h4><p>main<\/p>/); assert.equal(link.includes('<h4>Command</h4>'), false);
});

let browser;
test.before(async () => { browser = await launchBrowser(); });
test.after(async () => { await browser?.close(); });

// Three questions with a recommended first option, so each has a send button at once. All data is invented.
const three = () => [1, 2, 3].map(n => question(n, {title: 'Question ' + n, recommendation: 'Take the first.', options: ['First', 'Second']}));
const HOLD = 5000;
const wait = ms => new Promise(resolve => setTimeout(resolve, ms));

// One Ikarus page with Decisions open on the question that waits longest.
async function decisions(t, questions, feed) {
  const ikarus = await startIkarus({...feed, browser}), board = await standInBoard(questions, [ikarus.origin]);
  ikarus.config.board = board.origin; t.after(async () => { await ikarus.stop(); await board.stop(); });
  const page = await ikarus.open(), count = String(questions.length);
  await page.waitForFunction(n => document.querySelector('#g-dz b').textContent === n, count);
  await page.locator('#g-dz').click();
  const posts = () => board.requests.filter(r => r.method === 'POST').map(r => r.path), chip = () => page.locator('#g-dz b').innerText();
  const on = selector => page.locator(`${selector}:not([aria-disabled]):not([disabled])`).first().click();
  const stored = async number => { const end = Date.now() + HOLD + 10000; while (!board.answers.has(number) && Date.now() < end) await wait(50); return board.answers.get(number); };
  const refresh = () => page.evaluate(() => document.dispatchEvent(new Event('visibilitychange'))); // the page reads the board again when it comes back into view
  return {ikarus, board, page, posts, chip, on, stored, refresh, title: () => page.locator('#dq-title').innerText(), bar: () => page.locator('#dz-bar').innerText()};
}

test('guard and lock: a second press after a send answers nothing, and a question that came by itself takes a send only after an act', {timeout: 120000}, async t => {
  const {page, chip, on, title} = await decisions(t, three()), send = '#dq-foot [data-rec]';
  // a double press: both presses come inside the guard time, each on the button that is there at that moment
  const twice = () => page.evaluate(selector => { for (let i = 0; i < 2; i++) document.querySelector(selector).click(); }, send);
  // the guard: the first press answers question 1, and the second lands on question 2 in the same place
  await twice(); assert.equal(await chip(), '2'); assert.equal(await title(), 'Question 2');
  // the lock: after the guard, the question that came by itself still takes no send
  await page.locator(`${send}:not([data-hold])`).waitFor();
  assert.equal(await page.locator(send).getAttribute('aria-disabled'), 'true'); assert.match(await page.locator('#dq-foot .why').innerText(), /Send is off until you scroll, choose or press once/);
  // the first press only switches Send on, and the guard holds the second
  await twice(); assert.equal(await chip(), '2'); assert.equal(await title(), 'Question 2');
  await on(send); assert.equal(await chip(), '1'); assert.equal(await title(), 'Question 3');
  // an act on the question itself switches Send on without a press on the button
  await page.locator(`${send}:not([data-hold])`).waitFor(); assert.equal(await page.locator(send).getAttribute('aria-disabled'), 'true');
  await page.locator('#dq-scroll .opt').nth(1).click();
  await on('#dq-foot [data-send]'); assert.equal(await chip(), '0');
});

test('hold and Undo: an answer stays in the page for 5 s, and Undo or the key Z gives the question back with its draft', {timeout: 120000}, async t => {
  const {page, board, posts, chip, on, stored, title, bar} = await decisions(t, three()), note = page.locator('#dq-scroll [data-note]');
  await note.fill('my reason'); await page.locator('#dq-scroll .opt').nth(1).click(); await on('#dq-foot [data-send]');
  assert.match(await bar(), /No\. 1 held for 5 s/); assert.equal(await chip(), '2');
  await page.locator('#dz-bar [data-undo="1"]').click();
  assert.equal(await title(), 'Question 1'); assert.equal(await note.inputValue(), 'my reason'); assert.equal(await page.locator('#dq-scroll .opt input').nth(1).isChecked(), true); assert.equal(await chip(), '3');
  // the question that Undo gave back is locked, so a press at once sends nothing
  await page.locator('#dq-foot [data-send]:not([data-hold])').waitFor(); await page.locator('#dq-title').click(); await on('#dq-foot [data-send]');
  await page.keyboard.press('z');
  assert.equal(await title(), 'Question 1'); assert.equal(await chip(), '3');
  await wait(HOLD + 600); assert.deepEqual(posts(), [], 'an answer that was taken back never leaves the page');
  await page.locator('#dq-title').click(); await on('#dq-foot [data-send]');
  const at = Date.now(); assert.equal(await stored(1), 'token=token-1&choice=2&note=my+reason');
  assert.ok(Date.now() - at > HOLD - 1500, 'the answer left only after its hold'); assert.equal(board.answers.size, 1);
});

test('keys: a digit chooses and Enter sends only after a press in Decisions, and Enter never approves', {timeout: 120000}, async t => {
  const merge = {kind: 'merge', text: '', target: {branch: 'main', repository: 'team/repo', pull_request: 7, head: 'b'.repeat(40), base: 'c'.repeat(40), forge: 'github'}, command: 'gh pr merge 7 --repo team/repo --merge'};
  const {page, chip, title} = await decisions(t, [question(1, {options: ['First', 'Second']}), question(2, {actions: [merge]}), question(3, {options: ['First', 'Second']})]);
  const picked = () => page.locator('#dq-scroll .opt input').evaluateAll(all => all.map(input => input.checked));
  await page.keyboard.press('2'); assert.deepEqual(await picked(), [false, true]);
  await page.keyboard.press('Enter'); assert.equal(await chip(), '2'); assert.equal(await title(), 'Question 2');
  // the approval question: no count of Enter presses approves, and the key line names no Enter
  assert.match(await page.locator('#dq-foot .keys').innerText(), /^A goes to the approval button/);
  for (let i = 0; i < 3; i++) { await wait(800); await page.keyboard.press('Enter'); }
  assert.equal(await chip(), '2'); assert.equal(await title(), 'Question 2');
  await page.keyboard.press('a'); assert.equal(await page.evaluate(() => document.activeElement.dataset.approve), '1');
  // J goes to the next question. A drag in the scene takes the keys away from Decisions without closing it.
  await page.keyboard.press('j'); assert.equal(await title(), 'Question 3');
  await page.mouse.move(1350, 250); await page.mouse.down(); await page.mouse.move(1400, 250, {steps: 4}); await page.mouse.up();
  assert.equal(await page.locator('#dz').isVisible(), true);
  assert.match(await page.locator('#dq-foot .keys').innerText(), /^Press in Decisions for the answer keys/); await page.keyboard.press('1'); await page.keyboard.press('Enter');
  assert.deepEqual(await picked(), [false, false]); assert.equal(await chip(), '2');
});

test('a page that closes inside a hold sends the held answer at once', {timeout: 120000}, async t => {
  const {page, on, stored} = await decisions(t, three());
  await on('#dq-foot [data-rec]'); const at = Date.now();
  await page.goto('about:blank');
  assert.equal(await stored(1), 'token=token-1&choice=1&note='); assert.ok(Date.now() - at < HOLD - 1000, 'the answer left before the hold ended');
});

test('an answer that the board did not store never reads as sent: the reason shows on the question and the draft stays', {timeout: 180000}, async t => {
  const {page, board, chip, on, title, bar} = await decisions(t, [1, 2, 3, 4, 5].map(n => question(n, {options: ['First', 'Second']})));
  const answer = async text => { await page.locator('#dq-title').click(); await page.locator('#dq-scroll [data-note]').fill(text); await page.locator('#dq-scroll .opt').nth(1).click(); await page.locator('#dq-foot [data-send]:not([data-hold])').waitFor(); await on('#dq-foot [data-send]'); };
  // Each change comes while the answer is held in the page: questions 1 to 3 close in another place, and question 4 gets a new token, so the board refuses its form once.
  const changes = [() => { board.open.delete(1); board.closed.set(1, 'taken'); }, () => { board.open.delete(2); board.closed.set(2, 'removed'); }, () => board.open.delete(3),
    () => { board.open.get(4).token = 'fresh-4'; board.refuse.set(4, 'this form is out of date, reload the board'); }];
  for (const [at, change] of changes.entries()) { await answer('note ' + (at + 1)); change(); await page.locator('#dz-bar', {hasText: `No. ${at + 1} not stored`}).waitFor({timeout: HOLD + 8000}); }
  assert.match(await bar(), /this form is out of date, reload the board/); assert.doesNotMatch(await bar(), /not stored[\s\S]*not stored/i); assert.equal(board.answers.size, 0);
  while (board.requests.at(-1).method !== 'GET') await wait(50); // the page reads the board again after each reply
  await page.locator('#dz-full').click(); // the whole screen has the queue beside the question
  assert.deepEqual(await page.locator('#dz-body .qrow').evaluateAll(all => all.map(row => [row.dataset.q, row.dataset.state])), [['4', 'need'], ['5', 'need'], ['1', 'gone'], ['2', 'gone'], ['3', 'gone']]);
  assert.equal(await page.locator('#dz-body .qrow[data-state="done"]').count(), 0, 'nothing reads as answered');
  for (const [number, reason] of [[1, 'another answer came first'], [2, 'the question was removed from the board'], [3, 'the question is no longer on the board']]) {
    await page.locator(`#dz-body .qrow[data-q="${number}"]`).click();
    assert.equal(await page.locator('#dq-scroll .st.fail').innerText(), `Not stored: ${reason}`);
    assert.equal(await page.locator('#dq-scroll [data-note]').inputValue(), 'note ' + number);
    assert.equal(await page.locator('#dq-foot button').count(), 0, 'a closed question has no send');
  }
  // the refused question is open, keeps its draft and has the new token from the board, so the same answer goes through
  assert.equal(await chip(), '2'); await page.locator('#dz-body .qrow[data-q="4"]').click();
  assert.equal(await title(), 'Question 4'); assert.equal(await page.locator('#dq-scroll .st.fail').innerText(), 'Not stored: this form is out of date, reload the board');
  assert.equal(await page.locator('#dq-scroll [data-note]').inputValue(), 'note 4'); assert.equal(await page.locator('#dq-scroll .opt input').nth(1).isChecked(), true);
  await on('#dq-foot [data-send]');
  await page.locator('#dz-bar', {hasText: 'No. 4 sent'}).waitFor({timeout: HOLD + 8000});
  assert.deepEqual([...board.answers], [[4, 'token=fresh-4&choice=2&note=note+4']]);
});

test('a new question that arrives while the operator types leaves the question in use where it is', {timeout: 120000}, async t => {
  const {page, board, chip, refresh, title} = await decisions(t, [question(5, {options: ['First', 'Second']}), question(6)]), note = page.locator('#dq-scroll [data-note]');
  await note.fill('half a sent'); await note.evaluate(field => { field.mark = true; field.setSelectionRange(4, 4); });
  board.open.set(2, question(2, {title: 'An older question'})); // it waits longer, so it sorts before the question in use
  await refresh(); await page.waitForFunction(() => document.querySelector('#g-dz b').textContent === '3');
  assert.equal(await title(), 'Question 5'); assert.equal(await page.locator('#dz-pos').innerText(), '2 of 3');
  assert.deepEqual(await page.evaluate(() => { const field = document.activeElement; return [field.mark, field.value, field.selectionStart]; }), [true, 'half a sent', 4]);
  await page.keyboard.type('!'); assert.equal(await note.inputValue(), 'half! a sent');
  // a question in the pane that closed in another place says so and takes no send
  board.open.delete(5); await refresh();
  await page.locator('#dq-scroll .st.fail', {hasText: 'no longer open on the board'}).waitFor();
  assert.equal(await page.locator('#dq-foot button').count(), 0); assert.equal(await chip(), '2');
});

test('Remove on a desktop browser: the question stands in place of the send buttons, and the board gets the token alone', {timeout: 120000}, async t => {
  const {page, board, chip, on, stored, bar} = await decisions(t, three()), foot = selector => page.locator('#dq-foot ' + selector);
  await page.locator('#dq-scroll [data-remove="1"]').click();
  assert.match(await foot('.why').innerText(), /Remove question 1 from the board\?/); assert.equal(await foot('[data-rec], [data-send], [data-cryptic]').count(), 0, 'nothing else can send');
  await foot('[data-remove="0"]').click(); assert.equal(await foot('[data-rec]').count(), 1); assert.equal(await chip(), '3');
  await page.locator('#dq-scroll [data-remove="1"]').click(); await on('#dq-foot [data-remove="2"]');
  assert.match(await bar(), /No\. 1 removal held for 5 s/); assert.equal(await chip(), '2');
  assert.equal(await stored(1), 'removed'); await page.locator('#dz-bar', {hasText: 'No. 1 removed'}).waitFor();
  assert.deepEqual(board.requests.filter(r => r.method === 'POST').map(r => [r.path, r.body]), [['/api/remove/1', 'token=token-1']]);
});

test('the card of an agent or bot leads to its question, also for a Run of the board host that has no environment', {timeout: 120000}, async t => {
  // question 1 waits longer and has no agent in the scene. Question 2 is of the Run that the fixture session owns on spruce. Question 3 is asked by bot:Arlo.
  const arlo = {id: 'spruce:bot:Arlo', host: 'spruce', name: 'Arlo', tool: 'Claude Code', role: 'bot', status: 'connected', plot: 'bots'};
  const ikarus = await startIkarus({host: 'spruce', aliases: {'spruce:run:run_000002': 'spruce:term-fixture'}, sessions: [arlo], browser}),
    board = await standInBoard([question(1), question(2, {environment: '', title: 'A question of spruce'}), question(3, {run: 'bot:Arlo', environment: 'spruce', plot: '', title: 'A question of Arlo'})], [ikarus.origin]);
  ikarus.config.board = board.origin; t.after(async () => { await ikarus.stop(); await board.stop(); });
  const page = await ikarus.open(); await page.waitForFunction(() => document.querySelector('#g-dz b').textContent === '3');
  await page.locator('#b-board').click(); await page.locator('#board-body button.row').filter({hasText: 'fixture'}).click();
  assert.match(await page.locator('#cq').innerText(), /One question of fixture waits for your decision/);
  await page.locator('#cq [data-q]').click();
  assert.equal(await page.locator('#dq-title').innerText(), 'A question of spruce'); assert.equal(await page.locator('#dz-pos').innerText(), '2 of 3');
  // the queue row names the agent, or the Run where no agent is in the scene
  assert.deepEqual(await page.locator('#dz-body .qrow .who').evaluateAll(all => all.map(who => who.textContent)), ['run_000001', 'fixture', 'Arlo']);
  await page.locator('#b-board').click(); await page.locator('#board-body button.row').filter({hasText: 'Arlo'}).click();
  assert.match(await page.locator('#cq').innerText(), /One question of Arlo waits for your decision/);
  await page.locator('#cq [data-q]').click();
  assert.equal(await page.locator('#dq-title').innerText(), 'A question of Arlo');
  assert.ok(!(await page.locator('#dq-scroll .src').innerText()).includes('no session in the scene'));
});

test('Enter or Space on a queue row leaves Send off on the opened locked question', {timeout: 120000}, async t => {
  const {page, chip, title} = await decisions(t, three()), send = '#dq-foot [data-rec]';
  await page.locator('#dq-title').click(); await page.locator(send).click();
  assert.equal(await title(), 'Question 2'); await page.locator(`${send}:not([data-hold])`).waitFor();
  assert.equal(await page.locator(send).getAttribute('aria-disabled'), 'true');
  await page.locator('#dz-full').click();
  const row3 = page.locator('#dz-body .qrow[data-q="3"]');
  await row3.focus(); await page.keyboard.press('Enter');
  assert.equal(await title(), 'Question 3');
  assert.equal(await page.locator(send).getAttribute('aria-disabled'), null, 'navigating directly to Q3 is not auto-locked');
  const row2 = page.locator('#dz-body .qrow[data-q="2"]');
  await row2.focus(); await page.keyboard.press('Space');
  assert.equal(await title(), 'Question 2');
  assert.equal(await page.locator(send).getAttribute('aria-disabled'), 'true', 'Enter or Space on a queue row keeps a locked question locked');
  assert.equal(await chip(), '2');
});

test('held Enter or Space on a focused button answers nothing, while one deliberate press sends', {timeout: 120000}, async t => {
  const {page, chip, title} = await decisions(t, three()), send = '#dq-foot [data-rec]';
  await page.locator('#dq-title').click(); await page.locator(send).focus();
  await page.keyboard.press('Enter');
  assert.equal(await chip(), '2'); assert.equal(await title(), 'Question 2');
  await page.locator(`${send}:not([data-hold])`).waitFor(); await page.locator('#dq-title').click();
  await page.locator(send).focus();
  for (let i = 0; i < 4; i++) {
    await wait(250);
    const prevented = await page.evaluate(() => {
      const ev = new KeyboardEvent('keydown', {key: 'Enter', repeat: true, bubbles: true, cancelable: true});
      document.activeElement.dispatchEvent(ev);
      return ev.defaultPrevented;
    });
    assert.equal(prevented, true, 'repeated Enter on focused button must be prevented');
  }
  const spacePrevented = await page.evaluate(() => {
    const ev = new KeyboardEvent('keydown', {key: ' ', repeat: true, bubbles: true, cancelable: true});
    document.activeElement.dispatchEvent(ev);
    return ev.defaultPrevented;
  });
  assert.equal(spacePrevented, true, 'repeated Space on focused button must be prevented');
  assert.equal(await chip(), '2'); assert.equal(await title(), 'Question 2');
  await page.keyboard.press('Enter');
  assert.equal(await chip(), '1'); assert.equal(await title(), 'Question 3');
});

test('a bot question with an empty environment matches only spruce, multi-host same-name bots group apart, and iconless bots show their name', {timeout: 120000}, async t => {
  const bot = (host, name) => ({id: `${host}:bot:${name}`, host, name, tool: 'Claude Code', role: 'bot', status: 'connected', plot: 'bots'});
  const ikarus = await startIkarus({host: 'mac', sessions: [bot('mac', 'Arlo')], extraHosts: [{host: 'spruce', sessions: [bot('spruce', 'Arlo'), bot('spruce', 'Bob')]}], browser});
  const board = await standInBoard([question(1, {run: 'bot:Arlo', environment: 'mac', plot: ''}), question(2, {run: 'bot:Arlo', environment: 'spruce', plot: ''}),
    question(3, {run: 'bot:Arlo', environment: '', plot: ''}), question(4, {run: 'bot:Bob', environment: 'spruce', plot: ''})], [ikarus.origin]);
  ikarus.config.board = board.origin; t.after(async () => { await ikarus.stop(); await board.stop(); });
  const page = await ikarus.open(); await page.waitForFunction(() => document.querySelector('#g-dz b').textContent === '4');
  await page.evaluate(() => window.__ikarus.select(window.__ikarus.W.agents.find(a => a.id === 'mac:bot:Arlo')));
  assert.match(await page.locator('#cq').innerText(), /One question of Arlo/); assert.equal(await page.locator('#cq [data-q]').getAttribute('data-q'), '1');
  await page.evaluate(() => window.__ikarus.select(window.__ikarus.W.agents.find(a => a.id === 'spruce:bot:Arlo')));
  assert.match(await page.locator('#cq').innerText(), /2 questions of Arlo/); assert.equal(await page.locator('#cq [data-q]').getAttribute('data-q'), '2');
  await page.locator('#g-dz').click(); await page.locator('#dz-full').click();
  for (const [n, name] of [[1, 'Arlo Mac'], [3, 'Arlo spruce'], [4, 'Bob']]) {
    await page.locator(`#dz-body .qrow[data-q="${n}"]`).click(); assert.equal(await page.locator('#dq-scroll .from .ag').innerText(), name);
  }
  assert.deepEqual(await page.locator('#dz-body .qrow .who').allInnerTexts(), ['Arlo Mac', 'Arlo spruce', 'Arlo spruce', 'Bob']);
  await page.locator('#dz-tools [data-sort="agent"]').click();
  assert.deepEqual(await page.locator('#dz-body .grp h3 .gt').allTextContents(), ['Arlo Mac', 'Arlo spruce', 'Bob']);
  assert.deepEqual(await page.locator('#dz-body .grp').evaluateAll(all => all.map(g => [...g.querySelectorAll('.qrow')].map(r => r.dataset.q))), [['1'], ['2', '3'], ['4']]);
});

test('Super cryptic leaves Undo and Z available and defers reload until the board replies', {timeout: 90000}, async t => {
  const {page, on, title, stored} = await decisions(t, three());
  const pending = Promise.withResolvers();
  await page.route('**/api/answer/2', route => pending.resolve(route));
  await on('#dq-foot [data-rec]');
  await page.locator('#dq-title').click();
  await on('#dq-foot [data-cryptic]');
  const request = await pending.promise;
  assert.ok(await page.locator('#dz-bar [data-undo="1"]').isVisible());
  await page.keyboard.press('z');
  assert.equal(await title(), 'Question 1');
  assert.equal(await page.evaluate(() => window.__ikarus.keepDrafts()), false, 'reload waits for the pending reply');
  await request.continue();
  assert.equal(await stored(2), 'token=token-2&note=Super+cryptic%2C+did+not+understand+anything.');
});
