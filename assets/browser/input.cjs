'use strict';
const fs = require('node:fs');
const net = require('node:net');
const {observePosts, safeActionPath} = require('./posts.cjs');
const LIMIT = 262144;
const DEADLINE = 55000;
// A new page and its load event must end by 50 seconds after this process started, so a slow
// connection leaves them less time. The rest of the deadline stays for the close of a failed tab.
const OPEN_BY = 50000;
const LOAD_WAIT = 5000;
const CLEAR_DELAY = 2000;
const CLOSE_WAIT = 5000;
// How long a later step waits for its page after the previous step was submitted.
const STEP_WAIT = 15000;
const POLL = 250;
// Longer input than a code is refused unread.
const CODE_LIMIT = 64;
// A page can enable its submit button from a timer after input, and Chrome delays timers to about
// a second in a tab it does not draw.
const SUBMIT_WAIT = 5000;
// A page chooses its address, and the owner-only state that keeps it has a size limit.
const ADDRESS_LIMIT = 1024;
// Only the helper's own codes leave this process, because a driver error can quote what it was sent.
// A later page can keep the username field and need its value, as Apple's password page does, so a
// username is emptied when the whole fill ends. Code and password types never include email.
const kept = field => field.types.includes('email');
// Filled steps with their documents, so the hard deadline can empty them too. A step's own clear
// empties its other fields, so after it only the kept usernames remain here.
const retained = [];
// A stalled page can stall its clear, and the caller stops waiting at 60 seconds.
const CLEAR_WAIT = 3000;
const CODES = ['WRONG_DESTINATION', 'FRAME_UNAVAILABLE', 'FIELD_UNAVAILABLE', 'SUBMIT_UNAVAILABLE',
  'CODE_TOO_LONG', 'FIELD_CHANGED', 'FRAME_CHANGED', 'PAGE_OPERATION_FAILED'];

// This function runs in the inspected page. It never focuses or types into a control.
function pageStep(_document, step) {
  try {
    const roots = [document];
    for (let i = 0; i < roots.length; i++)
      for (const e of roots[i].querySelectorAll('*')) if (e.shadowRoot) roots.push(e.shadowRoot);
    const find = selector => roots.flatMap(root => [...root.querySelectorAll(selector)]);
    const visible = e => e.checkVisibility({visibilityProperty: true, opacityProperty: true});
    if (step.mode === 'filled') return step.selectors.some(s => find(s).some(e => e.value)) ? 'FILLED' : 'EMPTY';
    // The handle reaches only the document that was filled, so a path it changed itself still gets cleared.
    if (step.mode === 'clear') {
      const {set} = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value');
      // Events let a framework drop its copy too, so a later render cannot restore the value.
      for (const field of step.fields)
        for (const node of find(field.selector)) {
          if (!node.value?.includes(field.value)) continue;
          set.call(node, '');
          node.dispatchEvent(new Event('input', {bubbles: true}));
          node.dispatchEvent(new Event('change', {bubbles: true}));
        }
      return 'CLEARED';
    }
    if (location.origin !== step.origin || location.pathname !== step.path) return 'WRONG_DESTINATION';
    if (step.mode === 'form-action') {
      const [button] = find(step.submit);
      if (!button?.form) return '';
      const attribute = (element, name) => Element.prototype.getAttribute.call(element, name);
      const action = attribute(button, 'formaction') ?? attribute(button.form, 'action');
      if (!action) return '';
      const {origin, pathname} = new URL(action, document.baseURI);
      if (origin !== step.origin || !/^\/[A-Za-z0-9._~/%-]{0,255}$/.test(pathname)) return '';
      const decoded = decodeURIComponent(pathname);
      // Short flags can occur in an ordinary route. Text inputs can hold short credentials.
      const minTokenLength = 3;
      const textTypes = ['email', 'number', 'password', 'search', 'tel', 'text', 'url'];
      const matchesField = find('input, select, textarea, button').some(({type, value}) =>
        value && (value.length >= minTokenLength || textTypes.includes(type))
        && (pathname.includes(value) || decoded.includes(value)));
      return matchesField ? '' : pathname;
    }
    const exposed = e => {
      const r = e.getBoundingClientRect(), x = r.x + r.width / 2, y = r.y + r.height / 2;
      let hit = document.elementFromPoint(x, y);
      while (hit?.shadowRoot) { const next = hit.shadowRoot.elementFromPoint(x, y); if (!next || next === hit) break; hit = next; }
      return !!hit && (hit === e || e.contains(hit) || hit.closest?.('label')?.control === e);
    };
    const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
    const nodes = step.fields.map(field => find(field.selector));
    // The effective state, because a disabled fieldset disables its controls without their own attribute.
    if (nodes.some((n, i) => n.length !== 1 || n[0].nodeName !== 'INPUT' || n[0].matches(':disabled') || n[0].readOnly || !visible(n[0]) || !exposed(n[0]) || !step.fields[i].types.includes(n[0].type))) return 'FIELD_UNAVAILABLE';
    // Two selectors for one box, as a mistyped code box list gives, would overwrite a share before the check.
    if (new Set(nodes.map(n => n[0])).size !== nodes.length) return 'FIELD_UNAVAILABLE';
    // A script can set more than maxlength allows, so the page would send a code that cannot be right.
    // Chrome ignores maxlength on a number field.
    if (nodes.some(([n], i) => n.type !== 'number' && n.maxLength >= 0 && step.fields[i].length > n.maxLength)) return 'CODE_TOO_LONG';
    const buttons = find(step.submit);
    // A disabled button often ignores the pointer until the fields hold values, so only the click needs it reachable.
    if (buttons.length !== 1 || !visible(buttons[0]) || (!buttons[0].matches(':disabled') && !exposed(buttons[0]))) return 'SUBMIT_UNAVAILABLE';
    if (step.mode === 'check') return 'READY';
    if (step.mode === 'fill') {
      for (let i = 0; i < nodes.length; i++) {
        const node = nodes[i][0];
        setter.call(node, step.fields[i].value);
        node.dispatchEvent(new Event('input', {bubbles: true}));
        node.dispatchEvent(new Event('change', {bubbles: true}));
      }
    }
    if (nodes.some((n, i) => !n[0].isConnected || n[0].value !== step.fields[i].value)) return 'FIELD_CHANGED';
    if (step.mode === 'fill') return 'FIELDS_VERIFIED';
    if (step.mode !== 'submit' || buttons[0].matches(':disabled') || !buttons[0].isConnected || !exposed(buttons[0])) return 'SUBMIT_UNAVAILABLE';
    buttons[0].click();
    return 'SUBMITTED';
  } catch { return 'PAGE_OPERATION_FAILED'; }
}

