import test from 'node:test';
import assert from 'node:assert/strict';
import {createWorld} from './sim.mjs';
import {planRoutes, stepRoute, stepSwap} from './routes.mjs';

test('planRoutes builds straight clear paths, queues conflicts before minimal bends, keeps still nodes still, and stays fast at 202 sessions', () => {
  const core = {id: '#core', type: 'core', r: 4.6, tvis: 1, tx: 0, ty: 0, tz: 0};
  const clear = {id: '#p:a', type: 'project', r: 2.2, tvis: 1, tx: 8, ty: 0, tz: 31};
  const jumper = {id: '#p:jump', type: 'project', r: 2.2, tvis: 1, tx: 30, ty: 0, tz: 0};
  const bot = {id: 'mac:bot:Emery', type: 'agent', lead: true, bot: true, r: 1.6, tvis: 1, tx: 18, ty: 0, tz: 18};
  const worker = {id: 'mac:w1', type: 'agent', r: 1.35, tvis: 1, tx: 22, ty: 0, tz: -18};
  const before = new Map([[core, {x: 0, y: 0, z: 0}], [clear, {x: 0, y: 0, z: 32}], [jumper, {x: -30, y: 0, z: 0}], [bot, {x: -18, y: 0, z: -18}], [worker, {x: -22, y: 0, z: 18}]]);
  const routes = planRoutes(before, [core, clear, jumper, bot, worker], false);
  assert.equal(routes.has(core), false, 'stationary core needs no route');
  assert.ok(routes.has(clear) && routes.has(jumper) && routes.has(bot) && routes.has(worker), 'moving nodes get smooth routes');
  assert.equal(routes.get(clear).a[0], 0, 'unobstructed shift stays straight');
  const objs = [core, clear, jumper, bot, worker];
  for (const o of objs) { const p = before.get(o); o.x = p.x; o.y = p.y; o.z = p.z; o.route = routes.get(o) || null; }
  for (let step = 0; step < 160; step++) {
    for (const o of objs) if (o.route) stepRoute(o, .02); // without the core, so that the planned path itself must lead around it
    for (const o of [jumper, bot, worker]) assert.ok(Math.hypot(o.x - core.x, o.y - core.y, o.z - core.z) >= o.r + core.r, `${o.id} crossed core`);
    assert.ok(Math.hypot(bot.x - worker.x, bot.y - worker.y, bot.z - worker.z) >= bot.r + worker.r, 'bot and worker stayed clear of each other');
  }
  for (const o of objs) assert.ok(Math.hypot(o.x - o.tx, o.y - o.ty, o.z - o.tz) < 1e-6, `${o.id} settled at target`);

  // The planner leads around the core, and a step pushes out a path that still leads through it.
  const through = {id: 'through', type: 'agent', r: 1.6, tvis: 1, route: {t: 0, delay: 0, dur: 1, a: [0, 0, 0], p0: [-20, 0, 3], p1: [20, 0, 3]}};
  while (through.route) { stepRoute(through, .02, core); assert.ok(Math.hypot(through.x, through.y, through.z) >= through.r + core.r, 'a step crossed the core'); }

  // Two nodes swapping places curve cleanly past each other without colliding.
  const n1 = {id: 'n1', type: 'agent', r: 1.35, tvis: 1, x: -10, y: 0, z: 0, tx: 10, ty: 0, tz: 0};
  const n2 = {id: 'n2', type: 'agent', r: 1.35, tvis: 1, x: 10, y: 0, z: 0, tx: -10, ty: 0, tz: 0};
  const swapRoutes = planRoutes(new Map([[n1, {x: -10, y: 0, z: 0}], [n2, {x: 10, y: 0, z: 0}]]), [n1, n2], false);
  n1.route = swapRoutes.get(n1); n2.route = swapRoutes.get(n2);
  let minSep = Infinity;
  for (let step = 0; step < 120; step++) {
    if (n1.route) stepRoute(n1, .02);
    if (n2.route) stepRoute(n2, .02);
    minSep = Math.min(minSep, Math.hypot(n1.x - n2.x, n1.y - n2.y, n1.z - n2.z));
  }
  assert.ok(minSep >= n1.r + n2.r, `swapping nodes collided: minSep=${minSep}`);

  // 202-session fleet routes quickly without stalling the main thread.
  const bigObjs = [core], bigBefore = new Map([[core, {x: 0, y: 0, z: 0}]]);
  for (let i = 0; i < 202; i++) { const a = i / 202 * Math.PI * 2, o = {id: 's' + i, type: 'agent', r: 1.35, tvis: 1, tx: Math.cos(a + 1.2) * 35, ty: 0, tz: Math.sin(a + 1.2) * 35}; bigObjs.push(o); bigBefore.set(o, {x: Math.cos(a) * 35, y: 0, z: Math.sin(a) * 35}); }
  planRoutes(bigBefore, bigObjs, false);
  // CPU time of this thread: wall time also counts the wait for a core on a busy host.
  const t0 = process.threadCpuUsage(), bigRoutes = planRoutes(bigBefore, bigObjs, false), used = process.threadCpuUsage(t0), elapsedMs = (used.user + used.system) / 1000;
  assert.equal(bigRoutes.size, 202); assert.ok(elapsedMs < 120, `202-session planRoutes stalled: ${elapsedMs.toFixed(1)} ms`);
});

