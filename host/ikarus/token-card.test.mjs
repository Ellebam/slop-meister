import test from 'node:test';
import assert from 'node:assert/strict';
import {startIkarus, launchBrowser} from './decisions-board.fixture.mjs';

const BOT_PNG = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==';
const bot = (name, extra = {}) => ({id: `mac:bot:${name}`, host: 'mac', name, tool: 'Claude Code', role: 'bot', status: 'connected', plot: 'bots', icon: BOT_PNG, ...extra});
const worker = (name, extra = {}) => ({id: `mac:term-${name}`, host: 'mac', name, tool: 'Claude Code', status: 'connected', plot: 'hollow', turn: 'open', manager: 'Arlo', managerHost: 'mac', ...extra});

const FLEET = [
  bot('Bobbin', {role: 'dispatcher'}),
  bot('Arlo', {manager: 'Bobbin', managerHost: 'mac', tokenUse: {claude: 74300000}}),
  worker('one-tool', {tool: 'Antigravity', model: 'gemini-4-neon-high-preview-2026-12-12-very-long-model-name', tokenUse: {antigravity: 1800000}}),
  worker('multi-tool', {tokenUse: {claude: 1200000, codex: 350000, antigravity: 250000, zero: 0, bogus: 999}}),
  worker('no-tokens', {tool: 'Codex'}),
];

let browser;
test.before(async () => { browser = await launchBrowser(); });
test.after(async () => { await browser?.close(); });

async function openCard(page, name) {
  await page.evaluate(n => window.__ikarus.select(window.__ikarus.W.agents.find(a => a.name === n)), name);
  await page.locator('#card').waitFor({state: 'visible'});
  return page.evaluate(() => {
    const body = document.getElementById('card-body');
    const head = body.querySelector('.tok-total');
    const rows = [...body.querySelectorAll('.tok-list .tok-row')].map(r => [
      r.querySelector('.k')?.textContent,
      r.querySelector('.v')?.textContent,
      parseFloat(getComputedStyle(r).fontSize),
    ]);
    return {
      text: body.innerText,
      total: head ? [head.querySelector('.k')?.textContent, head.querySelector('.v')?.textContent] : null,
      rows,
      overflow: body.scrollWidth > body.clientWidth + 1,
    };
  });
}

async function verifyViewport(ikarus, label, contextOpts, safeAreas = false) {
  const ctx = await browser.newContext({...contextOpts, reducedMotion: 'reduce'});
  try {
    const page = await ctx.newPage(); page.setDefaultTimeout(60000);
    await page.goto(ikarus.origin);
    await page.waitForFunction(() => window.__ikarus?.frames > 2, null, {timeout: 60000});
    await page.evaluate(() => { const {R} = window.__ikarus, {gl} = R; R.end = () => { gl.bindFramebuffer(gl.FRAMEBUFFER, null); gl.clear(gl.COLOR_BUFFER_BIT); }; });
    if (safeAreas) {
      await page.evaluate(() => { document.documentElement.style.setProperty('--sat', '59px'); document.documentElement.style.setProperty('--sab', '34px'); });
    }
    await page.waitForFunction(() => window.__ikarus?.W?.agents?.length >= 5, null, {timeout: 30000});

    const one = await openCard(page, 'one-tool');
    assert.deepEqual(one.total, ['Token use', '1.8M'], `${label} one-tool headline`);
    assert.deepEqual(one.rows.map(([k, v]) => [k, v]), [['Antigravity', '1.8M']], `${label} one-tool rows`);
    assert.equal(one.overflow, false, `${label} one-tool long non-token value must not overflow card`);
    assert.doesNotMatch(one.text, /Claude Code|Codex/);

    const multi = await openCard(page, 'multi-tool');
    assert.deepEqual(multi.total, ['Token use', '1.8M'], `${label} multi-tool headline`);
    assert.deepEqual(multi.rows.map(([k, v]) => [k, v]), [
      ['Claude Code', '1.2M'],
      ['Codex', '350k'],
      ['Antigravity', '250k'],
    ], `${label} multi-tool rows`);
    assert.equal(multi.overflow, false, `${label} multi-tool no horizontal overflow`);
    if (safeAreas) {
      for (const [, , px] of multi.rows) assert.ok(px >= 14, `${label} phone row font >= 14px, got ${px}`);
    }

    const manager = await openCard(page, 'Arlo');
    assert.deepEqual(manager.total, ['Token use', '74.3M'], `${label} managing bot headline`);
    assert.deepEqual(manager.rows.map(([k, v]) => [k, v]), [['Claude Code', '74.3M']], `${label} managing bot rows`);
    assert.equal(manager.overflow, false, `${label} managing bot no horizontal overflow`);

    const missing = await openCard(page, 'no-tokens');
    assert.equal(missing.total, null, `${label} missing-data omits headline`);
    assert.deepEqual(missing.rows, [], `${label} missing-data omits breakdown`);
    assert.doesNotMatch(missing.text, /Token use|unknown/i, `${label} missing-data omits unknown/zero placeholders`);
  } finally { await ctx.close(); }
}

test('details card renders total and non-zero per-tool token use at 1440x900 and 393x852, including managing bot and missing data', {timeout: 180000}, async () => {
  const ikarus = await startIkarus({host: 'mac', sessions: FLEET, contexts: [], browser});
  try {
    await verifyViewport(ikarus, 'desktop 1440x900', {viewport: {width: 1440, height: 900}});
    await verifyViewport(ikarus, 'iPhone 393x852', {viewport: {width: 393, height: 852}, deviceScaleFactor: 3, hasTouch: true, isMobile: true}, true);
  } finally { await ikarus.stop(); }
});
