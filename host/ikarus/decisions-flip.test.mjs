// Flip through questions and enlarged screenshots: a sideways swipe on the phone, the left and right arrow keys on the desktop. All data is invented.
import test from 'node:test';
import assert from 'node:assert/strict';
import {standInBoard, startIkarus, launchBrowser, question} from './decisions-board.fixture.mjs';

const PHONE = {width: 390, height: 844}, DESKTOP = {width: 1440, height: 900};
const PIXEL = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==';
const images = [1, 2, 3, 4].map(position => ({position, type: 'image/png', bytes: 70, data: Buffer.concat([Buffer.from(PIXEL, 'base64'), Buffer.from([position])]).toString('base64')})); // each one has its own bytes
const long = Array.from({length: 40}, (_, i) => `Line ${i + 1} of the context.`).join('\n\n');
const wide = {headers: Array.from({length: 40}, (_, i) => 'Column ' + i), rows: [Array(40).fill('value')]};
const QUESTIONS = () => [
  question(1, {title: 'First', context: long, recommendation: 'Take A.', options: ['A', 'B'], images}),
  question(2, {title: 'Second', input: {type: 'number', min: 1, max: 9}}),
  question(3, {title: 'Third', options: ['C', 'D'], table: wide, images: [images[0], {...images[1], data: 'no picture!'}]}),
];

let browser;
test.before(async () => { browser = await launchBrowser(); });
test.after(async () => { await browser?.close(); });

async function decisions(t, viewport, motion = 'reduce') {
  const ikarus = await startIkarus({browser}), board = await standInBoard(QUESTIONS(), [ikarus.origin]);
  ikarus.config.board = board.origin; t.after(async () => { await ikarus.stop(); await board.stop(); });
  const page = await ikarus.open(viewport); page.setDefaultTimeout(30000);
  await page.emulateMedia({reducedMotion: motion});
  await page.waitForFunction(() => document.querySelector('#g-dz b').textContent === '3');
  await page.locator('#g-dz').click();
  const cdp = await page.context().newCDPSession(page), send = (type, points) => cdp.send('Input.dispatchTouchEvent', {type, touchPoints: points.map(([x, y], id) => ({x, y, id}))});
  const drag = async (from, to, steps = 8) => { await send('touchStart', [from]); for (let i = 1; i <= steps; i++) await send('touchMove', [[from[0] + (to[0] - from[0]) * i / steps, from[1] + (to[1] - from[1]) * i / steps]]); };
  const swipe = async (from, to) => { await drag(from, to); await send('touchEnd', []); };
  const middle = async selector => { const place = page.locator(selector).first(); await place.scrollIntoViewIfNeeded(); const b = await place.boundingBox(); return [b.x + b.width / 2, b.y + b.height / 2]; };
  // a swipe over one element, 180 px to the left for the next one and to the right for the one before
  const over = async (selector, dir) => { const [, y] = await middle(selector); await swipe([195 + dir * 90, y], [195 - dir * 90, y]); };
  const title = () => page.locator('#dq-title').innerText(), at = async (word, label) => assert.equal(await title(), word, label);
  // no answer left the page, also not after the wait for Undo, and nothing in the page failed
  const quiet = async () => { assert.equal(await page.locator('#g-dz b').innerText(), '3'); assert.equal(await page.locator('#dz-bar .rcpt').count(), 0);
    assert.deepEqual(board.requests.filter(r => r.method !== 'GET'), []); assert.equal(board.answers.size, 0); assert.deepEqual(ikarus.errors, []); };
  return {page, board, send, drag, swipe, over, middle, title, at, quiet};
}
const shot = page => page.locator('#dz-shot span').innerText();
const shows = (page, nth) => page.waitForFunction(n => { const o = document.querySelector('#dz-shot img'); return !o.hidden && o.src === document.querySelectorAll('.shot img')[n].src; }, nth - 1); // the picture itself, not only its position
const openShot = async page => { await page.waitForFunction(() => { const l = [...document.querySelectorAll('.shot img')]; return l.length === 4 && l.every(i => i.naturalWidth); }); await page.locator('.shot').nth(1).click(); await page.locator('#dz-shot img').waitFor(); };

