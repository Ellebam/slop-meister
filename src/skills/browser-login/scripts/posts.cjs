'use strict';

const POST_SETTLE = 1000;
const POST_LIMIT = 16;
const ACTION_PATH = /^\/[A-Za-z0-9._~/%-]{0,255}$/;
const NETWORK_ERRORS = new Set([
  'net::ERR_ABORTED', 'net::ERR_CONNECTION_REFUSED', 'net::ERR_CONNECTION_RESET',
  'net::ERR_EMPTY_RESPONSE', 'net::ERR_INTERNET_DISCONNECTED', 'net::ERR_NAME_NOT_RESOLVED',
  'net::ERR_TIMED_OUT', 'net::ERR_CONNECTION_TIMED_OUT',
]);

// Recheck the page's result outside the page realm before retaining any of it.
function safeActionPath(action, steps) {
  if (!ACTION_PATH.test(action)) return '';
  try {
    const decoded = decodeURIComponent(action);
    // An encoded percent can hide another layer of escapes.
    if (!ACTION_PATH.test(decoded) || decoded.includes('%')) return '';
    return steps.some(step => step.fields.some(({value}) =>
      value && (action.includes(value) || decoded.includes(value)))) ? '' : action;
  } catch { return ''; }
}

function observePosts(page) {
  const records = [];
  const tracked = new WeakMap();
  let active;
  const start = request => {
    if (!active || records.length >= POST_LIMIT || request.method() !== 'POST') return;
    try {
      const url = new URL(request.url());
      if (url.origin !== active.origin || request.frame() !== active.frame) return;
      const previous = request.redirectedFrom();
      if (previous && tracked.get(previous)?.attempt !== active) return;
      const entry = {attempt: active, path: url.pathname === active.path ? active.path : ''};
      tracked.set(request, entry);
      records.push(entry);
    } catch { /* Requests without a frame or valid URL cannot belong to this submit. */ }
  };
  const record = (request, read) => {
    const entry = tracked.get(request);
    if (entry && !entry.outcome) entry.outcome = read();
  };
  const response = reply => record(reply.request(), () => ({status: reply.status()}));
  const failed = request => record(request, () => {
    const error = request.failure()?.errorText;
    return {error: NETWORK_ERRORS.has(error) ? error : 'NETWORK_ERROR'};
  });
  const listeners = [['request', start], ['response', response], ['requestfailed', failed]];
  for (const [event, listener] of listeners) page.on(event, listener);
  return {
    arm(frame, origin, path) { active = {frame, origin, path, first: records.length}; },
    pause(keep) {
      if (active && !keep) records.splice(active.first);
      active = undefined;
    },
    async report(result) {
      if (records.some(entry => !entry.outcome))
        await new Promise(resolve => setTimeout(resolve, POST_SETTLE));
      const posts = records.filter(entry => entry.outcome).map(({path, outcome}) =>
        path ? {...outcome, path} : outcome);
      return posts.length || result.result === 'BROWSER_LOGIN_SUBMITTED' ? {...result, posts} : result;
    },
    stop() { for (const [event, listener] of listeners) page.off(event, listener); },
  };
}

module.exports = {observePosts, safeActionPath};
