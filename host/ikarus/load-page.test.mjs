import test from 'node:test';
import assert from 'node:assert/strict';
import {standInBoard, startIkarus, launchBrowser, question} from './decisions-board.fixture.mjs';

let browser;
test.before(async () => { browser = await launchBrowser(); });
test.after(async () => { await browser?.close(); });

const SHOTS = process.env.IKARUS_SHOTS;
const TEXT = 'The page could not load completely.';

test('a page whose script did not arrive says so and loads after Try again', {timeout: 240000}, async () => {
  const ikarus = await startIkarus({browser}), board = await standInBoard([question(7)], [ikarus.origin]);
  ikarus.config.board = board.origin; await ikarus.restart();
  // The script that is missing, the address, and whether the map runs without it.
  const cases = [['app.mjs', '/'], ['gl.mjs', '/'], ['demo.mjs', '/?demo'], ['decisions.mjs', '/', true]];
  try {
    for (const viewport of [{width: 390, height: 844}, {width: 1440, height: 900}]) await Promise.all(cases.map(async ([script, path, runs]) => {
      const page = await browser.newPage({viewport}), label = `${script} at ${viewport.width}`; page.setDefaultTimeout(60000);
      try {
        let lost = 0; await page.route('**/' + script, route => { lost++; return route.abort(); });
        await page.goto(ikarus.origin + path);
        const note = page.locator('#noload'), again = note.getByRole('link', {name: 'Try again'}); await again.waitFor();
        assert.ok(lost, label); assert.equal(await note.locator('p').innerText(), TEXT, label);
        const seen = await again.evaluate(link => { const r = link.getBoundingClientRect(); return {inside: r.left >= 0 && r.top >= 0 && r.right <= innerWidth && r.bottom <= innerHeight, high: r.height >= 44, top: document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2) === link}; });
        assert.deepEqual(seen, {inside: true, high: true, top: true}, label);
        if (runs) await page.waitForFunction(() => window.__ikarus?.drawnFrames > 5);
        if (SHOTS) await page.screenshot({path: `${SHOTS}/${script}-${viewport.width}.png`});
        await page.unroute('**/' + script); await again.click();
        await page.waitForFunction(() => window.__ikarus?.frames > 5);
        if (runs) await page.locator('#g-dz').waitFor();
        assert.equal(await note.isHidden(), true, label); assert.equal(new URL(page.url()).pathname + new URL(page.url()).search, path, label);
      } finally { await page.close(); }
    }));
  } finally { await board.stop(); await ikarus.stop(); }
});

test('a page that loads never shows the note, and a slow script takes it away again', {timeout: 120000}, async () => {
  const ikarus = await startIkarus({browser}), board = await standInBoard([question(7)], [ikarus.origin]);
  ikarus.config.board = board.origin; await ikarus.restart();
  try {
    await Promise.all([['gl.mjs', '/'], ['demo.mjs', '/?demo'], ['decisions.mjs', '/', true]].map(async ([script, path, live]) => {
      const page = await browser.newPage({viewport: {width: 390, height: 844}}); page.setDefaultTimeout(60000);
      try {
        const loaded = async () => { await page.waitForFunction(() => window.__ikarus?.frames > 5); if (live) await page.locator('#g-dz').waitFor(); };
        let go, asked; const held = new Promise(resolve => { go = resolve; }), request = new Promise(resolve => { asked = resolve; });
        await page.route('**/' + script, async route => { asked(); await held; await route.continue(); });
        await page.goto(ikarus.origin + path, {waitUntil: 'commit'}); await request;
        const note = page.locator('#noload'); assert.equal(await note.isHidden(), true, script + ': the note waits');
        await note.waitFor(); go(); await note.waitFor({state: 'hidden'}); await loaded();
        await page.unroute('**/' + script); await page.reload(); await loaded();
        assert.equal(await page.evaluate(() => document.getElementById('noload').hidden), true, script);
      } finally { await page.close(); }
    }));
  } finally { await board.stop(); await ikarus.stop(); }
});
