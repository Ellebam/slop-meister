// Run after npm ci and npm run build:package in the pinned OpenDIL checkout.
import {createHash} from 'node:crypto';
import {mkdirSync, readFileSync, writeFileSync} from 'node:fs';
import {createRequire} from 'node:module';
import {gzipSync} from 'node:zlib';
import {resolve} from 'node:path';

const upstream = resolve(process.argv.slice(2).find(arg=>arg!=='--check') ?? '.slopmeister-repos/opendil');
const require = createRequire(resolve(upstream, 'package.json'));
const {build} = require('esbuild');
const pkg = 'packages/opendil/';
const read = file => readFileSync(resolve(upstream, file));
const version = JSON.parse(read(pkg+'package.json')).version;
const browser = 'assets/web/dil/', rust = 'crates/slop-serve/src/board/opendil/';
const digest = data => createHash('sha256').update(data).digest('hex');
const hashes = {};
function save(name, bytes) {
  hashes[name] = digest(bytes);
  if (process.argv.includes('--check')) {
    if (digest(readFileSync(name)) !== hashes[name]) throw Error('Stale '+name);
  } else writeFileSync(name, bytes);
}
for (const dir of [browser,rust]) mkdirSync(dir, {recursive:true});
save(rust+'mod.rs', read('rust/src/lib.rs'));
save(rust+'contracts.json', read('rust/src/contracts.json'));
save(rust+'LICENSE', read('LICENSE'));
// Only the parser needed to restore drafts runs in the trusted page.
const {outputFiles} = await build({
  absWorkingDir:upstream, write:false, bundle:true, minify:true, format:'esm',
  stdin:{resolveDir:upstream,contents:`
    export {DilParser} from './packages/opendil/src/dil/parser/dil-parser';
    export {LexicalState} from './packages/opendil/src/dil/parser/lexical';
  `},
});
save(browser+'parser.mjs',outputFiles[0].contents);

// This code runs only inside the opaque board frame. The parent keeps the form and token.
function startFrame() {
  if (self.origin !== 'null' || self === parent) return;
  const {port1,port2} = new MessageChannel();
  const script = document.createElement('script');
  script.src = './renderer.js';
  script.onload = () => {
    const node = document.querySelector('main');
    port1.onmessage = ({data}) => {
      port1.onmessage = null;
      new ResizeObserver(() => port1.postMessage({height:node.offsetHeight})).observe(node);
      OpenDIL.render(node, data, {
        onControlChange: detail => port1.postMessage({detail}),
        onError: () => port1.postMessage({error:true}),
      });
    };
    parent.postMessage('dil-ready','*',[port2]);
  };
  document.head.append(script);
}
const boot = '('+startFrame.toString()+')()';
const hash = createHash('sha256').update(boot).digest('base64');
const css = read(pkg+'dist/runtime/frame.html').toString().split('<style>')[1].split('</style>')[0];
save(browser+'frame.html',`<!doctype html><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'sha256-${hash}' 'strict-dynamic'; style-src 'unsafe-inline'; img-src data:; font-src data:; base-uri 'none'; form-action 'none'">
<meta name="referrer" content="no-referrer">
<style>${css}</style><body style="margin:0"><main></main><script>${boot}</script></body>`);
save('host/dil/NOTICE', [read(pkg+'THIRD_PARTY_NOTICES.md'), ...['react','react-dom','scheduler'].map(name=>read('node_modules/'+name+'/LICENSE'))].join('\n'));
// Serve the same bytes to the board sandbox and inline them in the offline Holodeck page.
const bloom = await build({
  absWorkingDir:upstream, write:false, bundle:true, minify:true, format:'iife', globalName:'OpenDIL',
  define:{'process.env.NODE_ENV':'"production"'},
  stdin:{resolveDir:upstream,contents:`
    import {createElement} from 'react';
    import {createRoot} from 'react-dom/client';
    import {DilRenderer} from '@snackbit/opendil';
    export function render(node, {text,attachments,appearance}, events) {
      createRoot(node).render(createElement(DilRenderer,{mode:'host',text,attachments,appearance,showStatus:false,...events}));
    }
  `},
});
save('host/dil/bloom.js.gz',gzipSync(bloom.outputFiles[0].contents,{level:9}));
save('host/dil/hashes.json', JSON.stringify({version,lock:digest(read('package-lock.json')),hashes},null,2)+'\n');
