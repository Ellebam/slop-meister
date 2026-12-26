// Ikarus page: the sums of the rings. They follow the shape of the window, and only the plots turn. This file draws nothing and holds no object.
import {TAU, exp, abs, min, max, clamp, lerp} from './gl.mjs';

// How the window looks. wide: 0 is a tall phone, 1 a computer screen, 2 a very flat window such as a phone on its side. small: 1 is a phone, 0 a large screen.
// The aspect counts on a log scale, so halving and doubling the width weigh the same. A flat window loses much of its height to the two bars, so that part counts on top.
const TALL = 390 / 844, BARS = 161, share = (v, from, to) => clamp(Math.log(v / from) / Math.log(to / from), 0, 1);
export const shapeOf = (w, h) => ({wide: share(w / h, TALL, 1.6) + share(w / max(120, h - BARS), 2.1, 3.7), small: clamp((720 - min(w, h)) / 290, 0, 1), low: h > w && w <= 430 ? clamp(844 - h, 0, 300) + (w < 385 ? 40 : 0) : 0}); // low: the pixels that an upright phone is shorter than a common one, its lower bar has one more row when it is narrow
// A small screen shows every object a little larger.
export const sizeOf = small => 1 + .2 * small;
// The camera looks from higher up at a tall window, at the rings more than at the tree, and at the computers with their agents most of all.
export const pitchOf = (mode, wide) => lerp(1, {project: .7, machine: .95}[mode] ?? .5, min(1, wide));

// Good distances for seven shapes. ia, ib: the half axes of the inner ring, ic: how far it moves towards the reader. rx, rz: the way of the plots. oa, ob: the outer ring, up: how far its lower part comes in.
// The names give the place of each service in degrees, 0 is the far side and 90 the right.
const SHAPES = [
  {wide: 0, ia: 8.5, ib: 17, ic: 0, rx: 21, rz: 37, oa: 42, ob: 58, up: 8, claude: -33, gpt: 0, gemini: 33, github: -147, web: -213},
  {wide: .35, ia: 6.6, ib: 15.4, ic: .6, rx: 18.9, rz: 31.5, oa: 32.1, ob: 50.6, up: 0, claude: -5.8, gpt: 36.1, gemini: 60.8, github: -126.4, web: -148.5},
  {wide: .62, ia: 15.8, ib: 15.1, ic: 1, rx: 27.5, rz: 32.3, oa: 41.4, ob: 54.7, up: 0, claude: 13.4, gpt: 60, gemini: 77.7, github: -106.6, web: -127.4},
  {wide: .85, ia: 17.9, ib: 9.2, ic: 1.3, rx: 30.4, rz: 28.2, oa: 50.1, ob: 47.7, up: 0, claude: 45.8, gpt: 74.3, gemini: 93.5, github: -91.2, web: -114.9},
  {wide: 1, ia: 16.5, ib: 9, ic: 2, rx: 33, rz: 32, oa: 53, ob: 35, up: 0, claude: 65, gpt: 90, gemini: 115, github: -77.5, web: -102.5},
  {wide: 1.5, ia: 25.7, ib: 8.9, ic: 2.2, rx: 42.9, rz: 29.6, oa: 67.1, ob: 45.8, up: 0, claude: 72, gpt: 92, gemini: 111, github: -78.9, web: -100.4},
  {wide: 2, ia: 54.5, ib: 13.3, ic: 3, rx: 82.6, rz: 43.4, oa: 122.7, ob: 48.3, up: 0, claude: 65, gpt: 94.1, gemini: 118.8, github: -72.8, web: -109.3},
];
const span = i => SHAPES[i + 1].wide - SHAPES[i].wide, rise = (i, key) => (SHAPES[i + 1][key] - SHAPES[i][key]) / span(i);
// The slope at a row. It is zero at a turning point, so the curve never runs past a row.
function slope(i, key) { if (i < 1 || i > SHAPES.length - 2) return 0; const a = rise(i - 1, key), b = rise(i, key), p = span(i - 1), q = span(i);
  return a * b <= 0 ? 0 : 3 * (p + q) / ((2 * q + p) / a + (q + 2 * p) / b); }
// The distances for any shape: a smooth curve through the rows.
export function distances(wide) { const u = clamp(wide, 0, 2); let i = 0; while (i < SHAPES.length - 2 && u > SHAPES[i + 1].wide) i++;
  const p = SHAPES[i], q = SHAPES[i + 1], d = span(i), t = (u - p.wide) / d, s = 1 - t, out = {};
  for (const key in p) if (key !== 'wide') out[key] = lerp(p[key], q[key], t * t * (3 - 2 * t)) + d * t * s * (slope(i, key) * s - slope(i + 1, key) * t);
  return out; }

// One turn of the plots takes twelve minutes. The angle comes from the wall clock alone, so a reload, another device or a new agent never moves a plot.
export const TURN = 720;
export const turnAt = seconds => seconds % TURN / TURN * TAU;

// A spring without overshoot. It starts softly, follows a goal that still moves and rests about a second after it stops. True means that it rests.
const PULL = 7;
export function spring(value, speed, goal, dt) { const fade = exp(-PULL * dt); let rest = true;
  for (const key in goal) { const off = value[key] - goal[key], c = (speed[key] || 0) + PULL * off, big = max(1, abs(goal[key]));
    value[key] = goal[key] + (off + c * dt) * fade; speed[key] = ((speed[key] || 0) - PULL * c * dt) * fade;
    if (abs(value[key] - goal[key]) > 1e-4 * big || abs(speed[key]) > 1e-3 * big) rest = false; else { value[key] = goal[key]; speed[key] = 0; } }
  return rest; }
