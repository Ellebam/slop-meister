import test from 'node:test';
import assert from 'node:assert/strict';
import {pickAt} from './pick.mjs';

// a flat camera: the screen place is x and y, the depth is z
const project = (x, y, z) => ({x, y, w: z, s: 10});
const obj = (name, x, y, z, r = 1) => ({name, x, y, z, r, vis: 1});
const hit = (objs, x = 100, y = 100) => pickAt(objs, project, x, y, true)?.name;

test('a tap on several objects opens the nearest to the camera, then the smaller one', () => {
  assert.equal(hit([obj('far', 100, 100, 40), obj('near', 105, 100, 20), obj('mid', 100, 105, 30)]), 'near');
  assert.equal(hit([obj('near', 105, 100, 20), obj('far', 100, 100, 40)]), 'near', 'the order of the list changes nothing');
  // equal depth: the smaller object, wherever it comes in the list
  assert.equal(hit([obj('big', 100, 100, 30, 3), obj('small', 110, 100, 30, 1)]), 'small');
  assert.equal(hit([obj('small', 110, 100, 30, 1), obj('big', 100, 100, 30, 3)]), 'small');
});

test('a tap on the centre of an object opens it, not a nearer one that only the finger area reaches', () => {
  // the near hub lies 20 px away: inside the phone finger area, outside its own drawn disc of 12 px
  const far = obj('far', 100, 100, 40), near = obj('near', 120, 100, 20);
  assert.equal(hit([far, near]), 'far'); assert.equal(hit([near, far]), 'far');
  // a tap that no drawn disc holds still opens the nearest one in reach
  assert.equal(hit([far, near], 112, 100), 'near');
  assert.equal(hit([far, near], 100, 125), 'far');
});

test('a tap near the edge of a bot picture opens the bot even with a closer worker in finger reach', () => {
  // The projected disc has a radius of 6 px, but the picture spans 11 px from the centre.
  const bot = {...obj('bot', 100, 100, 40, .5), drawn: {x: 100, y: 100, r: 11}}, worker = obj('worker', 118, 100, 39, .5);
  for (const dx of [0, 3, 6, 10]) assert.equal(hit([bot, worker], 100 + dx), 'bot', `${dx} px from the middle`);
  assert.equal(hit([bot, worker], 118), 'worker');
});

test('separate bot pictures answer at their own centres even when the projected discs overlap', () => {
  const far = {...obj('far', 100, 100, 40, 2.5), drawn: {x: 100, y: 100, r: 11}};
  const near = {...obj('near', 124, 100, 36, 2.5), drawn: {x: 124, y: 100, r: 11}};
  assert.equal(hit([far, near], 100), 'far');
  assert.equal(hit([far, near], 110), 'far');
  assert.equal(hit([far, near], 124), 'near');
  assert.equal(hit([far, near], 112), 'near', 'only the finger area reaches both pictures');
  assert.equal(hit([far, {...near, drawn: null}], 100), 'near', 'without a picture the projected disc still counts');
});

test('the tap does not depend on the order of the list', () => {
  // three objects in a chain: each next one is 0.7 percent deeper and smaller. The nearest and the one within one percent of it compete, the smaller wins, and the farthest never does.
  const chain = [obj('a', 100, 100, 100, 3), obj('b', 100, 100, 100.7, 2), obj('c', 100, 100, 101.4, 1)];
  for (const order of [chain, chain.slice().reverse(), [chain[1], chain[0], chain[2]], [chain[2], chain[0], chain[1]]]) assert.equal(hit(order), 'b');
});

test('an object outside its tap area, behind the camera or hidden is never picked', () => {
  assert.equal(hit([obj('away', 300, 100, 10)]), undefined);
  assert.equal(hit([{...obj('hidden', 100, 100, 10), vis: 0}, obj('shown', 100, 100, 50)]), 'shown');
  assert.equal(pickAt([obj('behind', 100, 100, -1)], () => null, 100, 100, true), null);
});