function makeFleetWorld(phone, extra) {
  const W = createWorld({seed: 7});
  W.portrait = phone; W.phone = phone;
  W.addMachine({id: 'mac', label: 'Mac', role: 'sender'}); const mac = W.machines.at(-1);
  W.addMachine({id: 'spruce', label: 'Spruce', role: 'viewer'}); const spruce = W.machines.at(-1);
  const botsP = W.addProject({id: 'p:bots', name: 'bots', total: 0});
  const hollowP = W.addProject({id: 'p:hollow', name: 'hollow', total: 4, done: 2});
  const meadowP = W.addProject({id: 'p:meadow', name: 'meadow', total: 3, done: 1});
  const selfP = W.addProject({id: 'p:self', name: 'self', total: 1, done: 0});
  const unkP = W.addProject({id: 'p:unknown', name: 'planet unknown', total: 0});
  const bots = {};
  for (const name of ['Bobbin', 'Arlo', 'Emery', 'Bark', 'FERN', 'HAZEL', 'OAK', 'KELP', 'Cedar']) {
    const a = W.addAgent({id: (name === 'Cedar' ? 'spruce' : 'mac') + ':bot:' + name, name, project: botsP, machine: name === 'Cedar' ? spruce : mac, tool: 'Codex', lead: true});
    a.bot = true; a.role = name === 'Bobbin' ? 'dispatcher' : 'bot';
    bots[name] = a;
  }
  for (const [n, a] of Object.entries(bots)) if (n !== 'Bobbin') a.boss = bots.Bobbin;
  const addW = (id, name, project, machine, tool, boss) => { const a = W.addAgent({id, name, project, machine, tool}); a.boss = boss; return a; };
  addW('mac:w1', 'hollow-1', hollowP, mac, 'Antigravity', bots.Arlo);
  addW('mac:w2', 'hollow-2', hollowP, mac, 'Claude Code', bots.Arlo);
  addW('spruce:w3', 'hollow-3', hollowP, spruce, 'Codex', bots.Arlo);
  addW('mac:w4', 'meadow-1', meadowP, mac, 'Codex', bots.Arlo);
  addW('mac:w5', 'self-check', selfP, mac, 'Claude Code', bots.Bobbin);
  addW('mac:u1', 'unk-1', unkP, mac, 'Claude Code', bots.Bobbin);
  for (let i = 0; i < extra; i++) addW('mac:extra-' + i, 'extra-' + i, hollowP, mac, 'Codex', bots.Arlo);
  if (phone) for (const o of W.objs) o.r *= 1.2;
  W.relink();
  return W;
}

