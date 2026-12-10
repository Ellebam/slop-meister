// Ikarus page, part 6: the labels on a 2D canvas above the scene. A label keeps clear of other labels and object discs in all views.
import {TAU, min, max, hypot, clamp, easeIO} from './gl.mjs';
import {NEED_WORDS, attention, stateKey} from './sim.mjs';

// How many agent names a frame may carry. Agents that wait for the operator come first, then those that work, then the rest.
const NAMES = 18, NAMES_PHONE = 9, NAMES_BOSS = 28, NAMES_BOSS_PHONE = 18;
// A need chip in Boss tries its own place and three rings further out, each by a chip's height and its air.
const NEED_RINGS = 4, RING = 28;
export const nameQueue = (agents, budget) => agents.slice().sort((a, b) => attention(a) - attention(b) || (a.name < b.name ? -1 : a.name > b.name ? 1 : 0)).slice(0, budget);
const short = name => name.length > 20 ? name.slice(0, 19) + '…' : name;

export function addLabels(E, g2, {cs, ui, icons}) {
  const {W, cam, THEME} = E;
  const fam = getComputedStyle(document.body).fontFamily, placed = [], textWidths = new Map(); let discs = [], dprO = 1; E.placed = placed;
  const textWidth = (font, txt) => { const key = font + '\0' + txt; let w = textWidths.get(key);
    if (w === undefined) { g2.font = font; w = g2.measureText(txt).width; if (textWidths.size >= 500) textWidths.delete(textWidths.keys().next().value); textWidths.set(key, w); }
    return w; };
  // a label keeps clear of other labels and of every other object's disc (and its own avatar/core disc when anchor is outside)
  const free = (x, y, w, h, own) => { if (x < 3 || y < 3 || x + w > innerWidth - 3 || y + h > innerHeight - 3) return false; for (const r of placed) if (x < r[0] + r[2] && x + w > r[0] && y < r[1] + r[3] && y + h > r[1]) return false;
    for (const d of discs) if (d.a !== own && hypot(max(x - d.x, 0, d.x - x - w), max(y - d.y, 0, d.y - y - h)) < d.r) return false; return true; };
  const rr = (x, y, w, h, r) => { g2.beginPath(); if (g2.roundRect) g2.roundRect(x, y, w, h, r); else g2.rect(x, y, w, h); };
  function chip(txt, x, y, off, col, strong, alpha, mem, own) { const font = (strong ? '700 ' : '500 ') + (E.phone ? 11 : 12) + 'px ' + fam, w = textWidth(font, txt) + 26, h = 22, first = mem && mem.ci || 0;
    for (let j = 0; j < 4; j++) { const i = (first + j) % 4, cx = i === 0 ? x + off : i === 1 ? x - off - w : x - w / 2, cy = i === 2 ? y - off - h : i === 3 ? y + off : y - h / 2; if (!free(cx, cy, w, h, own)) continue;
      if (mem) mem.ci = i; placed.push([cx - 3, cy - 3, w + 6, h + 6, txt]); g2.font = font; g2.globalAlpha = alpha; g2.fillStyle = 'rgba(5,8,16,.78)'; rr(cx, cy, w, h, THEME.chipR === undefined ? 11 : THEME.chipR); g2.fill(); g2.strokeStyle = col; g2.lineWidth = strong ? 1.5 : 1; g2.globalAlpha = alpha * (strong ? .95 : .5); g2.stroke();
      g2.globalAlpha = alpha; g2.fillStyle = col; g2.beginPath(); g2.arc(cx + 11, cy + h / 2, 3, 0, TAU); g2.fill(); g2.fillStyle = '#eef3ff'; g2.textBaseline = 'middle'; g2.textAlign = 'left'; g2.fillText(txt, cx + 19, cy + h / 2 + .5); g2.globalAlpha = 1; return true; }
    return false; }
  function nameTag(txt, x, y, size, alpha, weight, dot, own, leader) {
    const font = weight + ' ' + size + 'px ' + fam, w = textWidth(font, txt) + 10 + (dot ? 10 : 0), h = size + 4, cx = clamp(x - w / 2, 3, innerWidth - 3 - w);
    if (!free(cx, y, w, h, own)) return false;
    placed.push([cx, y, w, h, txt]);
    // Subtle dark scrim behind labels keeps text legible over bright geometry and blooms.
    g2.save(); g2.globalAlpha = min(1, alpha + .15); g2.fillStyle = 'rgba(4,7,16,.62)'; rr(cx, y - 1, w, h + 2, 5); g2.fill();
    if (leader) { g2.strokeStyle = 'rgba(190,210,255,.32)'; g2.lineWidth = 1; g2.beginPath(); g2.moveTo(leader[0], leader[1]); g2.lineTo(clamp(leader[0], cx + 4, cx + w - 4), y); g2.stroke(); }
    g2.restore();
    const tx = cx + w / 2 + (dot ? 5 : 0); g2.font = font; g2.textAlign = 'center'; g2.textBaseline = 'top';
    g2.fillStyle = 'rgba(0,0,0,.7)'; g2.fillText(txt, tx + 1, y + 2);
    g2.fillStyle = 'rgba(228,236,255,' + alpha + ')'; g2.fillText(txt, tx, y + 1);
    if (dot) { g2.fillStyle = dot; g2.beginPath(); g2.arc(cx + 6, y + 1 + size / 2, 3, 0, TAU); g2.fill(); }
    return true;
  }
  // the repositories of a plot in a small line under its name: the most names that fit the screen and the other labels, then the count of the rest
  function repoLine(names, x, y, own) { const font = '500 10px ' + fam, room = 2 * min(x - 3, innerWidth - 3 - x) - 8;
    for (let k = names.length; k > 0; k--) { const txt = names.slice(0, k).join(', ') + (k < names.length ? ' +' + (names.length - k) + ' more' : '');
      if (textWidth(font, txt) <= room && nameTag(txt, x, y, 10, .66, 500, undefined, own)) return; }
    if (names.length) nameTag(names.length === 1 ? '1 repository' : names.length + ' repositories', x, y, 10, .66, 500, undefined, own); }
  const color = a => THEME.colors[THEME.state[stateKey(a)]];
  // In Boss mode, managers stay strictly below their node (with small lateral offset + leader tick if needed) so subordinates never climb onto a parent node; workers try below then right/left.
  function agentTag(a, p, alpha, weight) {
    const t = short(a.name), col = color(a), rad = a.drawn ? a.drawn.r : a.r * p.s * (W.mode === 'boss' ? 1.05 : 1.8);
    const d = a.drawn ? a.r * p.s * 2 + 5 : rad + 4;
    if (W.mode === 'boss') {
      if (nameTag(t, p.x, p.y + d, 10.5, alpha, weight, col, a)) return true;
      if (a.drawn) return false;
      if (a.lead) {
        for (const dx of [24, -24, 44, -44]) if (nameTag(t, p.x + dx, p.y + rad + 2, 10.5, alpha, weight, col, a, [p.x, p.y + rad])) return true;
        return nameTag(t, p.x, p.y + d + 14, 10.5, alpha, weight, col, a, [p.x, p.y + rad]);
      }
      const wEst = textWidth(weight + ' 10.5px ' + fam, t) + 20;
      return nameTag(t, p.x + rad + 6 + wEst / 2, p.y - 8, 10.5, alpha, weight, col, a) ||
        nameTag(t, p.x - rad - 6 - wEst / 2, p.y - 8, 10.5, alpha, weight, col, a);
    }
    if (nameTag(t, p.x, p.y + d, 10.5, alpha, weight, col, a)) return true;
    if (a.drawn) return nameTag(t, p.x, p.y - d - 12, 10.5, alpha, weight, col, a);
    const wEst = textWidth(weight + ' 10.5px ' + fam, t) + 20;
    return nameTag(t, p.x + rad + 6 + wEst / 2, p.y - 8, 10.5, alpha, weight, col, a) ||
      nameTag(t, p.x - rad - 6 - wEst / 2, p.y - 8, 10.5, alpha, weight, col, a) ||
      nameTag(t, p.x, p.y - d - 16, 10.5, alpha, weight, col, a) ||
      nameTag(t, p.x, p.y + d + 14, 10.5, alpha, weight, col, a) ||
      nameTag(t, p.x, p.y - d - 32, 10.5, alpha, weight, col, a) ||
      nameTag(t, p.x, p.y + d + 32, 10.5, alpha, weight, col, a) ||
      nameTag(t, p.x, p.y - d - 50, 10.5, alpha, weight, col, a);
  }
  function draw() { g2.setTransform(dprO, 0, 0, dprO, 0, 0); g2.clearRect(0, 0, innerWidth, innerHeight); placed.length = 0; const m = cs.m, iw = innerWidth, ih = innerHeight;
    placed.push([0, 0, iw, m.t - 8], [0, ih - m.b + 8, iw, m.b]); if (m.r > 30) placed.push([iw - m.r, 0, m.r, ih]); if (m.l > 30) placed.push([0, 0, m.l, ih]);
    const raw = (o, v = .5) => o.vis > v ? cam.project(o.x, o.y, o.z) : null, lr = THEME.labelR || 1.5; icons(raw);
    const P = (o, v) => { const p = raw(o, v); if (p && o.drawn) { p.x = o.drawn.x; p.y = o.drawn.y; } return p; };
    // Exclude avatars, agent cores, and solid crystal/hub discs across Plot, Machine, and Boss modes so text never crosses a face or crystal.
    const bossMode = W.mode === 'boss';
    discs = [];
    for (const a of W.agents) { const p = raw(a, .02); if (!p) continue;
      if (a.drawn) discs.push({a, x: a.drawn.x, y: a.drawn.y, r: a.drawn.r + 2});
      discs.push({a, x: p.x, y: p.y, r: bossMode ? a.r * p.s : a.r * p.s * .45}); }
    for (const o of W.objs) { if (o.type === 'agent') continue; const p = raw(o, .2); if (p) discs.push({a: o, x: p.x, y: p.y, r: o.r * p.s * .65}); }
    const shown = a => { const p = P(a); return p && p.x >= m.l && p.x <= iw - m.r && p.y >= m.t && p.y <= ih - m.b; };
    const cap = bossMode ? (E.phone ? NAMES_BOSS_PHONE : NAMES_BOSS) : (E.phone ? NAMES_PHONE : NAMES);
    const queue = nameQueue(W.agents.filter(a => a !== W.sel && shown(a)), cap);
    for (const a of queue) if (a.state === 'wait') { const p = P(a); for (let k = 0; k < NEED_RINGS && !chip(short(a.name) + ' · ' + NEED_WORDS[a.why], p.x, p.y, a.r * p.s * 1.7 + 8 + RING * k, color(a), true, 1, a, a); k++); }
    if (W.sel) { const o = W.sel, p = P(o); if (p) nameTag(o.name, p.x, p.y + (o.drawn ? o.drawn.r : o.r * p.s * (o.type === 'agent' ? 2 : lr)) + 5, 13, 1, 700, undefined, o); }
    if (ui.labels) for (const a of queue) { if (a.state === 'wait' || attention(a) > 2) continue; const p = P(a); agentTag(a, p, .9, 600); }
    if (!ui.labels) return; let budget = W.maxHero;
    for (const x of W.fx) if (x.type === 'note' && x.top) { const o = x.o, p = P(o, -1); if (p) chip(x.label, p.x, p.y, o.r * p.s * 2.3 + 8, THEME.colors[x.kc], true, clamp((x.life - (W.t - x.t0)) / .5, 0, 1), x, o); }
    for (const f of W.flights) if (f.hero && budget > 0) { const k = easeIO((W.t - f.t0) / f.dur); if (k < .05) continue; const q = E.pos(f, k), p = cam.project(q[0], q[1], q[2]); if (p && chip(f.label, p.x, p.y, 13, THEME.colors[f.kc], false, 1, f)) budget--; }
    for (const x of W.fx) if (x.type === 'note' && !x.top && budget > 0) { const p = P(x.o); if (p && chip(x.label, p.x, p.y, x.o.r * p.s + 10, THEME.colors[x.kc], false, clamp((x.life - (W.t - x.t0)) / .5, 0, 1), x, x.o)) budget--; }
    for (const o of W.objs) { if (o === W.sel || o.type === 'agent') continue; const p = P(o), big = o.type === 'project' || o.type === 'machine'; if (!p) continue;
      const y0 = p.y + o.r * p.s * (o.type === 'core' ? 1 : o.type === 'hub' ? THEME.labelHub || lr : lr) + 5;
      let y = y0, named = nameTag(big ? o.name.toUpperCase() : o.name, p.x, y, big ? 12 : 11, o.type === 'hub' ? .66 : .9, big ? 700 : 500, undefined, o);
      if (!named && o.type === 'project') for (const alt of [y0 + 12, p.y - o.r * p.s * lr - 20]) if (nameTag(o.name.toUpperCase(), p.x, alt, 12, .9, 700, undefined, o)) { y = alt; named = true; break; }
      if (o.type === 'project' && named) repoLine(W.projRepos?.(o) || [], p.x, y + 18, o); }
    for (const a of queue) { if (a.state === 'wait' || attention(a) < 3) continue; const p = P(a); if (a.r * p.s > (bossMode ? 4 : a.lead ? 10 : 14)) agentTag(a, p, .68, 500); } }
  return {draw, scale: d => { dprO = d; }};
}
