// Which object a tap hits. The objects whose drawn disc holds the point come first. Only when none does, those within a finger's width compete. Of the competitors the nearest to the camera wins, and among those within one percent of that depth the smallest. The list order changes nothing.
import {max, hypot} from './gl.mjs';

export function pickAt(objs, project, x, y, phone) {
  const drawn = [], finger = [];
  for (const o of objs) { if (o.vis < .5) continue; const p = project(o.x, o.y, o.z); if (!p) continue;
    if (o.drawn) { p.x = o.drawn.x; p.y = o.drawn.y; } // a moved image answers where it is drawn
    const d = hypot(p.x - x, p.y - y), r = max(o.r * p.s * 1.2, o.drawn?.r ?? 0);
    if (d < r) drawn.push({o, w: p.w}); else if (d < max(phone ? 26 : 22, r)) finger.push({o, w: p.w}); }
  const hits = drawn.length ? drawn : finger;
  if (!hits.length) return null;
  const near = Math.min(...hits.map(h => h.w)) * 1.01;
  return hits.filter(h => h.w <= near).reduce((a, b) => b.o.r < a.o.r || (b.o.r === a.o.r && b.w < a.w) ? b : a).o;
}
