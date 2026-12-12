'use strict';
// The helper waits in real seconds. Timers and the clock run at the same higher speed, so a test
// keeps every wait in the same order without spending those seconds.
const SPEED = Number(process.env.SLOPMEISTER_TEST_CLOCK_SPEED || 50);
const later = setTimeout;
const now = Date.now;
const start = now();
globalThis.setTimeout = (callback, milliseconds = 0, ...rest) => later(callback, milliseconds / SPEED, ...rest);
Date.now = () => start + (now() - start) * SPEED;
