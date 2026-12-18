'use strict';
const own = new Set([process.env.BROWSER_OWN_TAB]);
let ready;

async function identity(page) {
  const session = await page.context().newCDPSession(page);
  const {targetInfo} = await session.send('Target.getTargetInfo');
  // Chrome leaves a detach unanswered while the page shows an alert.
  session.detach().catch(() => {});
  return targetInfo.targetId;
}

// Chrome names a popup's opener when it creates the popup. The page tool learns of the popup only
// after its first response, and its opener can be gone by then.
async function watch(context) {
  const chrome = await context.browser().newBrowserCDPSession();
  chrome.on('Target.targetCreated', ({targetInfo: {targetId, openerId}}) => {
    if (own.has(openerId)) own.add(targetId);
  });
  await chrome.send('Target.setDiscoverTargets', {discover: true});
  return chrome;
}

async function settle(context) {
  const {emit} = context;
  const watched = watch(context);
  const mine = async page => {
    await watched;
    return own.has(await identity(page).catch(() => null));
  };
  const announce = async page => {
    if (await mine(page) && !page.isClosed()) emit.call(context, 'page', page);
  };
  // A later foreign tab is never announced to this page tool.
  context.emit = (event, ...values) => event === 'page'
    ? void announce(values[0]) : emit.call(context, event, ...values);
  // With no tab left the page tool would open one that no session owns.
  context.newPage = async () => { throw new Error('this session has no tab'); };
  const chrome = await watched;
  await Promise.all(context.pages().map(async page => {
    if (await mine(page)) {
      // Without the own tab no command reaches its popups, so they end with it.
      page.on('close', () => own.forEach(targetId =>
        chrome.send('Target.closeTarget', {targetId}).catch(() => {})));
      return;
    }
    // A foreign tab that is already open is reported closed, to this page tool only. Its dialog
    // listener stays, because the driver dismisses an alert that nobody listens to.
    page.removeAllListeners('download');
    page.emit('close', page);
  }));
}

// The page tool runs this for every tab it holds and uses no tab before its run ends. All tabs wait
// for the same pass, because the next tab becomes current when a foreign one goes.
exports.default = ({page}) => ready ??= settle(page.context());
