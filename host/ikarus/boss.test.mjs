import test from 'node:test';
import assert from 'node:assert/strict';
import {liveWorld} from './world.mjs';
import {bossOrder} from './sim.mjs';

const START = Date.parse('2026-11-29T10:00:00Z');
const session = (id, extra = {}) => ({id: `spruce:${id}`, host: 'spruce', name: id, tool: 'Claude Code', status: 'connected', plot: 'fixture', projectId: 'spruce:project:fixture', ...extra});
const bot = (name, extra = {}) => session(`bot:${name}`, {name, plot: 'bots', role: 'bot', ...extra});
const crew = (boss, n, plot, tag = boss) => Array.from({length: n}, (_, i) => session(`${tag}-${i}`, {plot, manager: boss, managerHost: 'spruce'}));

// The shape of the live state of board 1072: a dispatcher with bots, two workers of its own and agents that report to nobody.
const fleet = (bots = ['Arlo', 'Emery', 'BIRCH', 'KELP'], per = [3, 2, 0, 2]) => [bot('Bobbin', {role: 'dispatcher'}), ...crew('Bobbin', 2, 'slopmeister', 'own'),
  ...bots.flatMap((n, i) => [bot(n, {manager: 'Bobbin', managerHost: 'spruce'}), ...crew(n, per[i % per.length], ['slopmeister', 'hollow', 'kelp'][i % 3])]),
  ...['x', 'y', 'z'].map(n => session(n, {plot: 'personal'}))];

function boss(sessions, portrait) {
  const W = liveWorld({seed: 3}, () => START); W.link = true; W.portrait = portrait; W.apply({sessions, events: [], aliases: {}, contexts: [], hosts: [...new Set(sessions.map(s => s.host))].map(id => ({id, status: 'live'}))}); W.layout('boss');
  // a higher tier stands higher on a landscape screen and farther away on a portrait one
  const tier = o => portrait ? -o.tz / 2 : o.ty, by = name => W.agents.find(a => a.name === name);
  return {W, tier, by};
}

for (const portrait of [false, true]) test(`the Boss grouping puts the dispatcher over its bots, sorted by name, with each bot's workers in a column under it, ${portrait ? 'on a phone' : 'on a desktop'}`, () => {
  const {W, tier, by} = boss(fleet(), portrait), bots = ['Arlo', 'BIRCH', 'Emery', 'KELP'].map(by), top = by('Bobbin');
  // all four levels: you, then the dispatcher, then the bots, then their workers
  assert.ok(tier(W.hubs.you) > tier(top) + 3 && W.hubs.you.tx === top.tx, 'the operator does not stand over the dispatcher');
  for (const b of bots) assert.ok(tier(top) > tier(b) + 3, `${b.name} is not under the dispatcher`);
  assert.equal(new Set(bots.map(tier)).size, 1, 'the bots do not stand in one row');
  const xs = bots.map(b => b.tx);
  assert.deepEqual(xs, [...xs].sort((a, b) => a - b), 'the bots are not sorted by name from left to right');
  assert.ok(Math.abs(top.tx - (xs[0] + xs[3]) / 2) < .01, 'the dispatcher does not stand over the middle of its bots');
  for (const b of bots) for (const w of W.agents.filter(x => x.boss === b)) { assert.equal(w.tx, b.tx, `${w.name} is not in the column of ${b.name}`); assert.ok(tier(w) < tier(b), `${w.name} is not under ${b.name}`); }
  // the dispatcher's own workers and the agents that report to you stand on its row, never among the bots
  for (const a of W.agents.filter(x => x.name.startsWith('own-') || ['x', 'y', 'z'].includes(x.name))) assert.equal(tier(a), tier(top), `${a.name} is not on the top row`);
  // the fleet heart, its hubs and the plots stand under every agent
  for (const o of [W.core, ...Object.values(W.hubs).filter(h => h !== W.hubs.you), ...W.projects]) for (const a of W.agents) assert.ok(tier(o) < tier(a), `${o.name} is not under ${a.name}`);
});

test('the Boss grouping keeps every agent apart in a large fleet, also with a bot under a bot', () => {
  const names = Array.from({length: 12}, (_, i) => 'Bot' + String(i).padStart(2, '0')), many = fleet(names, [3, 2, 4, 2, 0]).concat(bot('Sub', {manager: 'Bot03', managerHost: 'spruce'}));
  for (const portrait of [false, true]) {
    const {W} = boss(many, portrait), near = [];
    for (const a of W.agents) for (const b of W.agents) if (a.id < b.id && Math.hypot(a.tx - b.tx, a.ty - b.ty, a.tz - b.tz) < 3.5) near.push(`${a.name} ${b.name}`);
    assert.deepEqual(near, [], `agents stand too close ${portrait ? 'on a phone' : 'on a desktop'}`);
    assert.ok(W.agents.every(a => [a.tx, a.ty, a.tz].every(Number.isFinite)));
  }
});

