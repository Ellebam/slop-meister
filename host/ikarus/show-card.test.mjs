import test from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import {tapped, startIkarus, launchBrowser} from './decisions-board.fixture.mjs';

function attachFakeMacStream(origin, onShow) {
  let req, res, buf = '', ev = '';
  const ready = new Promise((resolve, reject) => {
    req = http.get(`${origin}/api/sender-commands?sender=mac`, response => {
      res = response;
      if (response.statusCode !== 200) return reject(Error(`status ${response.statusCode}`));
      response.setEncoding('utf8');
      response.on('data', chunk => {
        buf += chunk;
        for (let nl; (nl = buf.indexOf('\n')) >= 0;) {
          const line = buf.slice(0, nl).trim(); buf = buf.slice(nl + 1);
          if (line.startsWith('event:')) ev = line.slice(6).trim();
          else if (line.startsWith('data:')) {
            const payload = line.slice(5).trim();
            if (ev === 'ping') resolve();
            else if (ev === 'show') {
              const data = JSON.parse(payload);
              Promise.resolve(onShow(data)).then(reason => {
                if (reason === null) return;
                const body = JSON.stringify({reqId: data.reqId, ok: !reason, reason});
                const post = http.request(`${origin}/api/sender-result`, {method: 'POST', headers: {'Content-Type': 'application/json', 'Content-Length': Buffer.byteLength(body)}}, r => r.resume());
                post.on('error', () => {}); post.end(body);
              });
            }
            ev = '';
          } else if (line === '') ev = '';
        }
      });
    });
    req.on('error', reject);
  });
  return {ready, close: () => { res?.destroy(); req?.destroy(); }};
}

