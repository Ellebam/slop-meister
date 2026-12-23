import test from 'node:test';
import assert from 'node:assert/strict';
import {startIkarus, launchBrowser} from './decisions-board.fixture.mjs';
import {orcaTerminalTarget} from './card.mjs';

const BOT_PNG = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==';
const bot = (name, extra = {}) => ({id: `mac:bot:${name}`, host: 'mac', name, tool: 'Claude Code', role: 'bot', status: 'connected', plot: 'bots', icon: BOT_PNG, ...extra});
const worker = (name, extra = {}) => ({id: `mac:term-${name}`, host: 'mac', name, tool: 'Claude Code', status: 'connected', plot: 'hollow', turn: 'open', manager: 'Arlo', managerHost: 'mac', ...extra});

const ORCA_ID = '00000000-aaaa-4bbb-8ccc-000000000001', LONG = 'L' + 'o'.repeat(62) + 'g';
const FLEET = [
  bot('Bobbin', {role: 'dispatcher', botId: 'access-request'}),
  bot(LONG, {botId: 'long-1'}),
  worker('long-crew', {manager: LONG}),
  worker('bobbin-crew', {manager: 'Bobbin'}),
  worker('solo', {manager: '', managerHost: ''}),
  worker('lead', {}), worker('lead-crew', {manager: 'lead'}),
  bot('Arlo', {botId: ORCA_ID, manager: 'Bobbin', managerHost: 'mac', tokenUse: {claude: 74300000}}),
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

test('orcaTerminalTarget maps only live non-bot agents from session id without extra fields', () => {
  const target = change => orcaTerminalTarget({type: 'agent', bot: false, state: 'work', status: 'connected', machine: {id: 'spruce'}, id: 'spruce:term_abc-123', ...change});
  assert.deepEqual(target({}), {host: 'spruce', handle: 'term_abc-123'});
  assert.deepEqual(target({status: 'stale'}), {host: 'spruce', handle: 'term_abc-123'}, 'Orca itself says whether a session of a late host is still there');
  for (const change of [{bot: true}, {state: 'gone'}, {status: 'disconnected'}, {status: 'orphaned'}, {status: undefined}, {type: 'project'},
    {id: 'a0'}, {id: 'mac:term_abc'}, {id: 'spruce:remote'}, {id: 'spruce:term/bad'}]) assert.equal(target(change), null, JSON.stringify(change));
  assert.equal(orcaTerminalTarget(null), null);
});

const orcaLink = page => page.evaluate(() => {
  const a = document.getElementById('card-orca'), bar = document.getElementById('card-actions');
  return a.checkVisibility() && !bar.hidden ? [a.textContent, a.getAttribute('href')] : null;
});

const orcaStyle = page => page.evaluate(() => {
  const a = document.getElementById('card-orca'), s = getComputedStyle(a);
  return {
    height: a.getBoundingClientRect().height, font: parseFloat(s.fontSize), touchAction: s.touchAction,
    border: [s.borderTopWidth, s.borderRightWidth, s.borderBottomWidth, s.borderLeftWidth],
    shadow: s.boxShadow, outline: s.outlineStyle, decor: s.textDecorationLine,
    bg: s.backgroundImage, ts: s.textShadow, tr: s.transform, outsideBody: !document.getElementById('card-body').contains(a),
  };
});

async function verifyOrcaLink(ikarus, label, viewport) {
  const page = await ikarus.open(viewport);
  await page.waitForFunction(() => window.__ikarus.W.agents.length >= 11);
  const link = async name => { await openCard(page, name); return orcaLink(page); };
  const touch = viewport.width < 720;
  assert.equal(await page.evaluate(() => document.body.classList.contains('touch')), touch, label);
  assert.deepEqual(await link('Arlo'), ['Open in Orca', 'orca://bot/' + ORCA_ID], label);
  assert.equal(await page.evaluate(() => document.getElementById('card-orca').hasAttribute('target')), false, label);

  // Ikarus-style button metrics on both desktop and phone: borderless glow, no underline, >= 44 px tap target.
  const rest = await orcaStyle(page);
  assert.equal(rest.outsideBody, true, `${label} button outside card-body`);
  assert.ok(rest.height >= 44, `${label} tap height ${rest.height}`);
  assert.equal(rest.touchAction, 'manipulation', label);
  assert.deepEqual(rest.border, ['0px', '0px', '0px', '0px'], `${label} borderless`);
  assert.equal(rest.shadow, 'none', `${label} no box-shadow`);
  assert.equal(rest.decor, 'none', `${label} no hyperlink underline`);
  assert.match(rest.bg, /radial-gradient/, `${label} rest radial glow`);
  assert.notEqual(rest.ts, 'none', `${label} rest text glow`);
  if (touch) assert.ok(rest.font >= 14, `${label} font ${rest.font}`);

  // Visible borderless keyboard focus glow differs from rest.
  await page.evaluate(() => document.getElementById('card-orca').focus({focusVisible: true}));
  const focused = await orcaStyle(page);
  assert.equal(focused.outline, 'none', `${label} focus stays borderless`);
  assert.equal(focused.shadow, 'none', `${label} focus has no box-shadow`);
  assert.match(focused.bg, /radial-gradient/, `${label} focus radial glow`);
  assert.notEqual(focused.bg, rest.bg, `${label} focus glow must differ from rest`);
  assert.notEqual(focused.ts, rest.ts, `${label} focus text glow must differ from rest`);
  await page.evaluate(() => document.getElementById('card-orca').blur());

  assert.deepEqual(await link('one-tool'), ['Open Arlo in Orca', 'orca://bot/' + ORCA_ID], label);
  // a bot without a usable id, its worker, a worker without a manager and a worker under another worker have no control
  for (const name of ['Bobbin', 'bobbin-crew', 'solo', 'lead-crew']) {
    assert.equal(await link(name), null, `${label} ${name}`);
    assert.equal(await page.evaluate(() => document.getElementById('card-actions').hidden), true, `${label} ${name} hides actions`);
  }
  assert.equal(await page.evaluate(() => document.getElementById('card-orca').hasAttribute('href')), false, label);

  assert.deepEqual(await link('long-crew'), [`Open ${LONG} in Orca`, 'orca://bot/long-1'], label);
  const layout = await page.evaluate(() => { const card = document.getElementById('card').getBoundingClientRect(), box = id => document.getElementById(id).getBoundingClientRect();
    return {inside: ['card-orca', 'card-close'].every(id => box(id).width > 0 && box(id).left >= card.left && box(id).right <= card.right), title: box('card-title').width}; });
  assert.equal(layout.inside, true, label); assert.ok(layout.title > 40, `${label} title width ${layout.title}`);

  // Pressed state brightens glow (and suppresses transform under reduced motion) while slow press over refreshes still clicks.
  await link('Arlo');
  await page.evaluate(() => { window.orcaClicks = []; document.addEventListener('click', e => { const a = e.target.closest('a'); if (a) { e.preventDefault(); window.orcaClicks.push(a.href); } }); });
  const box = await page.locator('#card-orca').boundingBox();
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  const beforePress = await orcaStyle(page); // with the pointer on it
  await page.mouse.down();
  const pressed = await orcaStyle(page);
  assert.match(pressed.bg, /radial-gradient/, `${label} pressed radial glow`);
  assert.notEqual(pressed.bg, beforePress.bg, `${label} pressed glow must brighten`);
  assert.notEqual(pressed.ts, beforePress.ts, `${label} pressed text glow must brighten`);
  assert.equal(pressed.tr, 'none', `${label} reduced motion suppresses pressed scale`);
  // The card fills itself again while the button is down. The button follows the link only when that happens.
  // Each look sets the link, because each message of the feed sets it to true again.
  for (const link of [false, true]) await page.waitForFunction(on => { window.__ikarus.W.link = on; return document.body.dataset.link === (on ? 'live' : 'offline'); }, link);
  await page.mouse.up();
  assert.deepEqual(await page.evaluate(() => window.orcaClicks), ['orca://bot/' + ORCA_ID], label);

  // Under normal motion, pressed state applies subtle scale transform as well as brighter glow.
  await page.emulateMedia({reducedMotion: 'no-preference'});
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.down();
  const pressedMotion = await orcaStyle(page);
  await page.mouse.up();
  assert.notEqual(pressedMotion.tr, 'none', `${label} normal motion applies pressed scale`);
  await page.emulateMedia({reducedMotion: 'reduce'});

  // the selected bot leaves the fleet while its popup is open
  await page.evaluate(() => { const {W} = window.__ikarus; W.remove(W.sel); });
  await page.waitForFunction(() => document.getElementById('card-orca').hidden && document.getElementById('card-actions').hidden);
}

test('the popup of a bot and of its worker opens that bot in Orca with an Ikarus-style button on desktop and touch phone, and no other popup has a control', {timeout: 180000}, async () => {
  const ikarus = await startIkarus({host: 'mac', sessions: FLEET, contexts: [], browser});
  try {
    await verifyOrcaLink(ikarus, 'desktop', {width: 1440, height: 900});
    await verifyOrcaLink(ikarus, 'phone', {width: 390, height: 844});
    assert.deepEqual(ikarus.errors, []);
  } finally { await ikarus.stop(); }
});
