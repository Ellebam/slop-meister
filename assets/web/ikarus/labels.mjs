// Ikarus page, part 6: the labels on a 2D canvas above the scene. A label keeps clear of other labels and object discs in all views.
import {TAU, min, max, hypot, clamp, easeIO} from './gl.mjs';
import {NEED_WORDS, attention, stateKey, shownName} from './sim.mjs';

// A need chip tries its own place and three rings further out, each by a chip's height and its air. In a full picture it may cover other agents and a plot, but never a block or another label.
const NEED_RINGS = 4, RING = 28;
// The places of a chip: right, left, above, below. In the Machine view, where many agents stand close together, it also tries the places between them.
const AWAY = [[1, 0], [-1, 0], [0, -1], [0, 1], ...[30, 60].flatMap(d => [1, -1].flatMap(s => [1, -1].map(u => [s * Math.cos(d * TAU / 360), u * Math.sin(d * TAU / 360)])))];
const SIGNS = 8, SIGN_COLOR = {queued: 'gone', running: 'run', passed: 'ok', failed: 'fail'};
const short = name => name.length > 20 ? name.slice(0, 19) + '…' : name;
// A long display name is cut on the map, and the card has all of it. A planet without one keeps its key as it is.
const planetTag = o => shownName(o) === o.name ? o.name : short(shownName(o));

