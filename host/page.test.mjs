import test, {before, after} from 'node:test';
import assert from 'node:assert/strict';
import {execFile} from 'node:child_process';
import {mkdtempSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pathToFileURL} from 'node:url';
import {promisify} from 'node:util';
import {chromium} from './node_modules/@playwright/test/index.mjs';

const ROOT = join(import.meta.dirname, '..'), PROGRAM = process.env.IKARUS_TEST_BINARY || join(ROOT, 'target/debug/slop');
const folder = mkdtempSync(join(tmpdir(), 'page-'));
let browser;
before(async () => { browser = await chromium.launch({channel: 'chrome'}); });
after(async () => { await browser?.close(); rmSync(folder, {recursive: true, force: true}); });

const build = async (words, name) => {
  const page = join(folder, `${name}.html`);
  await promisify(execFile)(PROGRAM, ['bloom', 'build', '--words', words, '--page', page]);
  return pathToFileURL(page).href;
};

// Runs in the page: what sticks out, what is cut off and which words are too weak to read.
const look = () => {
  const bad = [], wide = innerWidth, paint = document.createElement('canvas').getContext('2d', {willReadFrequently: true});
  const color = value => { paint.clearRect(0, 0, 1, 1); paint.fillStyle = value; paint.fillRect(0, 0, 1, 1); const [r, g, b, a] = paint.getImageData(0, 0, 1, 1).data; return [r, g, b, a / 255]; };
  const over = (top, below) => [0, 1, 2].map(i => top[i] * top[3] + below[i] * (1 - top[3]));
  const light = rgb => { const [r, g, b] = rgb.map(x => (x /= 255) <= 0.04045 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
  if (document.documentElement.scrollWidth > wide) bad.push(`the page is ${document.documentElement.scrollWidth} px wide`);
  for (const e of document.querySelectorAll('body *')) {
    const box = e.getBoundingClientRect(), style = getComputedStyle(e), name = `${e.tagName} "${e.textContent.trim().slice(0, 30)}"`;
    if (!box.width || e.closest('svg, script')) continue;
    if (!e.closest('.wide table') && (box.right > wide + 1 || box.left < -1)) bad.push(`${name} sticks out`);
    if (style.display !== 'inline' && e.clientWidth > 1 && e.scrollWidth > e.clientWidth + 1 && !e.matches('.wide')) bad.push(`${name} is cut off`);
    if (e.closest('.top') || ![...e.childNodes].some(n => n.nodeType === 3 && n.data.trim())) continue;
    const grounds = [];
    for (let p = e; p; p = p.parentElement) { const c = color(getComputedStyle(p).backgroundColor); if (c[3]) grounds.push(c); if (c[3] === 1) break; }
    const ground = grounds.reverse().reduce((below, top) => over(top, below), [255, 255, 255]);
    const [a, b] = [light(over(color(style.color), ground)), light(ground)], contrast = (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
    if (contrast < 4.5) bad.push(`${name} has contrast ${contrast.toFixed(1)}`);
  }
  return bad;
};

for (const [name, lang] of [['english', 'en'], ['german', 'de']]) {
  test(`the ${name} page fits phone, tablet and desktop in light and dark and loads nothing`, {timeout: 120000}, async () => {
    const url = await build(join(ROOT, 'fixtures/page', `${name}.txt`), name);
    await Promise.all(['light', 'dark'].map(async colorScheme => {
      const page = await browser.newPage({colorScheme}), asked = [];
      page.on('request', r => { if (!/^(data|file):/.test(r.url())) asked.push(r.url()); });
      page.on('console', m => { if (m.type() === 'error') asked.push(m.text()); });
      for (const width of [360, 390, 768, 1300, 1440, 1920]) {
        await page.setViewportSize({width, height: 900}); await page.goto(url);
        await page.evaluate(() => { document.querySelectorAll('details').forEach(d => { d.open = true; }); return document.fonts.ready; });
        assert.equal(await page.evaluate(() => document.fonts.size === 2 && [...document.fonts].every(f => f.status === 'loaded')), true, 'both letters come with the page');
        assert.deepEqual(await page.evaluate(look), [], `${width} px, ${colorScheme}`);
        // The answer line stays on the screen and never covers the last field.
        await page.evaluate(() => scrollTo(0, document.body.scrollHeight));
        const [bar, last] = await Promise.all([page.locator('.answer').boundingBox(), page.locator('textarea').last().boundingBox()]);
        assert.ok(last.y + last.height <= bar.y && bar.y + bar.height <= 901, `${width} px: the answer line covers a field`);
      }
      assert.equal(await page.locator('html').getAttribute('lang'), lang); assert.deepEqual(asked, []);
      await page.close();
    }));
  });
}

test('the answer line holds only numbers, letters and typed words, and Copy gives exactly that line', {timeout: 60000}, async () => {
  const words = join(folder, 'ask.txt'), evil = '</script><img src=x onerror="window.hit=1">; 9A';
  writeFileSync(words, `title: Three questions\ndecision: First? ${evil}\n- One ${evil} | It goes on\n- Two | It stops\ndecision: Second? | 7\n- One | It goes on\ndecision: Third?\n- One | It goes on\n`);
  const page = await (await browser.newContext({permissions: ['clipboard-read', 'clipboard-write']})).newPage();
  await page.goto(await build(words, 'ask'));
  const line = page.locator('.answer output'), state = page.locator('.answer p'), ask = n => page.locator(`.ask[data-number="${n}"]`);
  assert.equal(await line.innerText(), ''); assert.equal(await state.innerText(), 'Not answered yet: 1, 7, 8');
  assert.equal(await page.locator('.answer button').isDisabled(), true);
  // D without words is no answer. Typed words choose D.
  await ask(7).locator('input[value="D"]').check(); assert.equal(await state.innerText(), 'Not answered yet: 1, 7, 8');
  const own = 'My "own"; answer\nwith </script> & more', note = '1B; \\ note';
  await ask(7).locator('textarea').first().fill(own);
  await ask(1).locator('input[value="B"]').check(); await ask(1).locator('input[value="A"]').check(); await ask(1).locator('textarea').last().fill(note);
  assert.equal(await state.innerText(), 'Not answered yet: 8');
  const want = `1A note: ${JSON.stringify(note)}; 7D: ${JSON.stringify(own)}`;
  assert.equal(await line.textContent(), want);
  await page.locator('.answer button').click(); await page.locator('.answer p', {hasText: 'Copied.'}).waitFor();
  assert.equal(await page.evaluate(() => navigator.clipboard.readText()), want);
  assert.equal(await page.evaluate(() => window.hit), undefined);
  assert.match(await ask(1).innerText(), /<\/script><img src=x onerror="window\.hit=1">; 9A/);
  // Without the right to copy the page says so and the line stays there to be marked by hand.
  await page.evaluate(() => { navigator.clipboard.writeText = () => Promise.reject(new Error('no')); document.execCommand = () => false; });
  await page.locator('.answer button').click(); await page.locator('.answer p', {hasText: 'copy it by hand'}).waitFor();
  assert.equal(await page.evaluate(() => getSelection().toString()), want.replace(/\n/g, ' '));
});
