// The data routes of the decision board, called by the page itself. Slopmeister's docs/board-data.md owns the contract.
// Every request is a simple one: a plain GET, or a form POST without a custom header. So the browser sends no preflight.
// The board knows the operator by the tailnet connection, so no credentials go along. A refused address reads as a network error.

const str = value => typeof value === 'string' ? value : '';
const cells = value => Array.isArray(value) && value.every(cell => typeof cell === 'string' || typeof cell === 'number') ? value.map(String) : null;
// The names that the decision board's actions.py gives each action and its text.
const NAMES = {commit: 'commit', push: 'push', merge: 'merge', 'pr-update': 'pull request update', 'pr-comment': 'pull request comment', review: 'one more review'};
const TEXTS = {commit: 'Commit message', 'pr-update': 'New body', 'pr-comment': 'Comment'};
// The board stores only complete PNG and JPEG files. A screenshot of another type, or data that is no base64, never becomes an image source.
const SHOT_TYPES = ['image/png', 'image/jpeg'], BASE64 = /^[A-Za-z0-9+/]+={0,2}$/;
const shots = value => Array.isArray(value) ? value.filter(i => Number.isInteger(i?.position) && i.position > 0 && SHOT_TYPES.includes(i.type)).map(i => i.position) : [];

function action(value) {
  if (typeof value?.kind !== 'string' || typeof value.command !== 'string' || !value.target || typeof value.target !== 'object') return null;
  const target = Object.entries(value.target).filter(([, part]) => typeof part === 'string' || typeof part === 'number').map(([name, part]) => [name, String(part)]);
  return {kind: value.kind, name: NAMES[value.kind] ?? value.kind, label: TEXTS[value.kind] ?? 'Text', text: str(value.text), command: value.command, target};
}

// The board is another service, so the page takes only what it can show and send back. A question that it cannot answer gets the kind `none`: it shows, and it sends nothing.
// `kind` is the control: a stored action list decides it first, then the input type. One choice without options is a written answer.
function model(q) {
  if (!Number.isInteger(q?.number) || typeof q.token !== 'string' || typeof q.title !== 'string') return null;
  const opts = cells(q.options) ?? [], type = q.input?.type, slider = (type === 'number' || type === 'range') && Number.isInteger(q.input.min) && Number.isInteger(q.input.max) && q.input.min < q.input.max;
  const acts = Array.isArray(q.actions) ? q.actions.map(action) : null, head = cells(q.table?.headers);
  const kind = acts ? (acts.length && acts.every(Boolean) ? 'action' : 'none') : type === 'single' ? (opts.length ? 'one' : 'text') : type === 'multiple' && opts.length ? 'many' : type === 'rank' && opts.length ? 'rank' : slider ? type : 'none';
  const dil = !acts && !['none','rank'].includes(kind) && str(q.context).startsWith('#!opendil/v1\n');
  return {...(dil ? {document:{number:q.number,context:q.context,input:q.input,options:opts,images:q.images ?? []}} : {}), n: q.number, token: q.token, title: q.title, ctx: str(q.context), rec: str(q.recommendation), opts, kind, min: slider ? q.input.min : 0, max: slider ? q.input.max : 0,
    // the header row first
    table: head?.length && Array.isArray(q.table.rows) && q.table.rows.every(cells) ? [head, ...q.table.rows.map(cells)] : null,
    shots: shots(q.images), acts: kind === 'action' ? acts : null, all: kind === 'action' && acts.length > 1 && q.approve_all === true,
    run: str(q.run), env: str(q.environment), plot: str(q.plot), posted: Number.isFinite(q.posted) ? q.posted : 0};
}

export function boardApi(origin) {
  // `fields` are the [name, value] pairs of the board form. Gives {outcome} when the board took the request, else {error} with its reason.
  // keepalive lets an answer leave also while the page closes.
  async function post(route, question, fields) {
    const reply = await fetch(`${origin}/api/${route}/${question.n}`, {method: 'POST', body: new URLSearchParams([['token', question.token], ...fields]), keepalive: true});
    const value = await reply.json().catch(() => null), outcome = reply.ok ? str(value?.outcome) : '';
    return outcome ? {outcome} : {error: str(value?.error) || 'The board gave no reason'};
  }
  return {
    // The open questions and the device the board sees. Throws when the board is out of reach or sends something else.
    async questions() {
      const reply = await fetch(origin + '/api/questions', {cache: 'no-store'});
      if (!reply.ok) throw new Error('The board refused the read');
      const value = await reply.json();
      if (!Array.isArray(value?.questions)) throw new Error('The board sent no question list');
      return {device: ['mac', 'phone'].includes(value.device) ? value.device : 'none', questions: value.questions.map(model).filter(Boolean)};
    },
    // One screenshot of an open question as a data address. Throws when the board refuses it or sends no PNG or JPEG.
    async image(number, position, raw = false) {
      const reply = await fetch(`${origin}/api/image/${number}/${position}`, {cache: 'no-store'});
      const value = reply.ok ? await reply.json() : null;
      if (!SHOT_TYPES.includes(value?.type) || typeof value.data !== 'string' || !BASE64.test(value.data)) throw new Error('The board sent no screenshot');
      if (raw) return value;
      return `data:${value.type};base64,${value.data}`;
    },
    answer: (question, fields) => post('answer', question, fields),
    remove: question => post('remove', question, []),
  };
}
