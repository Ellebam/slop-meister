// Ikarus page entry. Live mode is the default: the world shows only what the feed of this service sends.
// Demo mode shows an invented fleet, opens no feed and marks the page. The Demo button loads the page in the other mode.
import {makeMix} from './theme.mjs';
import {boot} from './ui.mjs';
import {liveWorld} from './world.mjs';
import {NAMED, PALETTE} from './frames.mjs';
import {OVERSEES, PLANETS} from './sim.mjs';

const demo = new URLSearchParams(location.search).has('demo'), button = document.getElementById('b-demo');
button.setAttribute('aria-pressed', String(demo));
button.addEventListener('click', () => { location.href = demo ? './' : './?demo'; });
if (demo) { document.body.classList.add('demo'); document.getElementById('world').textContent = 'Demo'; }

// The note stands in the page itself and shows by its style after ten seconds, so it needs no script. With `now` it shows at once, and `part` is the small one over the running map.
const note = document.getElementById('noload'), showNote = kind => { note.className = kind; note.hidden = false; };
note.hidden = !demo; // Demo still waits for its own script

const CONFIG_WAIT_MS = 5000;
const own = value => value && typeof value === 'object' && !Array.isArray(value) ? Object.entries(value) : [];

if (demo) {
  import('./demo.mjs').then(({demoWorld, DEMO_TAG}) => {
    note.hidden = true;
    const E = boot(makeMix(), demoWorld, () => DEMO_TAG);
    if (E) E.configReady = true;
  }, () => showNote('now'));
} else {
  // Start config and the live event stream BEFORE boot() so network I/O overlaps WebGL initialization.
  const configPromise = fetch(new URL('./api/config', location.href), {signal: AbortSignal.timeout(CONFIG_WAIT_MS)})
    .then(reply => reply.json()).catch(() => ({}));
  const STREAM_STALE_MS = 30000, WAKE_STALE_MS = 20000, READ_AGAIN_MS = 5000, TARGET = 'ikarus-release';
  let world = null, E = null, feed = null, buffered = [], decisionsLoading = false;
  let links = 0, checked = 0, readAt = 0, ownRelease = '', target = '', renewTimer = 0;
  let lastSeen = Date.now(), connectAt = Date.now(), retryDelay = 1000, retryTimer = 0;
  // A page that nobody sees gives its stream back. A phone stops such a page without a word, and the server would keep the place for it.
  const leave = () => { clearTimeout(retryTimer); retryTimer = 0; feed?.close(); feed = null; };

  // An open page reloads when the server runs a new release. Each new connection reads the release once, and sessionStorage prevents reloading twice for one release.
  // The embedded page has its release in its own address. Only the unversioned Node page learns it from the first connection.
  const embedded = /\/v\/([a-f0-9]{12})\/app\.mjs$/.exec(new URL(import.meta.url).pathname)?.[1];
  const renew = () => {
    clearTimeout(renewTimer);
    if (!target || !E || world.full) return; // a target of an earlier connection waits until the current one is read, and a paused page until it goes on
    if (checked !== links || decisionsLoading || (E.keepDrafts && !E.keepDrafts())) { renewTimer = setTimeout(renew, 1000); return; }
    try { sessionStorage.setItem(TARGET, target); } catch { return; }
    E.leaving = true; location.reload();
  };
  const readRelease = async () => {
    if (checked === links || Date.now() - readAt < READ_AGAIN_MS) return;
    const link = links; readAt = Date.now() + STREAM_STALE_MS; // one read at a time
    // A busy page handles a reply seconds after it came, so a short time limit would drop a good first reply and lose the page's own release.
    const signal = AbortSignal.timeout(STREAM_STALE_MS);
    let got;
    try {
      const reply = await fetch(new URL('./api/version', location.href), {signal, redirect: 'error'});
      if (!reply.ok) return;
      got = await reply.json();
      if (!embedded && got?.revision === 'unreleased' && !ownRelease) { checked = link; return; } // a checkout has no release
      if (got?.integrity !== true || typeof got.revision !== 'string' || !/^[a-f0-9]{40}$/.test(got.revision)
        || typeof got.content !== 'string' || !/^[a-f0-9]{64}$/.test(got.content)) return;
      if (embedded && !got.content.startsWith(got.revision)) {
        // A rollback to Node reports a Git revision. Confirm that its page is there before switching. Its script has no version, or names its Decisions bundle.
        const page = await fetch(new URL('./', location.href), {signal, redirect: 'error', cache: 'no-store'});
        if (!page.ok || !/<script type="module" src="\.\/(?:app\.mjs"|v\/[a-f0-9]{12}\/app\.mjs" data-decisions-js=)/.test(await page.text())) return;
      }
    } catch { return; } finally { readAt = Date.now(); }
    checked = link;
    try {
      if (embedded) {
        if (got.content.startsWith(embedded)) { ownRelease = got.revision; sessionStorage.removeItem(TARGET); }
        else if (sessionStorage.getItem(TARGET) === got.revision) { target = ''; return; }
      } else if (!ownRelease && (link === 1 || sessionStorage.getItem(TARGET) === got.revision)) { ownRelease = got.revision; sessionStorage.removeItem(TARGET); }
    } catch { return; }
    target = got.revision === ownRelease ? '' : got.revision; renew();
  };
  const deliver = (kind, payload) => {
    if (!world) { buffered.push([kind, payload]); return; }
    world.link = true;
    if (kind === 'state') { world.apply(payload); E.aliases = payload.aliases; E.markDirty?.(); }
    else if (kind === 'patch') { if (world.applyPatch) world.applyPatch(payload); else world.apply(payload); if (payload.aliases) E.aliases = payload.aliases; E.markDirty?.(); }
    else if (kind === 'events') { world.applyEvents(payload); (E.wake || E.markDirty)?.(); }
  };
  const connect = () => {
    leave();
    if (document.hidden) return;
    if (world) world.full = false;
    connectAt = Date.now(); links += 1;
    const next = new EventSource(new URL('./api/events?delta=1&patch=1', location.href));
    feed = next;
    const alive = () => { lastSeen = Date.now(); retryDelay = 1000; if (world) world.link = true; readRelease(); };
    next.addEventListener('state', message => {
      let state; try { state = JSON.parse(message.data); } catch { return; }
      alive(); deliver('state', state);
    });
    next.addEventListener('patch', message => {
      let patch; try { patch = JSON.parse(message.data); } catch { return; }
      alive(); deliver('patch', patch);
    });
    next.addEventListener('events', message => {
      let delta; try { delta = JSON.parse(message.data); } catch { return; }
      alive(); deliver('events', delta);
    });
    next.addEventListener('ping', alive);
    next.addEventListener('full', () => { if (world) { leave(); world.link = false; world.full = true; } });
    next.onerror = () => {
      if (feed !== next) return;
      if (world) world.link = false; links += 1;
      if (next.readyState === EventSource.CLOSED && !retryTimer) {
        const wait = retryDelay; retryDelay = Math.min(retryDelay * 2, 10000);
        retryTimer = setTimeout(connect, wait);
      }
    };
  };

  // A browser can refuse the graphics context, also for a page that has just opened. The page then tries every two seconds while it is visible, without a stream.
  const again = () => setTimeout(() => document.hidden ? again() : start(), 2000);
  const start = () => {
    E = boot(makeMix(), opts => (world = liveWorld(opts)), W => W.tag());
    if (!E) { leave(); buffered = []; again(); return; }
    if (!feed) connect();
    E.configReady = false;
    if (buffered.length) { const pending = buffered; buffered = []; for (const [k, p] of pending) deliver(k, p); }
    // Detect half-open SSE sockets after sleep or network changes when the browser never fires onerror, while giving each new connection its own full window.
    setInterval(() => { if (feed && Date.now() - Math.max(lastSeen, connectAt) > STREAM_STALE_MS) { world.link = false; connect(); } }, 5000);
    document.addEventListener('visibilitychange', () => { if (document.hidden) leave(); else connect(); });
    addEventListener('online', () => { if (!world.full && (!world.link || Date.now() - lastSeen > WAKE_STALE_MS)) connect(); });
    for (const kind of ['pointerdown', 'keydown']) addEventListener(kind, () => { if (world.full) connect(); }, true);

    // Decisions is on only where the server names the decision board. The page then reads and answers the board itself.
    configPromise.then(config => {
      let overseesChanged = false;
      for (const [name, slot] of own(config.colours)) if (Number.isInteger(slot) && slot >= 0 && slot < PALETTE.length) NAMED[name.toLowerCase()] = slot;
      for (const [name, projects] of own(config.oversees)) if (Array.isArray(projects)) { OVERSEES[name] = projects.filter(item => typeof item === 'string'); overseesChanged = true; }
      for (const [key, name] of own(config.planets)) if (typeof name === 'string' && name) PLANETS[key] = name;
      E.configReady = true;
      E.resetHues?.(); E.markDirty?.();
      if (overseesChanged && world) { if (E.relayout) E.relayout(); else { world.layout(world.mode); E.markDirty?.(); } }
      if (typeof config.board === 'string' && config.board) {
        decisionsLoading = true; showNote('part');
        import('./decisions.mjs').then(({startDecisions}) => {
          decisionsLoading = false; note.hidden = true;
          startDecisions(E, config.board);
          if (target) renew();
        }, () => { decisionsLoading = false; showNote('now part'); }).catch(() => { decisionsLoading = false; });
      }
    });
  };
  connect();
  start();
}
