// Ikarus page, part 5: the round Orca image of a bot inside its celestial frame. A bot with no image, or an image that fails to load, keeps its cloud and gets the frame around it.
import {TAU, PI, max, hypot} from './gl.mjs';
import {makeHues, drawFrame} from './frames.mjs';

// A bot portrait never gets smaller than 22 px across.
const GAP = 2, PHONE_GAP = 5, SMALLEST = 11;
// The inner three quarters of an image stay opaque, so at 22 px across the opaque part is as wide as the hard circle it replaces (16 px).
export const OPAQUE = .75;
// The rim of the image fades out, so the light of the frame shows through it.
export function feather(img) { const c = document.createElement('canvas'), n = c.width = c.height = 96, h = c.getContext('2d'); h.drawImage(img, 0, 0, n, n);
  const m = h.createRadialGradient(n / 2, n / 2, n / 2 * OPAQUE, n / 2, n / 2, n / 2); m.addColorStop(0, 'rgba(0,0,0,0)'); m.addColorStop(1, 'rgba(0,0,0,1)'); h.globalCompositeOperation = 'destination-out'; h.fillStyle = m; h.fillRect(0, 0, n, n); return c; }
// Adapted from stablyai/orca at bf092920, mobile/src/components/icons/AgentIcons.tsx
// and src/shared/agent-icons/gemini.png. Simplified to fit the initial load budget.
// MIT License
//
// Copyright (c) 2026 Lovecast Inc.
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all
// copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.
function toolMark(tool) {
  const c = document.createElement('canvas'), g = c.getContext('2d');
  c.width = c.height = 96;
  // The dark edge keeps the white stroke visible over bright particles.
  function outline(path, width) {
    g.lineJoin = 'round';
    g.strokeStyle = '#05050ad0'; g.lineWidth = width + 4.5; g.stroke(path);
    g.shadowColor = '#ffffff88'; g.shadowBlur = 5;
    g.strokeStyle = '#fff'; g.lineWidth = width + .6; g.stroke(path);
  }
  if (tool === 'codex') {
    const loop = new Path2D('M-3.5 2V-6.1L1.7-9.17A5.23 5.23 0 0 1 9.2-3.1');
    const knot = new Path2D();
    for (let i = 0; i < 6; i++) knot.addPath(loop, new DOMMatrix().translate(48, 48).scale(3.35).rotate(i * 60));
    outline(knot, 4.8);
  } else {
    g.setTransform(.83, 0, 0, .83, 8, 8);
    if (tool === 'claude') {
      outline(new Path2D('M19 64 38 53 38 52 5 50 0 47 2 44 38 47 8 25 7 21 10 18 14 18 37 35 23 10 22 5 25 0 31 1 33 2 48 37 53 3 56 1 60 5 55 34 74 12 80 11 83 15 82 20 66 42 92 38 95 40 94 44 63 51 91 53 96 58 96 60 91 62 63 56 85 77 86 79 83 81 63 65 74 82 74 88 69 88 53 64 50 93 45 96 42 91 48 61 33 81 24 89 21 87 22 85 42 58 16 74 12 75 10 73 10 70Z'), 4);
    } else {
      outline(new Path2D('M48 0Q55 41 96 48Q55 55 48 96Q41 55 0 48Q41 41 48 0Z'), 6);
    }
  }
  return c;
}
export function addIcons(E, g2) {
  let marks;
  const pictures = new Map(), hueOf = makeHues();
  let lastBotKey = '', cachedHues = new Map(), fxDirty = false;
  E.resetHues = () => { lastBotKey = ''; };
  // The additive layer sits between the scene and the labels, so a frame adds light to the scene.
  const fx = document.createElement('canvas'), gx = fx.getContext('2d'); fx.style.mixBlendMode = 'screen'; fx.style.pointerEvents = 'none'; fx.setAttribute('aria-hidden', 'true'); g2.canvas.before(fx);
  // The revision in the address makes a changed image a new address.
  function picture(a) { let p = pictures.get(a.id);
    if (!p || p.rev !== a.icon) { const img = new Image(); p = {rev: a.icon, img, ok: false}; img.onload = () => { p.soft = feather(img); p.ok = true; E.markDirty?.(); }; img.src = '/api/icon?id=' + encodeURIComponent(a.id) + '&v=' + a.icon; pictures.set(a.id, p); }
    return p.ok ? p.soft : null; }
  // Fit one diameter to the closest pair. Only bots can move apart: workers stay on their clouds.
  function fit(shown, workers) {
    const gap = E.phone ? PHONE_GAP : GAP, icons = workers.concat(shown);
    let r = Math.min(...icons.map(s => s.r));
    for (let i = 0; i < icons.length && r > SMALLEST; i++) for (let j = i + 1; j < icons.length; j++)
      r = Math.min(r, (hypot(icons[i].x - icons[j].x, icons[i].y - icons[j].y) - gap) / 2);
    for (const s of icons) s.r = max(SMALLEST, r) * (s.a.bot ? 1 : .78);
    separate(shown, gap);
    return icons;
  }
  function separate(shown, gap) {
    for (let pass = 0; pass < 60; pass++) { let moved = false;
      for (let i = 0; i < shown.length; i++) for (let j = i + 1; j < shown.length; j++) { const a = shown[i], b = shown[j], dx = b.x - a.x, dy = b.y - a.y, reach = a.r + b.r + gap;
        if (dx * dx + dy * dy >= reach * reach) continue;
        const d = hypot(dx, dy), push = (reach - d) / 2;
        if (push > .01) { const ux = d > 1e-6 ? dx / d : 1, uy = d > 1e-6 ? dy / d : 0; a.x -= ux * push; a.y -= uy * push; b.x += ux * push; b.y += uy * push; moved = true; } }
      if (!moved) break; }
  }
  // `P` projects a world object to the screen, or gives null for one that is out of view.
  return function icons(P) {
    marks ??= new Map(['codex', 'claude', 'antigravity'].map(tool => [tool, toolMark(tool)]));
    const shown = [], workers = [], bots = E.W.agents.filter(a => a.bot), botKey = (E.configReady === false ? '0:' : '1:') + bots.map(b => b.id + ':' + b.name).join('\0');
    if (botKey !== lastBotKey) { lastBotKey = botKey; cachedHues = E.configReady === false ? makeHues({read: () => ({}), write() {}})(bots) : hueOf(bots); }
    const hues = cachedHues, t = E.reduce ? 0 : E.now;
    if (fx.width !== g2.canvas.width || fx.height !== g2.canvas.height) { fx.width = g2.canvas.width; fx.height = g2.canvas.height; fxDirty = false; }
    for (const a of E.W.agents) {
      a.drawn = null;
      const p = P(a); if (!p) continue;
      const img = a.bot ? a.icon && picture(a) : a.state !== 'gone' && marks.get(a.tool);
      if (img) (a.bot ? shown : workers).push({a, img, x: p.x, y: p.y, r: a.r * p.s * 1.1});
    }
    if (!bots.length && !fxDirty && !workers.length) return;
    if (bots.length || fxDirty) {
      gx.setTransform(1, 0, 0, 1, 0, 0); gx.clearRect(0, 0, fx.width, fx.height); gx.setTransform(g2.getTransform());
    }
    fxDirty = bots.length > 0;
    const hasCrew = new Set();
    for (const a of E.W.agents) if (a.boss && a.state !== 'gone') hasCrew.add(a.boss);
    const workOf = a => E.reduce ? (a.state === 'work' ? 1 : a.state === 'think' || a.state === 'done' || a.state === 'harvest' ? .5 : 0) : a.cloud ? max(a.cloud.w[2], .5 * a.cloud.w[1]) : 0;
    const frame = (a, x, y, r) => hues.has(a.id) && drawFrame(gx, {x, y, r, id: a.id, colour: hues.get(a.id), t, work: workOf(a), alpha: E.THEME.strength(E, a), rings: a.dispatcher ? 2 : hasCrew.has(a) ? 1 : 0});
    const icons = fit(shown, workers);
    g2.imageSmoothingQuality = 'medium';
    // The drawn place is where a tap lands and where the tag, the chip and the selection ring sit. Its radius keeps the labels of other agents off the picture.
    for (const {a, img, x, y, r} of icons) {
      if (a.bot) a.drawn = {x, y, r};
      g2.globalAlpha = E.THEME.strength(E, a);
      g2.drawImage(img, x - r, y - r, 2 * r, 2 * r);
      g2.globalAlpha = 1;
      if (a.bot) frame(a, x, y, r);
      if (a.bot && a === E.W.sel && a.vis > .3) { g2.strokeStyle = '#fff'; g2.globalAlpha = .8; g2.lineWidth = 2; for (const turn of [0, PI]) { g2.beginPath(); g2.arc(x, y, r + 4, E.now * .6 + turn, E.now * .6 + turn + TAU * .22); g2.stroke(); } g2.globalAlpha = 1; }
    }
    // A bot without a picture keeps its cloud and glow.
    for (const a of bots) if (!a.drawn) { const p = P(a); if (p) frame(a, p.x, p.y, shown[0]?.r ?? max(a.r * p.s * 1.1, SMALLEST)); } };
}
