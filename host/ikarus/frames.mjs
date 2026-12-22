// Ikarus page, part 6: the light of a bot. Its colour comes from the bot's name, its rings from its role, its strength from its work.
import {TAU, sin, min} from './gl.mjs';

// The colours are the Google Calendar colours of the operator. The four projects keep the colour of their calendar entries, the other bots take one more calendar colour each, and the spares go to any bot that is not in the table. Graphite is grey, so it has little saturation.
const calendar = (hue, sat = 1) => ({hue, sat});
export const PALETTE = [calendar(220, .18), calendar(291), calendar(231), calendar(153), calendar(355), calendar(50), calendar(195), calendar(22), calendar(95), calendar(258), calendar(335)];
// Bots with a colour of their own, as a palette slot by lowercase name. The service sends the table, so the page starts with none, and slots outside the table are the spares.
export const NAMED = {};
const hashOf = name => { let h = 2166136261; for (let i = 0; i < name.length; i++) h = Math.imul(h ^ name.charCodeAt(i), 16777619); return h >>> 0; };
// A viewer keeps the colours of bots outside the table in the browser, so a reload gives each of them the colour it had.
const browserStore = {
  read() { try { return JSON.parse(localStorage.getItem('ikarus-colours')) ?? {}; } catch { return {}; } },
  write(held) { try { localStorage.setItem('ikarus-colours', JSON.stringify(held)); } catch { /* a blocked store only loses the memory across reloads */ } }};
// A bot in the table has its colour. Any other bot takes the free spare that lies farthest from the colours in use, and the colours of the table count as in use for the distance, so a bot takes a spare while one is free, and then the colour of a bot of the table that is not there. Beyond the eleven colours a colour is shared, the least used first. A bot that arrives later moves no other bot.
export function makeHues(store = browserStore) {
  const held = new Map(Object.entries(store.read()).filter(([, slot]) => Number.isInteger(slot) && slot >= 0 && slot < PALETTE.length));
  return function hues(bots) {
    if (!bots.length) return new Map();
    const ids = new Set(bots.map(b => b.id)), before = held.size, slotOf = b => Object.hasOwn(NAMED, b.name.toLowerCase()) ? NAMED[b.name.toLowerCase()] : undefined;
    for (const id of held.keys()) if (!ids.has(id)) held.delete(id);
    const fresh = bots.filter(b => slotOf(b) === undefined && !held.has(b.id)).sort((a, b) => a.name < b.name ? -1 : a.name > b.name ? 1 : a.id < b.id ? -1 : 1);
    for (const b of fresh) { const use = PALETTE.map(() => 0), start = hashOf(b.name) % PALETTE.length; for (const slot of held.values()) use[slot]++; for (const o of bots) if (slotOf(o) !== undefined) use[slotOf(o)]++;
      const least = Math.min(...use), apart = slot => Math.min(360, ...[...held.values(), ...Object.values(NAMED)].map(o => { const d = Math.abs(PALETTE[slot].hue - PALETTE[o].hue); return min(d, 360 - d); }));
      // Among the least used colours take the one farthest from the colours already in use. The name only breaks a tie.
      let slot = -1, best = -1; for (let k = 0; k < PALETTE.length; k++) { const s = (start + k) % PALETTE.length; if (use[s] !== least) continue; const d = apart(s); if (d > best) { best = d; slot = s; } }
      held.set(b.id, slot); }
    if (fresh.length || held.size !== before) store.write(Object.fromEntries(held));
    return new Map(bots.map(b => [b.id, PALETTE[slotOf(b) ?? held.get(b.id)]]));
  };
}

// A dispatcher has two rings. A bot with a crew has one, and workers that already left do not count.
export const ringsOf = (bot, agents) => bot.dispatcher ? 2 : agents.some(a => a.boss === bot && a.state !== 'gone') ? 1 : 0;

const tint = ({hue, sat}, s, l, a) => `hsla(${hue} ${Math.round(s * sat)}% ${l}% / ${a})`;
// A frame is light on the additive layer: a pale core that turns to the bot's colour and fades to nothing, and thin pale rings for the role.
export function drawFrame(g, {x, y, r, id, colour, t, work, rings, alpha}) {
  const reach = r * 2.15, phase = hashOf(id) % 628 / 100;
  const k = (.55 + .45 * work) * (1 + (.13 + .10 * work) * sin(t * .8 + phase));
  g.save(); g.globalAlpha = alpha;
  const glow = g.createRadialGradient(x, y, r * .4, x, y, reach);
  glow.addColorStop(0, tint(colour, 46, 84, k * .68)); glow.addColorStop(.25, tint(colour, 61, 70, k * .42)); glow.addColorStop(.6, tint(colour, 60, 65, k * .12)); glow.addColorStop(1, tint(colour, 60, 65, 0));
  g.fillStyle = glow; g.beginPath(); g.arc(x, y, reach, 0, TAU); g.fill();
  g.strokeStyle = tint(colour, 30, 92, .16); g.lineWidth = .75;
  for (let ring = 0; ring < rings; ring++) { g.beginPath(); g.arc(x, y, r * (1.35 + .2 * ring), 0, TAU); g.stroke(); }
  g.restore();
}