// A handle runs only in the document it came from, so a value never reaches a replacement page.
async function call(context, step) {
  const value = await context.evaluate(pageStep, step);
  if (typeof value !== 'string') throw new Error('PAGE_OPERATION_FAILED');
  return value;
}

const sleep = milliseconds => new Promise(resolve => setTimeout(resolve, milliseconds));

const onDestination = (page, step) => {
  try {
    const url = new URL(page.url());
    return url.origin === step.origin && url.pathname === step.path;
  } catch { return false; }
};

// A code that arrives by mail reaches the open fill here. The folder is owner-only, and its files stay
// until the caller deletes it, because the caller refuses page commands while it exists.
function mailed(page, sizes, {folder, wait, parent}, since) {
  return new Promise(resolve => {
    let open = true;
    const finish = (reason, code) => { open = false; clearTimeout(limit); clearInterval(alive); resolve({reason, code}); };
    const limit = setTimeout(finish, wait, 'BROWSER_CODE_TIMEOUT');
    // A stopped caller must not leave a process behind that holds a password and takes a code.
    const alive = setInterval(() => { if (process.ppid !== parent) finish('PAGE_OPERATION_FAILED'); }, 1000);
    page.on('close', () => finish('PAGE_LOST'));
    const server = net.createServer({allowHalfOpen: true}, socket => {
      let text = '';
      socket.on('error', () => {});
      socket.on('data', chunk => { if (text.length <= CODE_LIMIT) text += chunk; });
      socket.on('end', () => {
        const code = text.length > CODE_LIMIT ? 'long' : text.trim();
        const fits = /^\d+$/.test(code) && sizes.includes(code.length);
        const blocked = reason => ({result: 'BROWSER_BLOCKED', reason});
        socket.end(JSON.stringify(!open ? blocked('BROWSER_CODE_NOT_WAITING')
          : fits ? {result: 'BROWSER_CODE_ACCEPTED'}
            // Without an earlier step the code was requested before this fill, so only the caller knows when.
            : code ? blocked('BROWSER_OTP_REFUSED') : {result: 'BROWSER_CODE_WAITING', since}));
        if (open && fits) finish(undefined, code);
      });
    });
    server.on('error', () => finish('PAGE_OPERATION_FAILED'));
    server.listen(`${folder}/code.sock`);
  });
}

