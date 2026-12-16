// Ikarus page, part 5: the round Orca image of a bot inside its celestial frame. A bot with no image, or an image that fails to load, keeps its marker and gets the frame around it.
import {TAU, PI, max, hypot} from './gl.mjs';
import {makeHues, drawFrame, ringsOf} from './frames.mjs';

// The image never gets smaller than 22 px across.
const GAP = 2, SMALLEST = 11;
// The inner three quarters of an image stay opaque, so at 22 px across the opaque part is as wide as the hard circle it replaces (16 px).
export const OPAQUE = .75;
// The rim of the image fades out, so the light of the frame shows through it.
export function feather(img) { const c = document.createElement('canvas'), n = c.width = c.height = 96, h = c.getContext('2d'); h.drawImage(img, 0, 0, n, n);
  const m = h.createRadialGradient(n / 2, n / 2, n / 2 * OPAQUE, n / 2, n / 2, n / 2); m.addColorStop(0, 'rgba(0,0,0,0)'); m.addColorStop(1, 'rgba(0,0,0,1)'); h.globalCompositeOperation = 'destination-out'; h.fillStyle = m; h.fillRect(0, 0, n, n); return c; }
export function addIcons(E, g2) {
  const pictures = new Map(), hueOf = makeHues();
  let lastBotKey = '', cachedHues = new Map();
  // The additive layer sits between the scene and the labels, so a frame adds light to the scene.
  const fx = document.createElement('canvas'), gx = fx.getContext('2d'); fx.style.mixBlendMode = 'screen'; fx.style.pointerEvents = 'none'; fx.setAttribute('aria-hidden', 'true'); g2.canvas.before(fx);
  // The revision in the address makes a changed image a new address.
  function picture(a) { let p = pictures.get(a.id);
    if (!p || p.rev !== a.icon) { const img = new Image(); p = {rev: a.icon, img, ok: false}; img.onload = () => { p.soft = feather(img); p.ok = true; }; img.src = '/api/icon?id=' + encodeURIComponent(a.id) + '&v=' + a.icon; pictures.set(a.id, p); }
    return p.ok ? p.soft : null; }
  // All images have one size, the smallest the view gives any of them. It shrinks until the closest pair no longer touches, down to a size that stays readable. Then the images move apart, so a turned view cannot hide one behind another.
  function fit(shown) { if (!shown.length) return null;
    let r = Math.min(...shown.map(s => s.r));
    for (let i = 0; i < shown.length; i++) for (let j = i + 1; j < shown.length; j++) r = Math.min(r, (hypot(shown[i].x - shown[j].x, shown[i].y - shown[j].y) - GAP) / 2);
    for (const s of shown) s.r = max(SMALLEST, r);
    for (let pass = 0; pass < 40; pass++) { let moved = false;
      for (let i = 0; i < shown.length; i++) for (let j = i + 1; j < shown.length; j++) { const a = shown[i], b = shown[j], dx = b.x - a.x, dy = b.y - a.y, d = hypot(dx, dy), push = (a.r + b.r + GAP - d) / 2;
        if (push > .01) { const ux = d > 1e-6 ? dx / d : 1, uy = d > 1e-6 ? dy / d : 0; a.x -= ux * push; a.y -= uy * push; b.x += ux * push; b.y += uy * push; moved = true; } }
      if (!moved) break; }
    return shown[0].r; }
  // `P` projects a world object to the screen, or gives null for one that is out of view.
  return function icons(P) { const shown = [], bots = E.W.agents.filter(a => a.bot), botKey = bots.map(b => b.id + ':' + b.name).join('\0');
    if (botKey !== lastBotKey) { lastBotKey = botKey; cachedHues = hueOf(bots); }
    const hues = cachedHues, t = E.reduce ? 0 : E.now;
    if (fx.width !== g2.canvas.width || fx.height !== g2.canvas.height) { fx.width = g2.canvas.width; fx.height = g2.canvas.height; }
    gx.setTransform(1, 0, 0, 1, 0, 0); gx.clearRect(0, 0, fx.width, fx.height); gx.setTransform(g2.getTransform());
    // A session with an image but no bot role has no colour, so it gets the image and no frame.
    // Under reduced motion the clouds stop stepping after the first frames, so the state gives the strength then.
    const workOf = a => E.reduce ? (a.state === 'work' ? 1 : a.state === 'think' || a.state === 'done' || a.state === 'harvest' ? .5 : 0) : a.cloud ? max(a.cloud.w[2], .5 * a.cloud.w[1]) : 0;
    const frame = (a, x, y, r) => hues.has(a.id) && drawFrame(gx, {x, y, r, id: a.id, colour: hues.get(a.id), t, work: workOf(a), alpha: a.vis, rings: ringsOf(a, E.W.agents)});
    for (const a of E.W.agents) { a.drawn = null; if (!a.icon) continue; const p = P(a), img = p && picture(a); if (img) shown.push({a, img, x: p.x, y: p.y, r: max(a.r * p.s * 1.1, SMALLEST)}); }
    const common = fit(shown);
    // The drawn place is where a tap lands and where the tag, the chip and the selection ring sit. Its radius keeps the labels of other agents off the picture.
    for (const {a, img, x, y, r} of shown) { a.drawn = {x, y, r}; g2.save(); g2.globalAlpha = a.vis; g2.drawImage(img, x - r, y - r, 2 * r, 2 * r); g2.restore();
      frame(a, x, y, r);
      if (a === E.W.sel && a.vis > .3) { g2.strokeStyle = '#fff'; g2.globalAlpha = .8; g2.lineWidth = 2; for (const turn of [0, PI]) { g2.beginPath(); g2.arc(x, y, r + 4, E.now * .6 + turn, E.now * .6 + turn + TAU * .22); g2.stroke(); } g2.globalAlpha = 1; } }
    // A bot without a loaded image keeps its role mark, and its frame has the size of the other frames.
    for (const a of bots) if (!a.drawn) { const p = P(a); if (p) frame(a, p.x, p.y, common ?? max(a.r * p.s * 1.1, SMALLEST)); } };
}
