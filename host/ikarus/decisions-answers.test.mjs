import test from 'node:test';
import assert from 'node:assert/strict';
import {crc32, deflateSync} from 'node:zlib';
import {standInBoard, startIkarus, question} from './decisions-board.fixture.mjs';

// A real PNG of one colour as base64, so the browser decodes it as a screenshot.
const png = (width, height, rgb) => {
  const chunk = (type, data) => { const body = Buffer.concat([Buffer.from(type), data]), size = Buffer.alloc(4), sum = Buffer.alloc(4); size.writeUInt32BE(data.length); sum.writeUInt32BE(crc32(body)); return Buffer.concat([size, body, sum]); };
  const head = Buffer.alloc(13); head.writeUInt32BE(width, 0); head.writeUInt32BE(height, 4); head.set([8, 2, 0, 0, 0], 8);
  const row = Buffer.from([0, ...Array.from({length: width}, () => rgb).flat()]);
  return Buffer.concat([Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]), chunk('IHDR', head), chunk('IDAT', deflateSync(Buffer.concat(Array(height).fill(row)))), chunk('IEND', Buffer.alloc(0))]).toString('base64');
};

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

test('a question shows its screenshots as small pictures above its recommendation at phone and desktop size, a tap shows one whole, and a screenshot of another type shows nothing', {timeout: 240000}, async () => {
  const wide = png(1200, 700, [40, 120, 200]), tall = png(390, 800, [200, 80, 40]);
  const ikarus = await startIkarus(), board = await standInBoard([
    question(7, {title: 'Which layout ships?', context: 'Both layouts are ready.', recommendation: 'Take A, it reads faster.', options: ['A', 'B'], images: [wide, tall, wide, tall].map((data, i) => ({position: i + 1, type: 'image/png', bytes: 1, data}))}),
    // the list names an SVG, and the board sends text that is no base64 for a PNG: the page shows neither
    question(8, {title: 'A question with bad screenshots', images: [{position: 1, type: 'image/svg+xml', bytes: 1, data: wide}, {position: 2, type: 'image/png', bytes: 1, data: '<svg onload=alert(1)>'}]}),
  ], [ikarus.origin]);
  ikarus.config.board = board.origin;
  try {
    for (const viewport of [{width: 1440, height: 900}, {width: 390, height: 844}]) {
      const page = await ikarus.open(viewport), shots = '#dq-scroll .b-img img';
      await page.locator('#g-dz').waitFor(); await page.waitForFunction(() => document.querySelector('#g-dz b').textContent === '2');
      await page.locator('#g-dz').click();
      assert.equal(await page.locator('#dq-title').innerText(), 'Which layout ships?');
      await page.waitForFunction(s => { const l = [...document.querySelectorAll(s)]; return l.length === 4 && l.every(i => i.complete && i.naturalWidth > 0); }, shots);
      assert.deepEqual(await page.locator(shots).evaluateAll(l => l.map(i => i.alt)), [1, 2, 3, 4].map(n => `Screenshot ${n} of 4`));
      // before any scroll, the row stands whole in the pane, above the context and the recommendation, in both sizes of the panel
      for (const full of [false, true]) {
        if (full) await page.locator('#dz-full').click();
        const row = await page.evaluate(s => { const pane = document.querySelector('#dq-scroll'), box = e => { const {left, right, top, bottom, width} = e.getBoundingClientRect(); return {left, right, top, bottom, width}; };
          return {pane: box(pane), sideways: pane.scrollWidth > pane.clientWidth, scrolled: pane.scrollTop, title: box(document.querySelector('#dq-title')), rec: box(pane.querySelector('.b-rec')), ctx: box(pane.querySelector('.b-ctx')), shots: [...document.querySelectorAll(s)].map(box)}; }, shots);
        const label = JSON.stringify({viewport, full, row}), [head] = row.shots;
        assert.ok(!row.sideways && row.scrolled === 0, label);
        for (const [i, shot] of row.shots.entries()) {
          assert.ok(shot.width >= 60 && shot.width <= 120 && shot.top === head.top && (!i || shot.left >= row.shots[i - 1].right), label);
          assert.ok(shot.left >= row.pane.left && shot.right <= row.pane.right && shot.top >= row.title.bottom && shot.bottom <= Math.min(row.pane.bottom, row.rec.top, row.ctx.top), label);
        }
      }
      // a tap shows the screenshot whole over the page. A tap closes it on the phone, Escape on the desktop, and Decisions stays open.
      await page.locator('#dq-scroll .shot').first().click();
      const whole = page.locator('#dz-shot img');
      await whole.waitFor();
      assert.match(await whole.getAttribute('src'), /^data:image\/png;base64,/);
      const box = await whole.boundingBox();
      assert.ok(box.x >= 0 && box.y >= 0 && box.x + box.width <= viewport.width && box.y + box.height <= viewport.height, `the whole screenshot fits the screen: ${JSON.stringify(box)}`);
      if (viewport.width < 720) await page.locator('#dz-shot').click(); else await page.keyboard.press('Escape');
      await page.locator('#dz-shot').waitFor({state: 'detached'});
      assert.equal(await page.locator('#dz').isHidden(), false);
      // the other question shows no screenshot that the board could not prove to be a PNG or JPEG
      await page.locator('#dz [data-nav="1"]').click();
      await page.locator('#dq-scroll', {hasText: 'Screenshot 1 of 1 did not load from the board.'}).waitFor();
      assert.equal(await page.locator(shots).count(), 0);
      await page.close();
    }
    // the page asked for each screenshot once per page load, never for the SVG, and a look at a screenshot sends no answer
    const reads = board.requests.filter(r => r.path.startsWith('/api/image/')).map(r => r.path).sort();
    assert.deepEqual(reads, ['7/1', '7/2', '7/3', '7/4', '8/2'].flatMap(key => [`/api/image/${key}`, `/api/image/${key}`]));
    assert.equal(board.answers.size, 0);
    assert.deepEqual(ikarus.errors, []);
  } finally { await ikarus.stop(); await board.stop(); }
});