// Each field takes an equal part of the code, in order.
function share(step, code) {
  const width = code.length / step.fields.length;
  return {...step, fields: step.fields.map((field, i) => ({...field, value: code.slice(i * width, (i + 1) * width)}))};
}

// A named frame is the one direct child of the top page at exactly that origin and path.
function target(page, step) {
  if (!step.frame) return page;
  const matches = page.mainFrame().childFrames().filter(frame => onDestination(frame, step.frame));
  return matches.length === 1 ? matches[0] : null;
}

// Inside a frame the document's own destination is the frame's.
const inner = step => step.frame ? {...step, origin: step.frame.origin, path: step.frame.path} : step;

// The frame's document cannot see the top page, so the top page must show the frame at every control.
async function uncovered(page, frame, step) {
  const element = await frame.frameElement();
  const selectors = [...step.fields.map(field => field.selector), step.submit];
  const boxes = await Promise.all(selectors.map(async selector => (await frame.$(selector))?.boundingBox()));
  if (boxes.some(box => !box)) return 'FIELD_UNAVAILABLE';
  const points = boxes.map(box => ({x: box.x + box.width / 2, y: box.y + box.height / 2}));
  const hidden = await page.mainFrame().evaluate(([element, points]) =>
    element.checkVisibility({visibilityProperty: true, opacityProperty: true})
      ? points.findIndex(({x, y}) => {
        let hit = document.elementFromPoint(x, y);
        while (hit?.shadowRoot) { const next = hit.shadowRoot.elementFromPoint(x, y); if (!next || next === hit) break; hit = next; }
        return hit !== element;
      }) : 0, [element, points]);
  return hidden < 0 ? 'READY' : hidden < step.fields.length ? 'FIELD_UNAVAILABLE' : 'SUBMIT_UNAVAILABLE';
}

async function inspect(page, step, metadata) {
  if (step.frame && !onDestination(page, step)) return {outcome: 'WRONG_DESTINATION'};
  const context = target(page, step);
  if (!context) return {outcome: 'FRAME_UNAVAILABLE'};
  const document = await context.evaluateHandle(() => document);
  const outcome = await call(document, metadata);
  return {outcome: outcome === 'READY' && step.frame ? await uncovered(page, context, step) : outcome, document};
}

// The page's own navigation replaces the read context, so a failed check means not yet ready.
async function ready(page, step, wait) {
  const metadata = {...inner(step), mode: 'check', fields: step.fields.map(({value, ...field}) =>
    // Only a code field can have the type tel. A longer password or username is left to the page.
    field.types.includes('tel') ? {...field, length: value.length} : field)};
  const deadline = Date.now() + wait;
  for (;;) {
    const {outcome, document} = await inspect(page, step, metadata).catch(() => ({outcome: 'PAGE_OPERATION_FAILED'}));
    if (outcome === 'READY' || Date.now() >= deadline) return {outcome, document};
    await sleep(POLL);
  }
}

function refused(index, reason) {
  const entered = index > 0;
  return {result: 'BROWSER_BLOCKED', phase: 'preflight', step: index, reason,
    credential_input: entered, submission_attempted: entered};
}

async function submit(page, document, step, posts, path) {
  const own = inner(step);
  try {
    const filled = await call(document, {...own, mode: 'fill'});
    if (filled !== 'FIELDS_VERIFIED') throw new Error(filled);
    const deadline = Date.now() + SUBMIT_WAIT;
    for (;;) {
      // The top page could have moved or covered the frame while the fields were filled.
      const frame = step.frame ? onDestination(page, step) && target(page, step) : page.mainFrame();
      if (step.frame && (!frame || await uncovered(page, frame, step) !== 'READY'))
        throw new Error('FRAME_CHANGED');
      // Every attempt repeats all checks, and nothing is clicked until they pass.
      posts.arm(frame, own.origin, path);
      const submitted = await call(document, {...own, mode: 'submit'});
      if (submitted === 'SUBMITTED') break;
      posts.pause(false);
      if (submitted !== 'SUBMIT_UNAVAILABLE' || Date.now() >= deadline) throw new Error(submitted);
      await sleep(POLL);
    }
    await sleep(CLEAR_DELAY);
  } finally {
    posts.pause(true);
    await clear(document, {...own, fields: own.fields.filter(field => !kept(field))});
  }
}

