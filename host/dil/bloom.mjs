// Read the agent's question JSON from stdin. Never include a board URL, token or submission code.
import {gunzipSync} from 'node:zlib';
import {readFileSync} from 'node:fs';

const marker = '#!opendil/v1\n';
let data = '';
process.stdin.setEncoding('utf8');
for await (const chunk of process.stdin) {
  data += chunk;
  if (data.length > 5700000) throw Error('Question too large');
}
const {context,images=[]} = JSON.parse(data);
if (typeof context !== 'string' || !context.startsWith(marker) || context.length > 8000 ||
    !Array.isArray(images) || images.length > 4) throw Error('Expected a marked board question');
const attachments = {};
for (const [i,image] of images.entries()) {
  if (typeof image !== 'string' || image.length > 1398104) throw Error('Invalid attachment');
  const bytes = Buffer.from(image,'base64');
  const type = bytes.toString('hex',0,8) === '89504e470d0a1a0a' ? 'png' :
    bytes.toString('hex',0,3) === 'ffd8ff' ? 'jpeg' : null;
  if (!type || bytes.length > 1048576 || bytes.toString('base64') !== image) throw Error('Expected a PNG or JPEG');
  attachments[i+1] = 'data:image/'+type+';base64,'+image;
}
const document = JSON.stringify({text:context.slice(marker.length),attachments}).replaceAll('<','\\u003c');
const frame = readFileSync(new URL('../../assets/web/dil/frame.html',import.meta.url),'utf8');
const css = frame.split('<style>')[1].split('</style>')[0];
const script = gunzipSync(readFileSync(new URL('./bloom.js.gz',import.meta.url))).toString();
if (/<\/script/i.test(script)) throw Error('Unsafe bundle');
process.stdout.write(`<!doctype html><html lang="en"><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:; font-src data:; base-uri 'none'; form-action 'none'">
<title>Hologram</title><style>${css}
main{max-width:48rem;margin:auto;padding:1rem}</style>
<main></main><script id="document" type="application/json">${document}</script>
<script>${script}
OpenDIL.render(document.querySelector('main'), JSON.parse(document.getElementById('document').textContent));
</script></html>`);