test('a screenshot that failed to load tries again on the next view, and one of a question that left the board goes from the page', {timeout: 120000}, async () => {
  const ikarus = await startIkarus(), board = await standInBoard([question(7, {title: 'Which layout ships?', options: ['A', 'B'], images: [{position: 1, type: 'image/png', bytes: 1, data: png(390, 300, [40, 120, 200])}]})], [ikarus.origin]);
  ikarus.config.board = board.origin;
  try {
    const page = await ikarus.open({width: 390, height: 844}), img = '#dq-scroll .b-img img', chip = page.locator('#g-dz');
    let cut = true; // the phone loses its connection during the first load only
    await page.route('**/api/image/**', route => { if (cut) { cut = false; return route.abort(); } return route.continue(); });
    await chip.waitFor(); await page.waitForFunction(() => document.querySelector('#g-dz b').textContent === '1');
    await chip.click();
    await page.locator('#dq-scroll', {hasText: 'Screenshot 1 of 1 did not load from the board.'}).waitFor();
    await chip.click(); await page.locator('#dz').waitFor({state: 'hidden'}); await chip.click();
    await page.waitForFunction(s => document.querySelector(s)?.naturalWidth > 0, img);
    await page.locator('#dq-scroll .shot').click(); await page.locator('#dz-shot img').waitFor();
    // another view answers the question: the whole view closes and the closed question shows no screenshot
    board.open.delete(7); board.closed.set(7, 'taken');
    await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
    await page.locator('#dz-shot').waitFor({state: 'detached'});
    await page.locator('#dq-scroll', {hasText: 'This question is no longer open on the board.'}).waitFor();
    assert.equal(await page.locator('#dq-scroll .b-img, #dq-scroll img').count(), 0);
    assert.equal(board.requests.filter(r => r.path === '/api/image/7/1').length, 1); // the cut load never reached the board
    assert.deepEqual(ikarus.errors, ['Failed to load resource: net::ERR_FAILED']);
  } finally { await ikarus.stop(); await board.stop(); }
});

for (const viewport of [{width: 390, height: 844}, {width: 1440, height: 900}]) for (const colorScheme of ['light', 'dark']) {
  test(`Super cryptic survives a failed send without leaking a draft or approving at ${viewport.width}x${viewport.height} ${colorScheme}`, {timeout: 120000}, async t => {
    const ikarus = await startIkarus(), board = await standInBoard(QUESTIONS().filter(q => [1, 7].includes(q.number)), [ikarus.origin]);
    t.after(async () => { await ikarus.stop(); await board.stop(); });
    ikarus.config.board = board.origin;
    const page = await ikarus.open(viewport), bar = page.locator('#dz-bar');
    await page.emulateMedia({colorScheme});
    assert.ok(await page.evaluate(s => matchMedia(`(prefers-color-scheme: ${s})`).matches, colorScheme));
    await page.waitForFunction(() => document.querySelector('#g-dz b').textContent === '2');
    await page.locator('#g-dz').click();
    const button = page.getByRole('button', {name: 'Super cryptic', exact: true});
    const tap = async () => {
      assert.ok(await button.evaluate(b => {
        const r = b.getBoundingClientRect();
        return r.height >= 44 && r.left >= 0 && r.right <= innerWidth && r.top >= 0 && r.bottom <= innerHeight
          && b.scrollWidth <= b.clientWidth && document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2) === b;
      }));
      await (viewport.width === 390 ? button.tap() : button.click());
    };
    const note = page.locator('[data-note]');
    await page.locator('.opt').nth(1).click();
    await note.fill('private draft');
    const pending = Promise.withResolvers(), posts = [];
    await page.route('**/api/answer/*', route => {
      posts.push(route.request().postData());
      return posts.length === 1 ? pending.resolve(route) : route.continue();
    });
    await tap();
    assert.match(await bar.innerText(), /No\. 1 goes to the board/);
    const first = await pending.promise;
    assert.equal(await button.getAttribute('aria-disabled'), 'true');
    await button.evaluate(b => b.click());
    const body = 'token=token-1&note=Super+cryptic%2C+did+not+understand+anything.';
    assert.deepEqual(posts, [body]); assert.equal(await page.locator('#g-dz b').innerText(), '1');
    await first.abort();
    await bar.getByRole('alert').filter({hasText: 'not stored'}).waitFor();
    await bar.locator('[data-q="1"]').click();
    assert.match(await page.locator('#dq-scroll [role=alert]').innerText(), /cannot reach the board/);
    assert.ok(await page.locator('[data-one="1"]').isChecked());
    assert.equal(await note.inputValue(), 'private draft');
    await tap();
    await bar.filter({hasText: 'No. 1 sent'}).waitFor();
    await page.locator('#dq-title').click();
    assert.equal(await page.locator('[data-approve]').count(), 3);
    await tap();
    await bar.filter({hasText: 'No. 7 sent'}).waitFor();
    assert.deepEqual(posts, [body, body, body.replace('token-1', 'token-7')]);
    assert.equal(await button.count(), 0);
  });
}