async function operate(pages, request) {
  if (request.action === 'filled') {
    // Navigation is HTTPS only, so a blank tab is what the page tool opens after it lost the real one.
    const live = pages.filter(page => page.url() && page.url() !== 'about:blank');
    if (!live.length) return {result: 'PAGE_LOST'};
    const step = {mode: 'filled', selectors: request.selectors};
    // A snapshot includes embedded frames, and a frame in navigation has no read context for a moment.
    const check = async frame => call(await frame.evaluateHandle(() => document), step);
    const read = frame => check(frame).catch(() => sleep(POLL).then(() => check(frame)));
    const seen = await Promise.all(pages.flatMap(page => page.frames()).map(read));
    const {origin, pathname} = new URL(live[0].url());
    return {result: seen.includes('FILLED') ? 'FILLED' : 'EMPTY', pages: live.length, address: (origin + pathname).slice(0, ADDRESS_LIMIT)};
  }
  // Two tabs at one address leave it open which one the caller inspected, so neither is filled.
  const found = pages.filter(candidate => onDestination(candidate, request.steps[0]));
  if (found.length !== 1) return refused(0, 'WRONG_DESTINATION');
  const [page] = found;
  if (request.action === 'check') {
    const {outcome} = await ready(page, request.steps[0], 0);
    return outcome === 'READY' ? {result: 'BROWSER_FILL_READY'} : refused(0, outcome);
  }
  const posts = observePosts(page);
  const since = new Date().toISOString();
  try {
    for (const [index, step] of request.steps.entries()) {
      let {outcome, document} = await ready(page, step, index ? STEP_WAIT : 0);
      if (outcome === 'READY' && step.mail) {
        const sizes = [];
        for (const size of [6, 8].filter(size => size % step.fields.length === 0)) {
          const {outcome} = await ready(page, share(step, '0'.repeat(size)), 0);
          if (outcome !== 'CODE_TOO_LONG') sizes.push(size);
        }
        // One selector for a page of split boxes takes no whole code, so a wait could not end well.
        if (!sizes.length) return await posts.report(refused(index, 'CODE_TOO_LONG'));
        clearTimeout(timer);
        const {reason, code} = await mailed(page, sizes, request.code, index ? since : undefined);
        if (timer) startTimer();
        if (reason) return await posts.report({...refused(index, reason), phase: 'code'});
        Object.assign(step, share(step, code));
        ({outcome, document} = await ready(page, step, 0));
      }
      if (outcome !== 'READY') {
        if (!CODES.includes(outcome)) throw new Error('PAGE_OPERATION_FAILED');
        return await posts.report(refused(index, outcome));
      }
      const held = [document, inner(step)];
      retained.push(held);
      let path = '';
      if (index === 0) {
        const {origin, path: pagePath} = inner(step);
        const action = await call(document, {origin, path: pagePath, submit: step.submit, mode: 'form-action'}).catch(() => '');
        path = safeActionPath(action, request.steps);
      }
      try { await submit(page, document, step, posts, path); }
      catch (error) {
        const code = CODES.includes(error?.message) ? error.message : 'PAGE_OPERATION_FAILED';
        return await posts.report({result: 'BROWSER_BLOCKED', phase: 'input', step: index,
          reason: `${code}: do not retry submission`});
      } finally { held[1] = {...held[1], fields: held[1].fields.filter(kept)}; }
    }
    return await posts.report({result: 'BROWSER_LOGIN_SUBMITTED'});
  } finally {
    posts.stop();
    for (const [document, step] of retained.splice(0)) await clear(document, step);
  }
}

// A credential the page still shows would reach the next snapshot, so it is removed on every path.
async function clear(document, step) {
  if (!step.fields.length) return;
  try { await call(document, {...step, mode: 'clear'}); }
  catch { /* A replaced document no longer holds the step's fields. */ }
}

// Chrome's own ID of a page, the same in every connection.
async function identity(page) {
  const session = await page.context().newCDPSession(page);
  try { return (await session.send('Target.getTargetInfo')).targetInfo.targetId; }
  // Chrome leaves a detach unanswered while the page shows an alert.
  finally { session.detach().catch(() => {}); }
}