export function addLabels(E, g2, {cs, ui, icons}) {
  const {W, cam, THEME} = E;
  let fam = '', discs = [], dprO = 1; const slots = new WeakMap(), placed = [], textWidths = new Map(); E.placed = placed;
  const textWidth = (font, txt) => { const key = font + '\0' + txt; let w = textWidths.get(key);
    if (w === undefined) { g2.font = font; w = g2.measureText(txt).width; if (textWidths.size >= 500) textWidths.delete(textWidths.keys().next().value); textWidths.set(key, w); }
    return w; };
  // What belongs to the ring of our own things, to the outside services or to the heart stands still.
  const stands = o => o?.type === 'hub' || o?.type === 'machine' || o?.type === 'core', block = o => o.type === 'machine' || (o.type === 'hub' && o.key !== 'you');
  // The lines under the name of a block, in the same box, so they never stand at another object: the word unknown, or one sign for each job of our CI. In the Machine view a computer also says its state and its load.
  const factLines = o => { if (!o || !block(o)) return []; const state = W.health?.(o); if (state === 'unknown') return [{text: state, signs: []}, W.mode === 'machine' && Array.isArray(W.ciJobs?.(o)) && ciLine(o)].filter(Boolean); // the list of the CI jobs has its own age
    const ci = ciLine(o), load = W.mode === 'machine' && o.type === 'machine' && W.load ? W.load(o) : null;
    return [W.mode === 'machine' && o.type === 'machine' && state && {text: state + (load ? ' · CPU ' + Math.round(load.cpu) + ' % · memory ' + Math.round(load.memory) + ' %' : ''), signs: []}, ci].filter(Boolean); };
  const ciLine = o => { const jobs = W.mode !== 'boss' && o.type === 'machine' ? W.ciJobs?.(o) : null; if (!jobs) return null; if (jobs === 'unknown') return {text: 'CI unknown', signs: []};
    const signs = jobs.length > SIGNS ? jobs.filter(j => j !== 'passed').concat(jobs.filter(j => j === 'passed')).slice(0, SIGNS) : jobs, rest = jobs.length - signs.length;
    return {text: !signs.length ? 'CI idle' : (E.phone ? '' : 'own CI') + (rest ? ' +' + rest : ''), signs}; };
  const factFont = () => '500 10px ' + fam, lineH = () => E.phone ? 11 : 13, factH = o => factLines(o).length * lineH(), signStep = () => E.phone ? 8 : 11;
  const factWidth = f => (f.text ? textWidth(factFont(), f.text) + (f.signs.length ? 6 : 0) : 0) + f.signs.length * signStep(), factsWidth = o => max(0, ...factLines(o).map(factWidth));
  // Each sign has its own form, so it reads without its colour.
  function drawFacts(f, cx, y, alpha) { let x = cx - factWidth(f) / 2; g2.font = factFont(); g2.textAlign = 'left'; g2.textBaseline = 'top';
    if (f.text) { g2.fillStyle = 'rgba(228,236,255,' + alpha * .9 + ')'; g2.fillText(f.text, x, y); x += textWidth(factFont(), f.text) + 6; }
    const step = signStep(), m = y + 5.5, q = E.phone ? 3.1 : 3.6; x += step / 2; g2.lineWidth = 1.3; g2.globalAlpha = alpha;
    for (const sign of f.signs) { g2.strokeStyle = g2.fillStyle = THEME.colors[SIGN_COLOR[sign]]; g2.beginPath();
      if (sign === 'passed') { g2.rect(x - q, m - q, 2 * q, 2 * q); g2.moveTo(x - 1.9, m + .1); g2.lineTo(x - .5, m + 1.6); g2.lineTo(x + 2, m - 1.6); }
      else if (sign === 'failed') { g2.moveTo(x, m - q - 1); g2.lineTo(x + q + 1, m); g2.lineTo(x, m + q + 1); g2.lineTo(x - q - 1, m); g2.closePath(); }
      else g2.arc(x, m, q, 0, TAU);
      if (sign === 'running') g2.fill(); else g2.stroke(); x += step; }
    g2.globalAlpha = 1; }
  // a label keeps clear of other labels and of every other object's disc (and its own avatar/core disc when anchor is outside)
  const free = (x, y, w, h, own, over) => { if (x < 3 || y < 3 || x + w > iw - 3 || y + h > ih - 3) return false; for (const r of placed) if (x < r[0] + r[2] && x + w > r[0] && y < r[1] + r[3] && y + h > r[1]) return false;
    for (const d of discs) { if (over && !d.hw) continue;
      if (d.round && stands(own) && !own.span) { const [cx, cy, rx, ry] = d.round; if (hypot(max(x - cx, 0, cx - x - w) / rx, max(y - cy, 0, cy - y - h) / ry) < 1) return false; } // in the Machine view it keeps off the whole round instead
      if (stands(own) && (d.a.turn || d.a.anchor) && (!own.span || d.a.route)) continue; // a name that stands never dodges what passes, but the name of a computer keeps off the agents that go round
      if (d.hw && d.a !== own) { if (x < d.x + d.hw && x + w > d.x - d.hw && y < d.y + d.hh && y + h > d.y - d.hh) return false; continue; }
      if (d.a === own || d.x + d.r <= x || d.x - d.r >= x + w || d.y + d.r <= y || d.y - d.r >= y + h) continue;
      const dx = max(x - d.x, 0, d.x - x - w), dy = max(y - d.y, 0, d.y - y - h);
      if (dx * dx + dy * dy < d.r * d.r) return false;
    }
    return true; };
  const rr = (x, y, w, h, r) => { g2.beginPath(); if (g2.roundRect) g2.roundRect(x, y, w, h, r); else g2.rect(x, y, w, h); };
  function chip(txt, x, y, off, col, strong, alpha, mem, own, over, edge) { const font = (strong ? '700 ' : '500 ') + (E.phone ? 11 : 12) + 'px ' + fam, w = textWidth(font, txt) + 26, h = 22, first = mem && mem.ci || 0;
    const ways = W.mode === 'machine' ? AWAY.length : 4;
    for (let j = 0; j < ways; j++) { const i = (first + j) % ways, [ux, uy] = AWAY[i], cx = x + ux * off + (ux - 1) * w / 2, cy = y + uy * off + (uy - 1) * h / 2; if (!free(cx, cy, w, h, own, over)) continue;
      if (edge) { const lx = clamp(x, cx, cx + w), ly = clamp(y, cy, cy + h), d = hypot(lx - x, ly - y) || 1; g2.globalAlpha = alpha * .7; g2.strokeStyle = col; g2.lineWidth = 1; g2.beginPath(); g2.moveTo(x + (lx - x) / d * edge, y + (ly - y) / d * edge); g2.lineTo(lx, ly); g2.stroke(); }
      if (mem) mem.ci = i; placed.push([cx - 3, cy - 3, w + 6, h + 6, txt]); g2.font = font; g2.globalAlpha = alpha; g2.fillStyle = 'rgba(5,8,16,.78)'; rr(cx, cy, w, h, THEME.chipR === undefined ? 11 : THEME.chipR); g2.fill(); g2.strokeStyle = col; g2.lineWidth = strong ? 1.5 : 1; g2.globalAlpha = alpha * (strong ? .95 : .5); g2.stroke();
      g2.globalAlpha = alpha; g2.fillStyle = col; g2.beginPath(); g2.arc(cx + 11, cy + h / 2, 3, 0, TAU); g2.fill(); g2.fillStyle = '#eef3ff'; g2.textBaseline = 'middle'; g2.textAlign = 'left'; g2.fillText(txt, cx + 19, cy + h / 2 + .5); g2.globalAlpha = 1; return true; }
    return false; }
  function nameTag(txt, x, y, size, alpha, weight, own, leader, width) {
    const font = weight + ' ' + size + 'px ' + fam, w = width || textWidth(font, txt) + 10, facts = factLines(own), h = size + 4 + factH(own), cx = clamp(x - w / 2, 3, iw - 3 - w);
    if (!free(cx, y, w, h, own)) return null;
    placed.push([cx, y, w, h, txt]);
    // Subtle dark scrim behind labels keeps text legible over bright geometry and blooms.
    g2.save(); g2.globalAlpha = min(1, alpha + .15); g2.fillStyle = 'rgba(4,7,16,.62)'; rr(cx, y - 1, w, h + 2, 5); g2.fill();
    if (leader) {
      const lx = leader[0] < cx ? cx : leader[0] > cx + w ? cx + w : clamp(leader[0], cx + 4, cx + w - 4);
      const ly = leader[1] < y ? y : leader[1] > y + h ? y + h : clamp(leader[1], y + 3, y + h - 3);
      g2.strokeStyle = 'rgba(190,210,255,.32)'; g2.lineWidth = 1; g2.beginPath(); g2.moveTo(leader[0], leader[1]); g2.lineTo(lx, ly); g2.stroke();
    }
    g2.restore();
    const tx = cx + w / 2; g2.font = font; g2.textAlign = 'center'; g2.textBaseline = 'top';
    g2.fillStyle = 'rgba(0,0,0,.7)'; g2.fillText(txt, tx + 1, y + 2);
    g2.fillStyle = 'rgba(228,236,255,' + alpha + ')'; g2.fillText(txt, tx, y + 1);
    facts.forEach((f, i) => drawFacts(f, cx + w / 2, y + size + 4 + i * lineH(), alpha));
    return {x: cx + w / 2, y};
  }
  const objOff = (o, p) => o.type === 'core' ? clamp(o.r * p.s, 18, 38) + 5
    : block(o) ? clamp(o.r * p.s * 1.5, 12, 90) + 3 : o.type === 'hub' ? clamp(o.r * p.s * 1.15, 12, 20) + 3
    : clamp(o.r * p.s * 1.35, 14, 26) + 4;
  function objTag(o, p, txt, sz, alpha, weight, cp) {
    const off = objOff(o, p), rVis = off - (o.type === 'hub' ? 3 : 4), h = sz + 4 + factH(o);
    const w = max(textWidth(weight + ' ' + sz + 'px ' + fam, txt), factsWidth(o)) + 10, hw = w / 2;
    let barBox = null;
    if (o.type === 'project' && o.total > 0) {
      const d = o.r * 2.05, bp = cam.project(o.x - cam.up[0] * d, o.y - cam.up[1] * d, o.z - cam.up[2] * d);
      if (bp) { const bw = o.r * bp.s * 1.9 + 4; barBox = [bp.x - bw, bp.y - 7, bw * 2, 14]; }
    }
    const hitsBar = (cx, sy) => {
      if (!barBox) return false;
      return cx < barBox[0] + barBox[2] && cx + w > barBox[0] && sy < barBox[1] + barBox[3] && sy + h > barBox[1];
    };
    const rOwn = o.r * p.s * .75, hub = o.type === 'hub', big = o.type === 'project' || o.type === 'machine';
    // In the Machine view the name of a computer stands under its round of agents, on the side of the reader.
    if (o.span) { const low = cam.project(o.x + Math.sin(cam.yaw) * o.span, o.y, o.z + Math.cos(cam.yaw) * o.span), hit = low && nameTag(txt, low.x, low.y + 2, sz, alpha, weight, o, undefined, w); if (hit) return hit; }
    const slot = slots.get(o);
    const tryAt = (sx, sy, ldr, side, reuse) => {
      const cx = clamp(sx - hw, 3, iw - 3 - w);
      if ((side > 0 && cx < p.x + rOwn) || (side < 0 && cx + w > p.x - rOwn) || hitsBar(cx, sy)) return null;
      const box = nameTag(txt, sx, sy, sz, alpha, weight, o, ldr, w);
      if (box && !reuse && !o.route) {
        const far = hypot(max(0, Math.abs(box.x - p.x) - hw), max(0, Math.abs(sy + h / 2 - p.y) - h / 2)) > (hub ? 56 : 42);
        slots.set(o, {mode: W.mode, off, w, h, dx: sx - p.x, dy: sy - p.y, side, leader: ldr && [ldr[0] - p.x, ldr[1] - p.y], far});
      }
      return box;
    };
    // Keep a legal fallback when an orbiting worker uncovers the preferred spot.
    // A name that stands takes the best free place again as soon as the camera rests.
    if (!o.route && slot?.mode === W.mode && slot.w === w && slot.h === h && Math.abs(slot.off - off) < .01 && !((slot.far || stands(o)) && cs.rest)) {
      const l = slot.leader, old = tryAt(p.x + slot.dx, p.y + slot.dy, l && [p.x + l[0], p.y + l[1]], slot.side, true);
      if (old) return old;
    }
    const ox = hub && cp ? p.x - cp.x : 0, oy = hub && cp ? p.y - cp.y : 1;
    const sides = ox < -1 ? [-1, 1] : [1, -1], upFirst = hub && cp && (W.mode === 'project' ? o.key === 'you' : oy < -1);
    const hit = !upFirst && tryAt(p.x, p.y + off, undefined, 0);
    if (hit || o.route) return hit;
    if (upFirst) { const up = tryAt(p.x, p.y - off - h, undefined, 0); if (up) return up; }
    const rings = big ? [0, 8, 16, 24, 30, 42, 54, 68, 84] : hub ? [0, 6, 12, 18, 26, 34, 42, 50] : [0, 8, 14];
    const rl = hypot(ox, oy), hh = h / 2;
    for (const extra of rings) {
      const d = off + extra, r2 = rVis * .7;
      if (hub && rl > 2) {
        const a0 = Math.atan2(oy, ox);
        for (let k = 0; k < 16; k++) for (const s of k ? [1, -1] : [1]) {
          const a = a0 + s * k * .2, ux = Math.cos(a), uy = Math.sin(a);
          const sx = p.x + ux * (d + hw * Math.abs(ux)), sy = p.y + uy * (d + hh * Math.abs(uy)) - hh;
          const rad = tryAt(sx, sy, [p.x + ux * rVis, p.y + uy * rVis], ux > .3 ? 1 : ux < -.3 ? -1 : 0);
          if (rad) return rad;
        }
      }
      let res = (upFirst ? tryAt(p.x, p.y + d, [p.x, p.y + rVis], 0) : extra && tryAt(p.x, p.y + d, [p.x, p.y + rVis], 0))
        || tryAt(p.x, p.y - d - h, [p.x, p.y - rVis], 0);
      if (res) return res;
      for (const s of sides) {
        const sx = p.x + s * (d + hw);
        res = tryAt(sx, p.y - h / 2, [p.x + s * rVis, p.y], s) || tryAt(sx, p.y - h - 2, [p.x + s * r2, p.y - r2], s) || tryAt(sx, p.y + 2, [p.x + s * r2, p.y + r2], s);
        if (res) return res;
      }
      for (const dx of big || hub ? [18, -18, 36, -36] : [18, -18]) {
        const s = dx > 0 ? 1 : -1;
        res = tryAt(p.x + dx, p.y + d, [p.x + s * r2, p.y + r2], 0) || tryAt(p.x + dx, p.y - d - h, [p.x + s * r2, p.y - r2], 0);
        if (res) return res;
      }
    }
    return null;
  }
  // the repositories of a plot in a small line under its name: the most names that fit the screen and the other labels, then the count of the rest
  function repoLine(names, x, y, own) { const font = '500 10px ' + fam, room = 2 * min(x - 3, iw - 3 - x) - 8;
    for (let k = names.length; k > 0; k--) { const txt = names.slice(0, k).join(', ') + (k < names.length ? ' +' + (names.length - k) + ' more' : '');
      if (textWidth(font, txt) <= room && nameTag(txt, x, y, 10, .66, 500, own)) return; }
    if (names.length) nameTag(names.length === 1 ? '1 repository' : names.length + ' repositories', x, y, 10, .66, 500, own); }
  // Machine: the name of a planet stands once at each computer, outside its rounds and beside the arc of its agents. A planet with agents in an inner lane only gets a thin line from there to its name. A name without room stays away.
  const shades = new Map(), shade = p => { const c = THEME.planet(p), key = c.join(); if (!shades.has(key)) shades.set(key, 'rgb(' + c.map(v => Math.round(v * 255)).join() + ')'); return shades.get(key); };
  const beside = (x, y, a, b) => { const dx = b.x - a.x, dy = b.y - a.y, t = clamp(((x - a.x) * dx + (y - a.y) * dy) / (dx * dx + dy * dy || 1), 0, 1); return hypot(x - a.x - t * dx, y - a.y - t * dy); };
  function planets() { const font = '600 10px ' + fam, h = 14;
    for (const m of W.machines) { if (!m.span || m.route || (E.follow && !E.inFocus(m))) continue; const crews = new Map(), rim = max(0, ...W.agents.filter(a => a.anchor === m).map(a => a.orad));
      for (const a of W.agents) if (a.anchor === m && !a.route && a.vis > .5) { if (!crews.has(a.project)) crews.set(a.project, []); crews.get(a.project).push(a); }
      for (const [o, all] of crews) { const outer = all.filter(a => a.orad > rim - .1), crew = outer.length ? outer : all, inner = !outer.length && max(...all.map(a => a.orad + a.r * 1.3)), txt = planetTag(o), w = textWidth(font, txt) + 8, angle = a => Math.atan2(a.z - m.z, a.x - m.x), mid = Math.atan2(crew.reduce((s, a) => s + Math.sin(angle(a)), 0), crew.reduce((s, a) => s + Math.cos(angle(a)), 0));
        const reach = max(...crew.map(a => { const d = angle(a) - mid; return Math.abs(Math.atan2(Math.sin(d), Math.cos(d))) + a.slot / 2; }));
        for (const part of [0, .3, -.3, .6, -.6, .85, -.85]) { const g = mid + part * reach, at = r => cam.project(m.x + Math.cos(g) * r, m.y, m.z + Math.sin(g) * r), p = at(m.span), q = at(m.span * .9); if (!p || !q) continue;
          const d = hypot(p.x - q.x, p.y - q.y) || 1, ux = (p.x - q.x) / d, uy = (p.y - q.y) / d, x = p.x + (ux - 1) * w / 2, y = p.y + (uy - 1) * h / 2; if (!free(x, y, w, h)) continue;
          if (inner) { const from = at(inner); if (!from || discs.some(({a, x, y, r}) => a.type === 'agent' && !all.includes(a) && beside(x, y, from, p) < r)) continue; g2.globalAlpha = .8; g2.strokeStyle = shade(o); g2.lineWidth = 1; g2.beginPath(); g2.moveTo(from.x, from.y); g2.lineTo(p.x, p.y); g2.stroke(); g2.globalAlpha = 1; }
          placed.push([x, y, w, h, txt]); g2.fillStyle = 'rgba(4,7,16,.62)'; rr(x, y, w, h, 5); g2.fill(); g2.font = font; g2.textAlign = 'center'; g2.textBaseline = 'middle'; g2.fillStyle = shade(o); g2.fillText(txt, x + w / 2, y + h / 2 + .5); break; } } } }
  const color = a => THEME.colors[THEME.state[stateKey(a)]];
  const proj = new Map();
  let lastDrawAt = -1e9, iw, ih;
  function draw(nowMs = 0, force = true, fast = true) {
    const m = cs.m;
    if (!force && !fast && nowMs - lastDrawAt < 60) return;
    iw = innerWidth; ih = innerHeight;
    if (!fam) fam = getComputedStyle(document.body).fontFamily;
    lastDrawAt = nowMs;
    g2.setTransform(dprO, 0, 0, dprO, 0, 0); g2.clearRect(0, 0, iw, ih); placed.length = 0; proj.clear();
    placed.push([0, 0, iw, m.t - 4], [0, ih - m.b - 2, iw, m.b + 2]); if (m.r > 30) placed.push([iw - m.r, 0, m.r, ih]); if (m.l > 30) placed.push([0, 0, m.l, ih]);
    for (const o of W.objs) if (o.vis > .02 || o === W.sel) { const p = cam.project(o.x, o.y, o.z); if (p) proj.set(o, p); }
    const raw = (o, v = .5) => o.vis > v ? (proj.get(o) || null) : null; icons(o => raw(o));
    const P = (o, v) => { const p = raw(o, v); return p && o.drawn ? {x: o.drawn.x, y: o.drawn.y, w: p.w, s: p.s} : p; };
    const bossMode = W.mode === 'boss';
    discs.length = 0;
    for (const a of W.agents) { const p = raw(a, .02); if (!p) continue;
      if (a.drawn && a.vis > .2) discs.push({a, x: a.drawn.x, y: a.drawn.y, r: a.drawn.r + 2});
      discs.push({a, x: p.x, y: p.y, r: bossMode ? a.r * p.s : a.r * p.s * (W.mode === 'machine' ? 1.1 : .45)}); }
    for (const o of W.objs) { if (o.type === 'agent') continue; const p = raw(o, .2); if (p) discs.push({a: o, x: p.x, y: p.y, ...block(o) && {hw: o.r * p.s * .8 + 2, hh: o.r * p.s * (1.5 * Math.abs(Math.cos(cam.pitch)) + .5 * Math.abs(Math.sin(cam.pitch))) + 2}, r: o.type === 'core' ? min(o.r * p.s * .45, 22) : o.r * p.s * .65}); }
    if (W.mode === 'machine') for (const d of discs) { const o = d.a; if (!o.span || o.route) continue; const at = (u, v) => cam.project(o.x + Math.cos(cam.yaw) * u * o.span + Math.sin(cam.yaw) * v * o.span, o.y, o.z - Math.sin(cam.yaw) * u * o.span + Math.cos(cam.yaw) * v * o.span), far = at(0, -1), low = at(0, 1), side = at(1, 0);
      if (far && low && side) d.round = [d.x, (far.y + low.y) / 2, Math.abs(side.x - d.x), Math.abs(low.y - far.y) / 2]; }
    const shown = a => { const p = P(a); return p && p.x >= m.l && p.x <= iw - m.r && p.y >= m.t && p.y <= ih - m.b; };
    // The agent that you tapped gets its mark first, so a crowd cannot take it, then red waits.
    const waiting = W.agents.filter(a => a.state === 'wait' && (!E.follow || E.inFocus(a)) && shown(a)).sort((a, b) => (b === W.sel) - (a === W.sel) || attention(a) - attention(b) || (a.id < b.id ? -1 : 1));
    const cp = W.core ? raw(W.core, -1) : null;
    // Names that stand come first, so nothing that moves can push them away. In Boss the planets stand too, and their names go before those of the computers beside them.
    if (stands(W.sel)) selected();
    if (ui.labels) places(bossMode ? ['project', 'hub', 'machine'] : W.mode === 'machine' ? ['machine', 'core', 'hub'] : ['hub', 'machine']);
    // In the Machine view the mark goes further out in small steps, with a thin line to its agent. It never covers another agent there, only the mark of the agent that you tapped may do so.
    const [rings, step] = W.mode === 'machine' ? [20, 12] : [NEED_RINGS, RING];
    for (const a of waiting) { const p = P(a), off = a.r * p.s * 1.7 + 8; for (let k = 0; k < (W.mode === 'machine' && a !== W.sel ? 1 : 2) * rings && !chip(NEED_WORDS[a.why], p.x, p.y, off + step * (k % rings), color(a), true, 1, a, a, k >= rings, k % rings && W.mode === 'machine' ? a.r * p.s * 1.3 : 0); k++); }
    if (W.sel && W.sel.type !== 'agent' && !stands(W.sel)) selected();
    if (ui.labels && !bossMode) places(['project']);
    if (ui.labels && W.mode === 'machine') planets();
    if (!ui.labels) return; let budget = W.maxHero;
    if (!E.historyView) for (const x of W.fx) if (x.type === 'note' && (!E.follow || E.inFocus(x.o)) && x.top) { const o = x.o, p = P(o, -1); if (p) chip(x.label, p.x, p.y, o.r * p.s * 2.3 + 8, THEME.colors[x.kc], true, clamp((x.life - (W.t - x.t0)) / .5, 0, 1), x, o); }
    for (const f of (E.historyView || W).flights) if ((E.follow ? E.follow.flight === f && !f.back : f.hero) && budget > 0) { const k = easeIO(((E.historyView || W).t - f.t0) / f.dur); if (k < .05) continue; const q = E.pos(f, k), p = cam.project(q[0], q[1], q[2]); if (p && chip(f.label, p.x, p.y, 13, THEME.colors[f.kc], false, 1, f)) budget--; }
    if (!E.historyView) for (const x of W.fx) if (x.type === 'note' && (!E.follow || E.inFocus(x.o)) && !x.top && budget > 0) { const p = P(x.o); if (p && chip(x.label, p.x, p.y, x.o.r * p.s + 10, THEME.colors[x.kc], false, clamp((x.life - (W.t - x.t0)) / .5, 0, 1), x, x.o)) budget--; }
    if (W.mode !== 'machine') places(['core']);
    function selected() { const o = W.sel, p = P(o); if (p) objTag(o, p, shownName(o), 13, 1, 700, cp); }
    function places(kinds) { for (const kind of kinds) for (const o of W.objs) { if (o === W.sel || o.type !== kind || (E.follow && !E.inFocus(o))) continue; const p = P(o); if (!p) continue;
      const plot = kind === 'project', hit = objTag(o, p, plot ? planetTag(o).toUpperCase() : o.name, E.phone && !plot ? 11 : 12, .9, plot ? 700 : 600, cp);
      if (plot && hit) repoLine(W.projRepos?.(o) || [], hit.x, hit.y + 18, o); } }
  }
  return {draw, scale: d => { dprO = d; }};
}
