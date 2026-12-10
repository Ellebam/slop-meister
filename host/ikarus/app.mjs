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
  let feed = null, lastSeen = Date.now(), connectAt = Date.now(), retryDelay = 1000, retryTimer = 0;
  const connect = () => {
    clearTimeout(retryTimer); retryTimer = 0;
    if (feed) { feed.close(); feed = null; }
    connectAt = Date.now();
    const next = new EventSource(new URL('./api/events?delta=1', location.href));
    feed = next;
    const alive = () => { lastSeen = Date.now(); retryDelay = 1000; world.link = true; };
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
      world.link = false;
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