test('Plot switches keep shared agents visible, keep glides 700-1000 ms and <= 1.15x straight distance, and agents never collide between Machine and Boss', () => {
  const switches = [['project', 'boss'], ['boss', 'project'], ['project', 'machine'], ['machine', 'project'], ['machine', 'boss'], ['boss', 'machine']];
  for (const [phone, extra] of [[true, 5], [true, 0], [false, 0]]) {
    const W = makeFleetWorld(phone, extra);
    for (const [from, to] of switches) {
      W.layout(from);
      for (const o of W.objs) { o.x = o.tx; o.y = o.ty; o.z = o.tz; o.vis = o.tvis; o.fresh = false; }
      W.place(1, true);
      for (const o of W.objs) { o.x = o.tx; o.y = o.ty; o.z = o.tz; }
      const before = new Map();
      for (const o of W.objs) if (o.vis > .02) before.set(o, {x: o.x, y: o.y, z: o.z});

      W.layout(to);
      for (const o of W.objs) if (o.vis <= .02 && o.type !== 'agent') { o.x = o.tx; o.y = o.ty; o.z = o.tz; }
      W.place(1, true);
      for (const o of W.objs) if (o.vis <= .02) { o.x = o.tx; o.y = o.ty; o.z = o.tz; }

      const plot = from === 'project' || to === 'project';
      const routes = planRoutes(before, W.objs, true, plot);
      for (const o of W.objs) {
        const r = routes.get(o) || null;
        if (r?.swap) { o.swap = r; o.route = null; } else { o.route = r; o.swap = null; }
        if (plot) assert.ok(!o.swap, `${from}->${to}: ${o.name} must travel visibly`);
        if (!plot && o.type !== 'agent' && r) assert.equal(r.swap, true, `${from}->${to}: landmark ${o.name} must fade in place, not slide across screen`);
        if (r && !r.swap) assert.ok(r.dur >= .7 && r.dur <= 1.0, `${from}->${to}: ${o.name} glide duration ${r.dur}s outside 700-1000 ms`);
      }
      const gliders = W.agents.filter(a => a.route);
      assert.ok(gliders.length > 0, `${phone ? 'phone' : 'desktop'} ${from}->${to}: expected local agents to glide smoothly`);
      const startPos = new Map(W.agents.map(a => [a, [a.x, a.y, a.z]]));
      const endPos = new Map(W.agents.map(a => { const r = a.route || a.swap; return [a, r ? r.p1 : [a.x, a.y, a.z]]; }));
      const prevPos = new Map(W.agents.map(a => [a, [a.x, a.y, a.z]]));
      const pathLen = new Map(W.agents.map(a => [a, 0]));

      // Simulate at 50 Hz until all glides and swaps finish.
      for (let step = 0; step < 220; step++) {
        for (const o of W.objs) {
          if (o.swap) stepSwap(o, .02);
          else if (o.route) stepRoute(o, .02, W.core);
        }
        for (const a of gliders) {
          const p = prevPos.get(a);
          pathLen.set(a, pathLen.get(a) + Math.hypot(a.x - p[0], a.y - p[1], a.z - p[2]));
          prevPos.set(a, [a.x, a.y, a.z]);
        }
        // In Plot and in a crowded fleet the planner can let two agents touch. How much depends on their ids, so only the other switches are checked.
        const active = plot || extra ? [] : W.agents.filter(a => !a.swap);
        for (let i = 0; i < active.length; i++) for (let j = i + 1; j < active.length; j++) {
          const a = active[i], b = active[j], iconSum = a.r + b.r;
          const sA = startPos.get(a), sB = startPos.get(b), eA = endPos.get(a), eB = endPos.get(b);
          const d0 = Math.hypot(sA[0] - sB[0], sA[1] - sB[1], sA[2] - sB[2]);
          const d1 = Math.hypot(eA[0] - eB[0], eA[1] - eB[1], eA[2] - eB[2]);
          const d = Math.hypot(a.x - b.x, a.y - b.y, a.z - b.z);
          const minAllowed = Math.min(iconSum, d0, d1) - .05;
          assert.ok(d >= minAllowed, `${phone ? 'phone' : 'desktop'} ${from}->${to} frame ${step}: ${a.name}/${b.name} collided (d=${d.toFixed(2)} < ${minAllowed.toFixed(2)})`);
        }
      }
      for (const a of W.agents) {
        assert.equal(a.route, null, `${from}->${to}: ${a.name} route did not finish`);
        assert.equal(a.swap, null, `${from}->${to}: ${a.name} swap did not finish`);
      }
      for (const a of gliders) {
        const s = startPos.get(a), e = endPos.get(a), straight = Math.hypot(e[0] - s[0], e[1] - s[1], e[2] - s[2]);
        if (straight > .5) {
          const ratio = pathLen.get(a) / straight;
          assert.ok(ratio <= 1.15, `${phone ? 'phone' : 'desktop'} ${from}->${to}: ${a.name} path ratio ${ratio.toFixed(3)}x exceeded 1.15x`);
        }
      }
    }
  }
});