test('desktop shows session + bot buttons, hides session offline, preserves failure notice on mid-click Mac drop, and phone opens the same sessions', {timeout: 180000}, async () => {
  const ORCA_ID = '00000000-aaaa-4bbb-8ccc-000000000001';
  const BOT_PNG = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==';
  const browser = await launchBrowser();
  const ikarus = await startIkarus({host: 'mac', sessions: [
    {id: 'mac:bot:Arlo', host: 'mac', name: 'Arlo', tool: 'Claude Code', role: 'bot', status: 'connected', plot: 'bots', botId: ORCA_ID, icon: BOT_PNG},
    {id: 'mac:term-one', host: 'mac', name: 'one-tool', tool: 'Antigravity', status: 'connected', plot: 'hollow', turn: 'open', manager: 'Arlo', managerHost: 'mac'},
    {id: 'mac:term-solo', host: 'mac', name: 'solo', tool: 'Codex', status: 'connected', plot: 'hollow', turn: 'open'},
    {id: 'mac:term-orph', host: 'mac', name: 'orph', tool: 'Codex', status: 'orphaned', plot: 'hollow', manager: 'Arlo', managerHost: 'mac'},
  ], contexts: [], browser});
  const shown = [];
  let mode = '', stream;
  stream = attachFakeMacStream(ikarus.origin, data => {
    shown.push({host: data.host, handle: data.handle});
    if (mode === 'drop') { stream.close(); return null; }
    return mode;
  });
  const select = (page, name) => page.evaluate(n => window.__ikarus.select(window.__ikarus.W.agents.find(a => a.name === n)), name);
  const controls = page => page.evaluate(() => ({
    actions: !document.getElementById('card-actions').hidden,
    session: document.getElementById('card-orca-session').checkVisibility() ? document.getElementById('card-orca-session').textContent : null,
    bot: document.getElementById('card-orca').checkVisibility() ? [document.getElementById('card-orca').textContent, document.getElementById('card-orca').getAttribute('href')] : null,
    err: document.getElementById('card-orca-err').checkVisibility() ? document.getElementById('card-orca-err').textContent : null,
  }));
  try {
    await stream.ready;
    const desk = await ikarus.open({width: 1440, height: 900});
    await desk.waitForFunction(() => window.__ikarus?.W?.canShow === true && window.__ikarus.W.agents.length >= 5);

    await select(desk, 'Arlo');
    assert.deepEqual(await controls(desk), {actions: true, session: null, bot: ['Open in Orca', 'orca://bot/' + ORCA_ID], err: null});

    await select(desk, 'one-tool');
    assert.deepEqual(await controls(desk), {actions: true, session: 'Open in Orca', bot: ['Open Arlo in Orca', 'orca://bot/' + ORCA_ID], err: null});
    const twoBoxes = await desk.evaluate(() => {
      const card = document.getElementById('card').getBoundingClientRect(), s = document.getElementById('card-orca-session').getBoundingClientRect(), b = document.getElementById('card-orca').getBoundingClientRect();
      return {sH: s.height, bH: b.height, inside: s.left >= card.left && s.right <= card.right && b.left >= card.left && b.right <= card.right, overlap: !(s.right <= b.left + 0.5 || b.right <= s.left + 0.5 || s.bottom <= b.top + 0.5 || b.bottom <= s.top + 0.5)};
    });
    assert.ok(twoBoxes.sH >= 44 && twoBoxes.bH >= 44 && twoBoxes.inside && !twoBoxes.overlap, JSON.stringify(twoBoxes));

    // Offline viewer connection (W.link === false) hides session button; reconnect restores it.
    await desk.evaluate(() => { window.__ikarus.W.link = false; });
    await desk.waitForFunction(() => document.getElementById('card-orca-session').hidden);
    await desk.evaluate(() => { window.__ikarus.W.link = true; });
    await desk.waitForFunction(() => !document.getElementById('card-orca-session').hidden);

    await desk.locator('#card-orca-session').click();
    await desk.waitForFunction(() => !document.getElementById('card-orca-session').hasAttribute('aria-busy'));
    assert.deepEqual(shown, [{host: 'mac', handle: 'term-one'}]);
    assert.equal((await controls(desk)).err, null);

    for (const [reason, words] of [['gone', 'This session is closed in Orca. Choose another agent.'], ['timeout', /did not answer in time\. Try again/], ['offline', /cannot be reached now\. Check/], ['busy', /Try again in a moment/], ['failed', /could not open it\. Look for the agent in Orca/], ['<b>x</b>', /could not open it/]]) {
      mode = reason;
      await desk.locator('#card-orca-session').click();
      await desk.locator('#card-orca-err', {hasText: words}).waitFor({state: 'visible'});
    }
    // The button follows the link only when the card fills itself again.
    for (const link of [false, true]) {
      await desk.evaluate(on => { window.__ikarus.W.link = on; }, link);
      await desk.waitForFunction(on => document.getElementById('card-orca-session').hidden !== on, link);
    }
    assert.match((await controls(desk)).err, /could not open it/, 'the reason stays while the card refreshes');

    await select(desk, 'orph');
    assert.deepEqual(await controls(desk), {actions: true, session: null, bot: ['Open Arlo in Orca', 'orca://bot/' + ORCA_ID], err: null});

    // Mid-click Mac disconnect on a solo agent hides the session button but keeps the reason visible across refreshes.
    await select(desk, 'solo');
    assert.deepEqual(await controls(desk), {actions: true, session: 'Open in Orca', bot: null, err: null});
    // A request that hangs ends by itself, and Open works again on every agent.
    await desk.route('**/api/show', () => {});
    await desk.locator('#card-orca-session').click();
    await desk.locator('#card-orca-err', {hasText: 'Orca cannot be reached now'}).waitFor({state: 'visible', timeout: 20000});
    await desk.unroute('**/api/show');
    mode = ''; shown.length = 0;
    await select(desk, 'one-tool');
    await desk.locator('#card-orca-session').click();
    await desk.waitForFunction(() => !document.getElementById('card-orca-session').hasAttribute('aria-busy'));
    assert.deepEqual(shown, [{host: 'mac', handle: 'term-one'}]);
    await select(desk, 'solo');
    mode = 'drop';
    await desk.locator('#card-orca-session').click();
    await desk.locator('#card-orca-err', {hasText: 'Orca cannot be reached now'}).waitFor({state: 'visible'});
    await desk.locator('#card-orca-session').waitFor({state: 'hidden'});
    assert.deepEqual(await controls(desk), {actions: true, session: null, bot: null, err: 'Orca cannot be reached now. Check that the Mac and the host of this agent are on, then try again.'});
    await select(desk, 'Arlo');
    assert.equal((await controls(desk)).err, null);

    const opened = [];
    const phoneStream = attachFakeMacStream(ikarus.origin, ({host, handle}) => { opened.push({host, handle}); return ''; });
    try {
      await phoneStream.ready;
      const phone = await ikarus.open({width: 390, height: 844});
      await phone.waitForFunction(() => window.__ikarus?.W?.canShow === true && window.__ikarus.W.agents.length >= 5);
      for (const [name, handle] of [['one-tool', 'term-one'], ['solo', 'term-solo']]) {
        await select(phone, name);
        const bot = name === 'solo' ? null : ['Open Arlo in Orca', 'orca://bot/' + ORCA_ID];
        assert.deepEqual(await controls(phone), {actions: true, session: 'Open in Orca on Mac', bot, err: null});
        await tapped(phone, () => phone.locator('#card-orca-session').tap());
        await phone.waitForFunction(() => !document.getElementById('card-orca-session').hasAttribute('aria-busy'));
        assert.deepEqual(opened.splice(0), [{host: 'mac', handle}]);
        assert.equal((await controls(phone)).err, null);
      }
      assert.deepEqual(ikarus.errors, []);
    } finally { phoneStream.close(); }
  } finally { stream.close(); await ikarus.stop(); await browser.close(); }
});