test('a worker that manages sessions stays in the column of its bot, and the Board lists the dispatcher first and its bots in name order', () => {
  const sessions = [...fleet(), session('Zed', {manager: 'BIRCH', managerHost: 'spruce'}), session('Zed-kid', {manager: 'Zed', managerHost: 'spruce'}), session('Aaron', {plot: 'kelp'}), session('Aaron-kid', {plot: 'kelp', manager: 'Aaron', managerHost: 'spruce'})];
  for (const portrait of [false, true]) {
    const {W, by} = boss(sessions, portrait), birch = by('BIRCH');
    for (const n of ['Zed', 'Zed-kid']) assert.equal(by(n).tx, birch.tx, `${n} is not in the column of BIRCH`);
    assert.deepEqual(bossOrder(W).slice(0, 7).map(l => l.name), ['Bobbin', 'Arlo', 'BIRCH', 'Zed', 'Emery', 'KELP', 'Aaron']);
  }
});

test('a bot named like an inherited property does not break the plot layout, and Bobbin stays in the bot corner with no bots under it', () => {
  const W = liveWorld({seed: 3}, () => START); W.link = true;
  W.apply({sessions: [bot('constructor'), bot('toString'), bot('Bobbin', {role: 'dispatcher'}), ...crew('Bobbin', 2, 'slopmeister', 'own')], events: [], aliases: {}, contexts: [], hosts: [{id: 'spruce', status: 'live'}]});
  assert.doesNotThrow(() => W.layout('project'));
  assert.equal(W.agents.find(a => a.name === 'Bobbin').seat.name, 'bots');
});

test('Bobbin stands on top with only workers of its own, the bot row ignores case and depth, and a bot under a bot stays in the row', () => {
  const alone = boss([bot('Bobbin', {role: 'dispatcher'}), ...crew('Bobbin', 2, 'slopmeister', 'own'), bot('Arlo')], false);
  assert.ok(alone.tier(alone.by('Bobbin')) > alone.tier(alone.by('Arlo')) + 3, 'Bobbin is in the bot row');
  const names = ['zed', 'Emery', 'arlo'].map(n => bot(n, {manager: 'Bobbin', managerHost: 'spruce'})), sub = bot('Aaa', {manager: 'Emery', managerHost: 'spruce'});
  const {W, tier} = boss([bot('Bobbin', {role: 'dispatcher'}), ...names, sub], false), row = W.agents.filter(a => a.bot && a.name !== 'Bobbin').sort((a, b) => a.tx - b.tx);
  assert.deepEqual(row.map(a => a.name), ['Aaa', 'arlo', 'Emery', 'zed']);
  assert.equal(new Set(row.map(tier)).size, 1, 'the bots do not stand in one row');
});

test('a bot below a worker that manages it stands in the row by name, and names that differ only by case keep a stable order', () => {
  const sessions = [bot('Bobbin', {role: 'dispatcher'}), bot('Zulu', {manager: 'Bobbin', managerHost: 'spruce'}), session('relay', {plot: 'slopmeister', manager: 'Bobbin', managerHost: 'spruce'}),
    bot('arlo', {manager: 'relay', managerHost: 'spruce'}), bot('alpha', {manager: 'Bobbin', managerHost: 'spruce'}), bot('ALPHA', {manager: 'Bobbin', managerHost: 'spruce'})];
  for (const portrait of [false, true]) {
    const {W} = boss(sessions, portrait), row = W.agents.filter(a => a.bot && a.name !== 'Bobbin').sort((a, b) => a.tx - b.tx).map(a => a.name);
    assert.deepEqual(row, ['ALPHA', 'alpha', 'arlo', 'Zulu']);
    assert.deepEqual(bossOrder(W).filter(a => a.bot && a.name !== 'Bobbin').map(a => a.name), row, 'the Board does not read in the order of the scene');
  }
});

test('a Linux worker that a Mac bot manages hangs under that bot, and a worker that names no manager stands beside the dispatcher, also in a plot the bot oversees', () => {
  const mac = (s, extra) => ({...s, id: s.id.replace(/^spruce:/, 'mac:'), host: 'mac', ...extra});
  const sessions = [mac(bot('Bobbin', {role: 'dispatcher'})), mac(bot('Arlo', {manager: 'Bobbin', managerHost: 'mac'})),
    session('sm-1', {plot: 'slopmeister', manager: 'Arlo', managerHost: 'mac'}), session('hs-1', {plot: 'hollow'}), session('pers-1', {plot: 'personal'})];
  for (const portrait of [false, true]) {
    const {W, tier, by} = boss(sessions, portrait);
    assert.equal(by('sm-1').boss, by('Arlo'));
    assert.equal(by('sm-1').tx, by('Arlo').tx, 'sm-1 is not in the column of Arlo');
    assert.ok(tier(by('sm-1')) < tier(by('Arlo')));
    assert.deepEqual(W.directs.map(a => a.name).sort(), ['hs-1', 'pers-1']);
    for (const n of ['hs-1', 'pers-1']) assert.equal(tier(by(n)), tier(by('Bobbin')), `${n} reports to nobody but is not beside the dispatcher`);
  }
});

