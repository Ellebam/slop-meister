'use strict';
// The keeper holds every tab of the profile, and the page tool saves each download of a tab it
// holds. Only the job that owns the tab may save it, so the keeper stops listening.
// An error here would end the browser of every job. A copy that is left goes with the sweep, and a
// real download in the tests shows it.
const quiet = page => { try { page.removeAllListeners('download'); } catch {} };
let ready;

// The page tool runs this for every tab it holds, after some of its own calls to that tab. It
// starts to listen in its own handler of the page event, which runs before this one, so no download
// of a later tab comes in between.
exports.default = ({page}) => {
  if (ready) return;
  ready = true;
  try {
    const context = page.context();
    context.pages().forEach(quiet);
    context.on('page', quiet);
  } catch {}
};