test('phone: a sideways swipe flips the enlarged screenshots, follows the finger and stops at both ends', {timeout: 120000}, async t => {
  const {page, send, drag, swipe, at, quiet} = await decisions(t, PHONE, 'no-preference'), left = () => swipe([300, 400], [100, 400]), right = () => swipe([100, 400], [300, 400]);
  await openShot(page); assert.equal(await shot(page), '2 of 4');
  await drag([300, 400], [200, 400]); await page.waitForFunction(() => new DOMMatrix(getComputedStyle(document.querySelector('#dz-shot img')).transform).e === -100); // the picture follows the finger
  await send('touchEnd', []); assert.equal(await shot(page), '3 of 4'); await shows(page, 3);
  await left(); assert.equal(await shot(page), '4 of 4'); await left(); assert.equal(await shot(page), '4 of 4');
  for (const place of ['3 of 4', '2 of 4', '1 of 4', '1 of 4']) { await right(); assert.equal(await shot(page), place); }
  await page.touchscreen.tap(195, 400); await page.locator('#dz-shot').waitFor({state: 'detached'});
  await at('First', 'the question behind the screenshot stays'); await quiet();
});

test('desktop: the arrow keys flip the enlarged screenshots, a held key flips one, and Escape closes', {timeout: 120000}, async t => {
  const {page, at, quiet} = await decisions(t, DESKTOP), press = key => page.keyboard.press(key), yaw = () => page.evaluate(() => { window.__ikarus.cs.auto = false; return window.__ikarus.cam.yaw; });
  await openShot(page); const before = await yaw();
  for (const [key, place] of [['ArrowRight', '3 of 4'], ['ArrowRight', '4 of 4'], ['ArrowRight', '4 of 4'], ['ArrowLeft', '3 of 4'], ['ArrowLeft', '2 of 4'], ['ArrowLeft', '1 of 4'], ['ArrowLeft', '1 of 4']]) { await press(key); assert.equal(await shot(page), place); await shows(page, +place[0]); }
  await page.keyboard.down('ArrowRight'); for (let i = 0; i < 4; i++) await page.keyboard.down('ArrowRight'); await page.keyboard.up('ArrowRight');
  assert.equal(await shot(page), '2 of 4'); assert.equal(await yaw(), before, 'the galaxy does not turn');
  await press('Escape'); await page.locator('#dz-shot').waitFor({state: 'detached'}); await at('First');
  await press('j'); await at('Second', 'J works right after the screenshot is closed'); await press('k'); await at('First');
  await press('ArrowRight'); await at('Second', 'after Escape the arrows flip the questions again');
  await press('ArrowRight'); await page.locator('#dq-scroll [data-note]').click(); await page.keyboard.type('jkfz'); assert.equal(await page.locator('#dq-scroll [data-note]').inputValue(), 'jkfz'); await at('Third'); await quiet();
});