test('one bot with many sessions wraps its crew into side-by-side columns under it, on a phone and on a desktop', () => {
  for (const portrait of [false, true]) {
    const {W, tier, by} = boss(fleet(['Arlo', 'Emery', 'KELP'], [2, 9, 1]), portrait), emery = by('Emery'), mine = W.agents.filter(a => a.boss === emery);
    const rows = new Set(mine.map(tier)), cols = new Set(mine.map(a => a.tx));
    assert.equal(mine.length, 9);
    assert.ok(rows.size <= 5, `the crew of nine stands in ${rows.size} rows`);
    assert.equal(cols.size, 2, 'the crew of nine does not wrap into two columns');
    assert.ok(Math.abs((Math.min(...cols) + Math.max(...cols)) / 2 - emery.tx) < .01, 'the columns are not centred under the bot');
    for (const w of mine) assert.ok(tier(w) < tier(emery), `${w.name} is not under Emery`);
    for (const a of W.agents) for (const b of W.agents) if (a.id < b.id) assert.ok(Math.hypot(a.tx - b.tx, a.ty - b.ty, a.tz - b.tz) >= 3.5, `${a.name} and ${b.name} stand too close ${portrait ? 'on a phone' : 'on a desktop'}`);
  }
});

test('a wrapped multi-level crew and a deep reporting chain keep every report strictly below its manager without collisions', () => {
  const multi = [bot('Bobbin', {role: 'dispatcher'}), bot('Emery', {manager: 'Bobbin', managerHost: 'spruce'}),
    session('lead-worker', {plot: 'self', manager: 'Emery', managerHost: 'spruce'}),
    ...Array.from({length: 9}, (_, i) => session('sub-' + i, {plot: 'self', manager: 'lead-worker', managerHost: 'spruce'}))];
  const chain = [bot('Bobbin', {role: 'dispatcher'}), bot('Arlo', {manager: 'Bobbin', managerHost: 'spruce'})];
  for (let i = 0; i < 6; i++) chain.push(session('c-' + i, {plot: 'hollow', manager: i ? 'c-' + (i - 1) : 'Arlo', managerHost: 'spruce'}));
  for (const [label, sessions] of [['wrapped multi-level', multi], ['depth-6 chain', chain]]) for (const portrait of [false, true]) {
    const {W, tier} = boss(sessions, portrait);
    for (const w of W.agents) if (w.boss && !w.bot) assert.ok(tier(w) < tier(w.boss) - 1, `${label}: ${w.name} (${tier(w)}) is not below ${w.boss.name} (${tier(w.boss)})`);
    for (const a of W.agents) for (const b of W.agents) if (a.id < b.id) assert.ok(Math.hypot(a.tx - b.tx, a.ty - b.ty, a.tz - b.tz) >= 3.5, `${label}: ${a.name} and ${b.name} collide`);
    for (const o of [W.core, ...W.projects]) for (const a of W.agents) assert.ok(tier(o) < tier(a), `${label}: ${o.name} is not below ${a.name}`);
  }
});

test('W.phone governs phone spacing separately from W.portrait orientation', () => {
  const mk = (portrait, phone) => {
    const W = liveWorld({seed: 3}, () => START); W.link = true; W.portrait = portrait; W.phone = phone;
    W.apply({sessions: fleet(), events: [], aliases: {}, contexts: [], hosts: [{id: 'spruce', status: 'live'}]}); W.layout('boss'); return W;
  };
  const span = W => { const xs = W.agents.filter(a => a.bot && a.name !== 'Bobbin').map(a => a.tx); return Math.max(...xs) - Math.min(...xs); };
  const landDesk = mk(false, false), landPhone = mk(false, true), tallDesk = mk(true, false), portPhone = mk(true, true);
  assert.ok(span(landPhone) < span(landDesk), `landscape phone (${span(landPhone)}) must use tighter spacing than desktop (${span(landDesk)})`);
  assert.ok(span(tallDesk) > span(portPhone), `tall desktop (${span(tallDesk)}) must keep desktop spacing over portrait phone (${span(portPhone)})`);
  assert.equal(tallDesk.hubs.you.ty, portPhone.hubs.you.ty, 'both portrait layouts share portrait orientation axes');
});
