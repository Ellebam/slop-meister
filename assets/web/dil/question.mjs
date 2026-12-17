import {DilParser, LexicalState} from './parser.mjs';

// Undo and navigation remount the isolated frame. Restore the draft in a
// temporary copy of the named opening tags, without evaluating any expression.
function resume(text, q, draft) {
  const values = new Map();
  const {type} = q.input;
  if (type === 'range') {
    if (draft.lo != null) values.set('low', draft.lo);
    if (draft.hi != null) values.set('high', draft.hi);
  } else if (type === 'multiple') {
    for (const i of draft.many) values.set('choice' + (i+1), true);
  } else if (type === 'number') {
    if (draft.num != null) values.set('answer', draft.num);
  } else if (q.options.length) {
    if (draft.one != null) values.set('answer', String(draft.one + 1));
  } else if (draft.text) values.set('answer', draft.text);
  if (!values.size) return text;
  const {nodes} = new DilParser().append(text, true);
  for (const {kind, name, attributes, offset} of nodes.reverse()) {
    if (kind !== 'element' || !attributes.name) continue;
    const literal = attr => attr.expression == null ? attr.literal : JSON.parse(attr.expression);
    const key = literal(attributes.name);
    if (!values.has(key)) continue;
    const state = new LexicalState();
    let end = offset + name.length + 1;
    while (end < text.length && !(state.neutral && !state.depth && (text[end] === '>' || text[end] === '/'))) {
      end += state.consume(text[end], text[end+1]);
    }
    if (end === text.length) throw Error('Incomplete control');
    const saved = Object.fromEntries(Object.entries(attributes).map(([k,a]) => [k,literal(a)]));
    saved[type === 'multiple' ? 'checked' : 'value'] = values.get(key);
    const fields = Object.entries(saved).map(([k,v]) => k+'={'+JSON.stringify(v)+'}');
    text = text.slice(0,offset) + '<' + name + ' ' + fields.join(' ') + text.slice(end);
  }
  return text;
}

// Only draft fields cross into the page. A separate trusted action submits them.
function edit(q, draft, {name,value}) {
  const {type,min,max} = q.input;
  if (type === 'number' || type === 'range') {
    if (!Number.isInteger(value) || value < min || value > max) return;
    if (type === 'number' && name === 'answer') return {num:value};
    if (type === 'range' && (name === 'low' || name === 'high')) return name === 'low' ? {lo:value} : {hi:value};
  } else if (type === 'single' && name === 'answer' && typeof value === 'string') {
    if (!q.options.length) return {text:value.length <= 4000 ? value : ''};
    if (/^[1-6]$/.test(value) && Number(value) <= q.options.length) return {one:Number(value)-1};
  } else if (type === 'multiple' && /^choice[1-6]$/.test(name) && typeof value === 'boolean') {
    const index = Number(name.at(-1))-1;
    if (index >= q.options.length) return;
    const many = new Set(draft.many);
    if (value) many.add(index); else many.delete(index);
    return {many:[...many].sort()};
  }
}

export async function mount(node, q, image, draft, change, error) {
  const attachments = {};
  for (const {position, type, bytes} of q.images) {
    if (!node.isConnected) return;
    if (!Number.isInteger(position) || position < 1 || position > 4 || !(bytes > 0 && bytes <= 1048576)) throw Error('Invalid attachment');
    const reply = await image(position);
    if (reply.number !== q.number || reply.position !== position || reply.type !== type ||
        !['image/png','image/jpeg'].includes(type) || typeof reply.data !== 'string' ||
        reply.data.length > 1398104 || atob(reply.data).length !== bytes) throw Error('Image unavailable');
    attachments[position] = 'data:' + type + ';base64,' + reply.data;
  }
  if (!node.isConnected) return;
  const text = resume(q.context.slice('#!opendil/v1\n'.length),q,draft);
  const appearance = matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
  const frame = document.createElement('iframe');
  frame.title = 'DIL message';
  frame.sandbox = 'allow-scripts';
  frame.referrerPolicy = 'no-referrer';
  frame.src = '/dil/frame.html';
  Object.assign(frame.style,{width:'100%',border:'0',display:'block',colorScheme:appearance});
  let port;
  function dispose() {
    clearTimeout(timer);
    window.removeEventListener('message', ready);
    port?.close();
    frame.remove();
  }
  function ready(event) {
    if (event.source !== frame.contentWindow || event.origin !== 'null' ||
        event.data !== 'dil-ready' || event.ports.length !== 1) return;
    window.removeEventListener('message', ready);
    port = event.ports[0];
    port.onmessage = ({data}) => {
      if (!node.isConnected || !data || typeof data !== 'object') return;
      if (data.error) return error();
      if (Number.isInteger(data.height) && data.height > 0) {
        clearTimeout(timer);
        frame.height = String(Math.min(data.height, 4000));
      } else if (data.detail && typeof data.detail.name === 'string') {
        const update = edit(q, draft, data.detail);
        if (update) change(Object.assign(draft, update));
      }
    };
    port.postMessage({text,attachments,appearance});
  }
  const timer = setTimeout(() => { dispose(); error(); },20000);
  window.addEventListener('message',ready);
  node.replaceChildren(frame);
  return dispose;
}
