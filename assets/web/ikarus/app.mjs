// Ikarus page entry. Live mode is the default: the world shows only what the feed of this service sends.
// Demo mode shows an invented fleet, opens no feed and marks the page. The Demo button loads the page in the other mode.
import {makeMix} from './theme.mjs';
import {boot} from './ui.mjs';
import {liveWorld} from './world.mjs';
import {demoWorld, DEMO_TAG} from './demo.mjs';
import {startDecisions} from './decisions.mjs';
import {NAMED, PALETTE} from './frames.mjs';
import {OVERSEES} from './sim.mjs';

const demo = new URLSearchParams(location.search).has('demo'), button = document.getElementById('b-demo');
button.setAttribute('aria-pressed', String(demo));
button.addEventListener('click', () => { location.href = demo ? './' : './?demo'; });
if (demo) { document.body.classList.add('demo'); document.getElementById('world').textContent = 'Demo'; }

// The service names the decision board and the bot tables before the picture starts, so the first frame has its colours. Demo mode reads nothing.
// A stalled read gives up after a few seconds, so a slow phone connection still starts the picture, without the bot tables.
const CONFIG_WAIT_MS = 5000;
const config = demo ? {} : await fetch(new URL('./api/config', location.href), {signal: AbortSignal.timeout(CONFIG_WAIT_MS)}).then(reply => reply.json()).catch(() => ({}));
const own = value => value && typeof value === 'object' && !Array.isArray(value) ? Object.entries(value) : [];
for (const [name, slot] of own(config.colours)) if (Number.isInteger(slot) && slot >= 0 && slot < PALETTE.length) NAMED[name.toLowerCase()] = slot;
for (const [name, projects] of own(config.oversees)) if (Array.isArray(projects)) OVERSEES[name] = projects.filter(item => typeof item === 'string');
let world = null;
const E = demo ? boot(makeMix(), demoWorld, () => DEMO_TAG) : boot(makeMix(), opts => world = liveWorld(opts), W => W.tag());
if (E && !demo) {
  const STREAM_STALE_MS = 30000, WAKE_STALE_MS = 20000;
  // An open page reloads when the server runs a new release. Each new connection reads the release once, on a message of the feed, and a failed read runs again on a later message.
  // A deployment can change between loading this module and the first feed message.
  // Only the unversioned Node page needs to learn its own revision from the first connection.
  const embedded = /\/v\/([a-f0-9]{12})\/app\.mjs$/.exec(new URL(import.meta.url).pathname)?.[1];
  // The target stays in the tab before the reload, so a page never reloads twice for one release. Without that storage it does not reload.
  const READ_AGAIN_MS = 5000, TARGET = 'ikarus-release';
  let links = 0, checked = 0, readAt = 0, ownRelease = '', target = '', renewTimer = 0;
  const renew = () => { clearTimeout(renewTimer); if (!target) return; // a target of an earlier connection waits until the current one is read
    if (checked !== links || E.keepDrafts && !E.keepDrafts()) { renewTimer = setTimeout(renew, 1000); return; }
    try { sessionStorage.setItem(TARGET, target); } catch { return; }
    E.leaving = true; location.reload(); };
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
      if (got?.integrity !== true || typeof got.revision !== 'string' || !/^[a-f0-9]{40}$/.test(got.revision)
        || typeof got.content !== 'string' || !/^[a-f0-9]{64}$/.test(got.content)) return;
      if (embedded && !got.content.startsWith(got.revision)) {
        // A rollback to Node reports a Git revision. Confirm its unversioned page before switching.
        const page = await fetch(new URL('./', location.href), {signal, redirect: 'error', cache: 'no-store'});
        if (!page.ok || !(await page.text()).includes('<script type="module" src="./app.mjs"></script>')) return;
      }
    } catch { return; } finally { readAt = Date.now(); }
    checked = link;
    try {
      if (embedded) {
        if (got.content.startsWith(embedded)) {
          ownRelease = got.revision;
          sessionStorage.removeItem(TARGET);
        } else if (sessionStorage.getItem(TARGET) === got.revision) {
          target = '';
          return;
        }
      } else if (!ownRelease && (link === 1 || sessionStorage.getItem(TARGET) === got.revision)) {
        ownRelease = got.revision;
        sessionStorage.removeItem(TARGET);
      }
    } catch { return; }
    target = got.revision === ownRelease ? '' : got.revision; renew();
  };
  let feed = null, lastSeen = Date.now(), connectAt = Date.now(), retryDelay = 1000, retryTimer = 0;
  const connect = () => {
    clearTimeout(retryTimer); retryTimer = 0;
    if (feed) { feed.close(); feed = null; }
    connectAt = Date.now(); links += 1;
    const next = new EventSource(new URL('./api/events?delta=1', location.href));
    feed = next;
    const alive = () => { lastSeen = Date.now(); retryDelay = 1000; world.link = true; readRelease(); };
    next.addEventListener('state', message => {
      let state; try { state = JSON.parse(message.data); } catch { return; }
      alive(); world.apply(state); E.aliases = state.aliases;
    });
    next.addEventListener('events', message => {
      let delta; try { delta = JSON.parse(message.data); } catch { return; }
      alive(); world.applyEvents(delta);
    });
    next.addEventListener('ping', alive);
    next.onerror = () => {
      if (feed !== next) return;
      world.link = false; links += 1;
      if (next.readyState === EventSource.CLOSED && !retryTimer) {
        const wait = retryDelay; retryDelay = Math.min(retryDelay * 2, 10000);
        retryTimer = setTimeout(connect, wait);
      }
    };
  };
  connect();
  // Detect half-open SSE sockets after sleep or network changes when the browser never fires onerror, while giving each new connection its own full window.
  setInterval(() => { if (!document.hidden && Date.now() - Math.max(lastSeen, connectAt) > STREAM_STALE_MS) { world.link = false; connect(); } }, 5000);
  document.addEventListener('visibilitychange', () => { if (!document.hidden && (!world.link || Date.now() - lastSeen > WAKE_STALE_MS)) connect(); });
  addEventListener('online', () => { if (!world.link || Date.now() - lastSeen > WAKE_STALE_MS) connect(); });
  // Decisions is on only where the server names the decision board. The page then reads and answers the board itself.
  if (typeof config.board === 'string' && config.board) startDecisions(E, config.board);
}