const bots = ['Ariel', 'Basil'].map(name => ({
  id: 'mac:bot:' + name, host: 'mac', name, role: 'bot', plot: 'bots', tool: 'Codex', status: 'connected', botId: 'bot-' + name,
}));
const worker = {id: 'mac:term-one', host: 'mac', name: 'agent-one', tool: 'Codex', status: 'connected', plot: 'hollow', managerHost: 'mac', manager: 'Ariel'};

for (const [width, height] of [[1440, 900], [390, 844]]) {
  test(`agent card controls at ${width}px act only on their own targets`, {timeout: 90000}, async () => {
    const ikarus = await startIkarus({sessions: [...bots, worker]});
    const shown = [];
    const stream = attachFakeMacStream(ikarus.origin, ({handle}) => { shown.push(handle); return ''; });
    try {
      await stream.ready;
      const page = await ikarus.open({width, height});
      const phone = width === 390;
      const press = locator => phone ? tapped(page, () => locator.tap()) : locator.click();
      const card = page.locator('#card'), link = page.locator('#card-orca');
      await page.evaluate(() => {
        window.links = [];
        document.addEventListener('click', event => {
          const a = event.target.closest('a');
          if (a && !event.defaultPrevented) { event.preventDefault(); window.links.push(a.href); }
        });
      });
      const links = () => page.evaluate(() => window.links.splice(0));
      await press(page.locator('#b-board'));
      await press(page.locator('#board-body .row', {hasText: 'Basil'}));
      await link.waitFor();
      const box = await link.boundingBox();
      const margin = [(await card.boundingBox()).x + 20, box.y + box.height / 2];
      if (phone) await tapped(page, () => page.touchscreen.tap(...margin));
      else await page.mouse.click(...margin);
      assert.deepEqual(await links(), [], 'blank margin beside the label must be inert');
      await press(link);
      assert.deepEqual(await links(), ['orca://bot/bot-Basil']);
      await press(page.locator('#card-close'));
      assert.equal(await card.isVisible(), false);
      await press(page.locator('#board-body .row', {hasText: 'agent-one'}));
      const session = page.locator('#card-orca-session');
      await session.waitFor();
      const cdp = phone && await page.context().newCDPSession(page);
      if (phone) {
        const grip = await page.locator('#card-grip').boundingBox();
        const point = {x: width / 2, y: grip.y + grip.height / 2};
        await cdp.send('Input.dispatchTouchEvent', {type: 'touchStart', touchPoints: [point]});
        await cdp.send('Input.dispatchTouchEvent', {type: 'touchMove', touchPoints: [{...point, y: point.y - 80}]});
        await page.waitForTimeout(200); // Lift at rest so Chromium does not treat the next tap as a fling stop.
        await cdp.send('Input.dispatchTouchEvent', {type: 'touchEnd', touchPoints: []});
        assert.ok((await card.boundingBox()).y < grip.y - 50);
        for (const full of ['true', 'false']) {
          await press(page.locator('#card-full'));
          assert.equal(await page.locator('#card-full').getAttribute('aria-pressed'), full);
        }
      }
      await press(session);
      await page.waitForFunction(() => !document.getElementById('card-orca-session').hasAttribute('aria-busy'));
      assert.deepEqual(shown, ['term-one']);
      assert.deepEqual(await links(), []);
      await press(link);
      assert.deepEqual(await links(), ['orca://bot/bot-Ariel']);

      // The card reuses the anchor when a snapshot changes this worker's manager.
      const target = await link.boundingBox();
      const x = target.x + target.width / 2, y = target.y + target.height / 2;
      if (phone) await cdp.send('Input.dispatchTouchEvent', {type: 'touchStart', touchPoints: [{x, y}]});
      else { await page.mouse.move(x, y); await page.mouse.down(); }
      await ikarus.publish([...bots, {...worker, manager: 'Basil'}]);
      await link.filter({hasText: 'Open Basil in Orca'}).waitFor();
      if (phone) await cdp.send('Input.dispatchTouchEvent', {type: 'touchEnd', touchPoints: []});
      else await page.mouse.up();
      assert.deepEqual(await links(), [], 'a held press must not open the replacement bot');
      await press(link);
      assert.deepEqual(await links(), ['orca://bot/bot-Basil']);
      await link.press('Enter');
      assert.deepEqual(await links(), ['orca://bot/bot-Basil']);
      await press(page.locator('#b-focus'));
      await page.locator('#b-follow').waitFor();
      assert.equal(await card.isVisible(), false);
      assert.deepEqual(await links(), []);
      assert.deepEqual(shown, ['term-one']);
      assert.deepEqual(ikarus.errors, []);
    } finally { stream.close(); await ikarus.stop(); }
  });
}