// Chrome's own list of the open tabs. It needs no answer from a tab.
async function targets(page) {
  const session = await page.context().browser().newBrowserCDPSession();
  return (await session.send('Target.getTargets')).targetInfos;
}

// Other sessions share this Chrome. Their pages are never read or filled, only this session's tab
// and the popups whose opener chain leads to it.
function family(infos, own) {
  const opener = new Map(infos.map(info => [info.targetId, info.openerId]));
  return [...opener.keys()].filter(id => {
    for (const seen = new Set(); id && !seen.has(id); id = opener.get(id)) {
      if (id === own) return true;
      seen.add(id);
    }
    return false;
  });
}

// A popup that still waits for its first response is no page yet, so the tabs are closed by ID.
async function end(page, ids) {
  const session = await page.context().browser().newBrowserCDPSession();
  for (const targetId of ids) await session.send('Target.closeTarget', {targetId}).catch(() => {});
  const deadline = Date.now() + CLOSE_WAIT;
  while ((await targets(page)).some(info => ids.includes(info.targetId))) {
    if (Date.now() >= deadline) throw new Error('PAGE_OPERATION_FAILED');
    await sleep(POLL);
  }
}

// The open call hands over the tab itself, so no later step can mistake another tab for it.
async function open(context, {viewport}) {
  const page = await context.newPage();
  const target = await identity(page);
  await page.setViewportSize(viewport);
  return {target};
}

async function load(page, url) {
  const left = () => Math.max(1, OPEN_BY - process.uptime() * 1000);
  try {
    await page.goto(url, {waitUntil: 'domcontentloaded', timeout: left()});
    await page.waitForLoadState('load', {timeout: Math.min(LOAD_WAIT, left())}).catch(() => {});
    return page.isClosed() ? {result: 'PAGE_LOST'} : {result: 'LOADED'};
  } catch (error) {
    if (page.isClosed()) return {result: 'PAGE_LOST'};
    // The rest of the driver's text can hold the address, and its query can look like a code.
    return {result: /^page\.goto: (net::ERR_\w+)/.exec(error?.message)?.[1] ?? 'the page did not load'};
  }
}

async function route(pages, request) {
  const {own, action} = request;
  const ids = await Promise.all(pages.map(page => identity(page).catch(() => null)));
  const mine = pages.length ? family(await targets(pages[0]), own) : [];
  const main = mine.includes(own) ? pages[ids.indexOf(own)] : undefined;
  const popups = pages.filter((_, i) => ids[i] !== own && mine.includes(ids[i]));
  if (action === 'close') {
    if (mine.length) await end(pages[0], mine);
    return {result: 'CLOSED'};
  }
  // A tab that does not answer stops the step only when it can be this session's own.
  if (ids.includes(null) && mine.some(id => !ids.includes(id))) throw new Error('PAGE_UNKNOWN');
  if (!main) return ['check', 'fill'].includes(action) ? refused(0, 'PAGE_LOST') : {result: 'PAGE_LOST'};
  if (action === 'load') return load(main, request.url);
  return operate([main, ...popups], request);
}

let timer;
function startTimer() {
  timer = setTimeout(async () => {
    console.log('{"result":"BROWSER_BLOCKED","reason":"BROWSER_TIMEOUT: do not retry submission"}');
    await Promise.race([Promise.all(retained.map(([document, step]) => clear(document, step))), sleep(CLEAR_WAIT)]);
    process.exit(1);
  }, DEADLINE);
}

async function main() {
  startTimer();
  try {
    const raw = fs.readFileSync(0, 'utf8');
    if (raw.length > LIMIT) throw new Error('REQUEST_REFUSED');
    const request = JSON.parse(raw);
    const {chromium} = require(request.library);
    const browser = await chromium.connect(request.socket);
    const contexts = browser.contexts();
    const result = request.action === 'open' ? await open(contexts[0], request)
      : await route(contexts.flatMap(context => context.pages()), request);
    const output = JSON.stringify(result);
    if (output.length > LIMIT) throw new Error('RESPONSE_TOO_LARGE');
    console.log(output);
  } catch {
    console.log('{"result":"BROWSER_BLOCKED","reason":"BROWSER_OPERATION_FAILED: do not retry submission"}');
    process.exitCode = 1;
  } finally { clearTimeout(timer); }
  // Exiting ends this connection and leaves the page tool session and the profile's Chrome open.
  process.exit();
}
if (require.main === module) main();
module.exports = {pageStep, operate, route};