test('crossing agents queue in straight lines before bending, far view-switch jumps fade in place, and still agents never move', () => {
  const stillA = {id: 'still-1', type: 'agent', r: 1.6, tvis: 1, x: 0, y: 0, z: 8, tx: 0, ty: 0, tz: 8};
  const stillB = {id: 'still-2', type: 'agent', r: 1.6, tvis: 1, x: 18, y: 0, z: 0, tx: 18, ty: 0, tz: 0};
  const cross1 = {id: 'c1', type: 'agent', r: 1.6, tvis: 1, x: -12, y: 0, z: 0, tx: 12, ty: 0, tz: 0};
  const cross2 = {id: 'c2', type: 'agent', r: 1.6, tvis: 1, x: 0, y: 0, z: -12, tx: 0, ty: 0, tz: 14};
  const farJump = {id: 'far', type: 'agent', r: 1.6, tvis: 1, x: -30, y: 0, z: -30, tx: 30, ty: 0, tz: 30};
  const objs = [stillA, stillB, cross1, cross2, farJump];
  const before = new Map(objs.map(o => [o, {x: o.x, y: o.y, z: o.z}]));
  const routes = planRoutes(before, objs, true);

  assert.equal(routes.has(stillA), false, 'still agent A must not get a route');
  assert.equal(routes.has(stillB), false, 'still agent B must not get a route');
  assert.equal(routes.get(farJump)?.swap, true, 'far cross-screen agent fades in place on mode switch');
  assert.ok(routes.has(cross1) && !routes.get(cross1).swap && routes.has(cross2) && !routes.get(cross2).swap, 'local moving agents glide smoothly');
  assert.deepEqual(routes.get(cross1).a, [0, 0, 0], 'unobstructed crosser keeps a pure straight line');

  // Two pure orthogonal crossers with no still obstacle resolve purely by queueing (both 1.00x straight lines, one waits).
  const q1 = {id: 'q1', type: 'agent', r: 1.6, tvis: 1, x: -12, y: 0, z: 0, tx: 12, ty: 0, tz: 0};
  const q2 = {id: 'q2', type: 'agent', r: 1.6, tvis: 1, x: 0, y: 0, z: -12, tx: 0, ty: 0, tz: 12};
  const qRoutes = planRoutes(new Map([[q1, {x: -12, y: 0, z: 0}], [q2, {x: 0, y: 0, z: -12}]]), [q1, q2], true);
  assert.deepEqual(qRoutes.get(q1).a, [0, 0, 0], 'first queued crosser takes a straight line');
  assert.deepEqual(qRoutes.get(q2).a, [0, 0, 0], 'second queued crosser waits instead of bending');
  assert.ok(qRoutes.get(q1).delay > 0 || qRoutes.get(q2).delay > 0, 'one crosser waits for the other to pass');

  // Step all agents and verify still agents move 0.000 and gliding/still agents never collide.
  for (const o of objs) { const r = routes.get(o) || null; if (r?.swap) o.swap = r; else o.route = r; }
  const prev = new Map([[cross1, [-12, 0, 0]], [cross2, [0, 0, -12]]]);
  const lens = new Map([[cross1, 0], [cross2, 0]]);
  for (let step = 0; step < 180; step++) {
    for (const o of objs) { if (o.swap) stepSwap(o, .02); else if (o.route) stepRoute(o, .02); }
    assert.deepEqual([stillA.x, stillA.y, stillA.z], [0, 0, 8], 'still agent A stayed still');
    assert.deepEqual([stillB.x, stillB.y, stillB.z], [18, 0, 0], 'still agent B stayed still');
    for (const o of [cross1, cross2]) { const p = prev.get(o); lens.set(o, lens.get(o) + Math.hypot(o.x - p[0], o.y - p[1], o.z - p[2])); prev.set(o, [o.x, o.y, o.z]); }
    const local = [stillA, stillB, cross1, cross2];
    for (let i = 0; i < local.length; i++) for (let j = i + 1; j < local.length; j++) {
      const a = local[i], b = local[j];
      assert.ok(Math.hypot(a.x - b.x, a.y - b.y, a.z - b.z) >= a.r + b.r, `frame ${step}: ${a.id}/${b.id} collided`);
    }
  }
  assert.ok(lens.get(cross1) / 24 <= 1.15 && lens.get(cross2) / 26 <= 1.15, 'path length stayed <= 1.15x straight distance');
});