// Each case opens the first screenshot of the third question. Its second one did not load.
const OPEN = {
  'a letter does not change the question behind it, and the arrows still flip it': async ({page, press, at}) => {
    for (const key of ['j', 'k', 'f', 'z']) { await press(key); await at('Third', key); assert.equal(await page.locator('#dz').getAttribute('data-full'), '0', key); assert.equal(await shot(page), '1 of 2', key); }
    await press('ArrowRight'); assert.match(await shot(page), /^2 of 2/); await press('ArrowLeft'); assert.equal(await shot(page), '1 of 2');
    await press('Escape'); await closed(page); await press('k'); await at('Second'); },
  'the arrows flip the questions after one that did not load': async ({page, press, at}) => {
    await press('ArrowRight'); assert.match(await shot(page), /^2 of 2 · did not load/); await press('Escape'); await closed(page); await press('ArrowLeft'); await at('Second'); },
  'Enter closes it, also right after a flip to the question': async ({page, press, at}) => {
    await press('Escape'); await closed(page); await press('ArrowLeft'); await at('Second'); await press('ArrowRight'); await page.locator('.shot').first().click(); await press('Enter'); await closed(page); await at('Third');
    await press('ArrowLeft'); await at('Second'); await press('j'); await at('Third'); await press('k'); await at('Second'); },
  'Tab stays on it': async ({page, press}) => { await press('Shift+Tab'); await press('Enter'); await closed(page); },
  'Z takes back the answer to the question before': async ({page, press, at, board}) => {
    await press('Escape'); await closed(page); await press('k'); await at('Second'); await press('+'); await page.waitForTimeout(800); await page.locator('#dq-foot [data-send]').click(); await at('Third');
    await page.locator('.shot').first().click(); await press('z'); await closed(page); await at('Second'); await page.waitForTimeout(5600); assert.equal(board.answers.size, 0); },
  'the arrows flip on when the board closes the question': async ({page, press, at, board}) => {
    const mine = board.open.get(3); board.open.delete(3); board.closed.set(3, 'taken'); await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange'))); await closed(page);
    await press('ArrowLeft'); await at('Second'); board.open.set(3, mine); await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange'))); await page.waitForFunction(() => document.querySelector('#g-dz b').textContent === '3'); },
};
const closed = page => page.locator('#dz-shot').waitFor({state: 'detached', timeout: 5000});
for (const [name, run] of Object.entries(OPEN)) test('desktop, an open screenshot: ' + name, {timeout: 60000}, async t => {
  const it = await decisions(t, DESKTOP), {page, at, quiet} = it, press = key => page.keyboard.press(key);
  await press('k'); await at('Third'); await page.waitForFunction(() => document.querySelector('.shot img')?.naturalWidth && document.querySelectorAll('.shot').length === 1);
  await page.locator('.shot').click(); assert.equal(await shot(page), '1 of 2'); await run({...it, press}); await quiet();
});

// The buttons of the question lie below the open screenshot.
for (const button of ['cryptic', 'send']) test(`phone: a double tap on an enlarged screenshot over the button "${button}" sends nothing, a later tap does`, {timeout: 60000}, async t => {
  const {page, board, at, quiet} = await decisions(t, PHONE); await page.locator('.opt').nth(1).click();
  const b = await page.locator(`#dq-foot [data-${button}]`).boundingBox(), x = b.x + b.width / 2, y = b.y + b.height / 2, tap = () => page.touchscreen.tap(x, y);
  await openShot(page); await page.waitForTimeout(800); await tap(); await tap(); await closed(page); await at('First'); await page.waitForTimeout(5600); await quiet();
  await page.locator('.shot').first().click(); await tap(); await closed(page); await page.waitForTimeout(800); await tap(); await page.waitForTimeout(5600);
  assert.equal(board.answers.size, 1); assert.match(board.answers.get(1), button === 'cryptic' ? /Super\+cryptic|Super%20cryptic/ : /token-1/);
});

test('phone: a sideways swipe flips the questions, keeps the draft, sends nothing, and leaves the other gestures alone', {timeout: 120000}, async t => {
  const {page, over, middle, swipe, send, at, quiet} = await decisions(t, PHONE), note = page.locator('#dq-scroll [data-note]');
  await page.locator('#dz-full').click();
  await over('#dq-title', -1); await at('First', 'it stops at the first question');
  assert.ok(await page.locator('#dq-scroll').evaluate(s => [...s.children].every(c => !c.style.transform)), 'the question does not follow the finger with reduced motion');
  await note.fill('my reason'); await page.locator('.opt').nth(1).click();
  await over('#dq-title', 1); await at('Second');
  assert.equal(await page.evaluate(() => document.getAnimations().filter(a => a.playState === 'running' && a.effect.target?.closest?.('#dz')).length), 0, 'no sliding with reduced motion');
  // the number control, a field and a wide table keep their own gestures
  const [, line] = await middle('[data-num]'), slider = await page.locator('[data-num]').boundingBox(); await swipe([slider.x + 12, line], [slider.x + slider.width * .6, line]);
  await page.waitForFunction(() => +document.querySelector('.num .read b').textContent > 3); await at('Second', 'the slider moves under the finger');
  await over('.num .read', 1); await at('Second', 'number control'); await over('#dq-scroll [data-note]', 1); await at('Second', 'text field');
  await over('#dq-title', 1); await at('Third'); await over('#dq-title', 1); await at('Third', 'it stops at the last question');
  await over('.tw td', 1); await page.waitForFunction(() => document.querySelector('#dq-scroll .tw').scrollLeft > 0); await over('.tw td', -1); await at('Third', 'a wide table scrolls');
  await over('#dq-title', -1); await over('#dq-title', -1); await at('First');
  assert.equal(await note.inputValue(), 'my reason'); assert.equal(await page.locator('.opt input').nth(1).isChecked(), true);
  // up and down scrolls, a finger that rested or a second finger flips nothing
  await page.locator('#dq-scroll').evaluate(s => { s.scrollTop = 0; });
  await swipe([195, 600], [215, 300]); await page.waitForFunction(() => document.querySelector('#dq-scroll').scrollTop > 100); await at('First', 'scroll');
  await page.locator('#dq-scroll').evaluate(s => { s.scrollTop = 0; });
  await send('touchStart', [[250, 600]]); for (const p of [[232, 588], [215, 500], [180, 300]]) await send('touchMove', [p]); await send('touchEnd', []); await at('First', 'a thumb arc that goes up');
  const [, y] = await middle('#dq-title');
  await send('touchStart', [[300, y]]); await page.waitForTimeout(650); await send('touchMove', [[100, y]]); await send('touchEnd', []); await at('First', 'a finger that rested');
  await send('touchStart', [[300, y]]); await send('touchStart', [[300, y], [300, y + 60]]); await send('touchMove', [[100, y], [100, y + 60]]); await send('touchEnd', []); await at('First', 'two fingers');
  // the grip still sets the height of the sheet
  await page.locator('#dz-full').click(); const height = () => page.locator('#dz').evaluate(e => e.offsetHeight), was = await height(), [gx, gy] = await middle('#dz-sheet-grip');
  await swipe([gx, gy], [gx + 120, gy - 100]); assert.ok(await height() > was + 60); await at('First', 'grip');
  await page.waitForTimeout(5600); await quiet();
});

test('desktop: the arrow keys flip the questions only in Decisions, keep the draft, send nothing, and leave the other keys alone', {timeout: 120000}, async t => {
  const {page, at, quiet} = await decisions(t, DESKTOP), press = key => page.keyboard.press(key), note = page.locator('#dq-scroll [data-note]');
  await press('ArrowLeft'); await at('First', 'it stops at the first question');
  await note.fill('my reason'); await press('ArrowLeft'); await page.keyboard.type('!'); assert.equal(await note.inputValue(), 'my reaso!n', 'an arrow in a field moves the cursor');
  // an option in focus: one press flips, and the choice stays
  await page.locator('.opt').nth(1).click(); await press('ArrowRight'); await at('Second');
  await press('Enter'); await quiet(); // the question that came in takes no send for a moment
  await press('ArrowLeft'); await at('First'); assert.equal(await note.inputValue(), 'my reaso!n'); assert.equal(await page.locator('.opt input').nth(1).isChecked(), true);
  await page.keyboard.down('ArrowRight'); for (let i = 0; i < 4; i++) await page.keyboard.down('ArrowRight'); await page.keyboard.up('ArrowRight'); await at('Second', 'a held key flips once');
  // the slider keeps its keys
  await page.locator('[data-num]').focus(); await press('ArrowRight'); await press('ArrowRight'); await at('Second'); assert.equal(await page.locator('.num .read b').innerText(), '3');
  await page.locator('#dq-title').click(); await press('ArrowRight'); await at('Third'); await press('ArrowRight'); await at('Third', 'it stops at the last question');
  await page.locator('.tw td').first().click(); await press('ArrowRight'); await page.waitForFunction(() => document.querySelector('#dq-scroll .tw').scrollLeft > 0); await at('Third', 'a wide table scrolls');
  const width = () => page.locator('#dz').evaluate(e => e.offsetWidth), was = await width(); await page.locator('#dz-grip').focus(); await press('ArrowLeft'); assert.ok(await width() < was); await at('Third', 'grip');
  // J and K still go round, and the galaxy keeps its arrows outside Decisions
  await page.locator('#dq-title').click(); await press('j'); await at('First'); await press('k'); await at('Third');
  const yaw = () => page.evaluate(() => { window.__ikarus.cs.auto = false; return window.__ikarus.cam.yaw; });
  await page.locator('#ov').focus(); const before = await yaw(); await press('ArrowRight'); assert.ok(Math.abs(await yaw() - before - .12) < .001); await at('Third');
  await page.waitForTimeout(5600); await quiet();
});
