// Ikarus page, part 1: a small WebGL 2 renderer and the camera. No library.
import {createParticlePass} from './cloud.mjs';

export const TAU = Math.PI * 2;
export const {sin, cos, abs, min, max, sqrt, floor, exp, PI, hypot} = Math;
export const clamp = (v, a, b) => v < a ? a : v > b ? b : v;
export const lerp = (a, b, t) => a + (b - a) * t;
export const sstep = t => { t = clamp(t, 0, 1); return t * t * (3 - 2 * t); };
export const easeIO = t => t < .5 ? 2 * t * t : 1 - 2 * (1 - t) * (1 - t);
export function mulberry(a) { return () => { a |= 0; a = a + 0x6D2B79F5 | 0; let t = Math.imul(a ^ a >>> 15, 1 | a); t = t + Math.imul(t ^ t >>> 7, 61 | t) ^ t; return ((t ^ t >>> 14) >>> 0) / 4294967296; }; }
export const hex = h => [1, 3, 5].map(i => parseInt(h.slice(i, i + 2), 16) / 255);
export const mix3 = (a, b, t) => [lerp(a[0], b[0], t), lerp(a[1], b[1], t), lerp(a[2], b[2], t)];

export const dist3 = (ax, ay, az, bx, by, bz) => { const dx = ax - bx, dy = ay - by, dz = az - bz; return Math.sqrt(dx * dx + dy * dy + dz * dz); };

export function segDist(a0, a1, p) {
  const vx = a1[0] - a0[0], vy = a1[1] - a0[1], vz = a1[2] - a0[2], v2 = vx * vx + vy * vy + vz * vz;
  const u = v2 > 1e-9 ? clamp(((p[0] - a0[0]) * vx + (p[1] - a0[1]) * vy + (p[2] - a0[2]) * vz) / v2, 0, 1) : 0;
  return dist3(a0[0] + vx * u, a0[1] + vy * u, a0[2] + vz * u, p[0], p[1], p[2]);
}

export function perpDirs(p0, p1) {
  const dx = p1[0] - p0[0], dy = p1[1] - p0[1], dz = p1[2] - p0[2], l = Math.sqrt(dx * dx + dy * dy + dz * dz) || 1;
  const hx = dx / l, hy = dy / l, hz = dz / l, hl = Math.hypot(hx, hz);
  const ux = hl > .2 ? -hz / hl : 1, uz = hl > .2 ? hx / hl : 0;
  const vx = -hy * uz, vy = hl > .2 ? hl : 0, vz = hy * ux, vl = Math.sqrt(vx * vx + vy * vy + vz * vz) || 1;
  const wx = vx / vl, wy = vy / vl, wz = vz / vl, s = Math.SQRT1_2;
  const side = (p0[0] + p1[0]) * ux + (p0[2] + p1[2]) * uz >= 0 ? 1 : -1, sx = ux * side, sz = uz * side;
  return [
    [sx, 0, sz], [-sx, 0, -sz], [wx, wy, wz], [-wx, -wy, -wz],
    [(sx + wx) * s, wy * s, (sz + wz) * s], [(-sx + wx) * s, wy * s, (-sz + wz) * s],
    [(sx - wx) * s, -wy * s, (sz - wz) * s], [(-sx - wx) * s, -wy * s, (-sz - wz) * s],
  ];
}

export function createRenderer(canvas) {
  const gl = canvas.getContext('webgl2', {antialias: false, alpha: false, depth: false, stencil: false, powerPreference: 'high-performance'});
  if (!gl) return null;
  gl.getExtension('EXT_color_buffer_float'); gl.getExtension('EXT_color_buffer_half_float'); gl.getExtension('OES_texture_float_linear');
  const H = '#version 300 es\nprecision highp float;\n', pending = [];
  // Queue all shader compiles and program links before querying status so the driver compiles them in parallel.
  const prog = (vs, fs) => {
    const sV = gl.createShader(gl.VERTEX_SHADER), sF = gl.createShader(gl.FRAGMENT_SHADER), p = gl.createProgram();
    gl.shaderSource(sV, H + vs); gl.compileShader(sV);
    gl.shaderSource(sF, H + fs); gl.compileShader(sF);
    gl.attachShader(p, sV); gl.attachShader(p, sF); gl.linkProgram(p);
    const out = {p, u: {}, sV, sF}; pending.push(out); return out;
  };

  const pSprite = prog(`
layout(location=0) in vec2 q; layout(location=1) in vec4 ps; layout(location=2) in vec4 col; layout(location=3) in float shp;
uniform mat4 vp; uniform vec2 F; uniform vec2 res; out vec2 uv; out vec4 c; flat out float sh;
void main(){ vec4 p=vp*vec4(ps.xyz,1.); if(p.w<.05){gl_Position=vec4(2.,2.,2.,1.);return;} float a=col.a; float rn;
 if(ps.w<0.) rn=-ps.w*2./res.y; else { rn=ps.w*F.y/p.w; float mn=1.7/res.y; if(rn<mn){a*=max(rn/mn,.2); rn=mn;} }
 vec2 off=q*rn; off.x*=res.y/res.x; gl_Position=vec4(p.xy+off*p.w,0.,p.w); uv=q; c=vec4(col.rgb,a); sh=shp; }`, `
in vec2 uv; in vec4 c; flat in float sh; out vec4 o;
void main(){ float d=length(uv); float a;
 if(sh<.5){ a=(exp(-d*d*5.)*.85+exp(-d*d*70.)*.9)*smoothstep(1.,.75,d); }
 else if(sh<1.5){ a=smoothstep(.56,.44,d)+exp(-d*d*4.)*.28*smoothstep(1.,.75,d); }
 else if(sh<2.5){ vec2 p=abs(uv); a=(exp(-p.x*26.)*exp(-p.y*3.2)+exp(-p.y*26.)*exp(-p.x*3.2)+exp(-d*d*36.))*smoothstep(1.,.6,d); }
 else if(sh<3.5){ float k=(d-.84)*13.; a=exp(-k*k); }
 else { float m=abs(uv.x)+abs(uv.y); a=smoothstep(.74,.68,m)*(.35+.65*smoothstep(.5,.62,m)); }
 a*=c.a; o=vec4(c.rgb*a,min(a*1.8,1.)); }`);

  const pSeg = prog(`
layout(location=0) in vec2 q; layout(location=1) in vec3 A; layout(location=2) in vec3 B; layout(location=3) in float wd; layout(location=4) in vec4 col; layout(location=5) in float a1;
uniform mat4 vp; uniform vec2 F; uniform vec2 res; out vec2 uv; out vec4 c;
void main(){ vec4 pa=vp*vec4(A,1.), pb=vp*vec4(B,1.); float n=.05;
 if(pa.w<n&&pb.w<n){gl_Position=vec4(2.,2.,2.,1.);return;}
 if(pa.w<n)pa=mix(pa,pb,(n-pa.w)/(pb.w-pa.w)); else if(pb.w<n)pb=mix(pb,pa,(n-pb.w)/(pa.w-pb.w));
 float asp=res.x/res.y; vec2 d=(pb.xy/pb.w-pa.xy/pa.w)*vec2(asp,1.); float L=length(d); vec2 dir=L>1e-6?d/L:vec2(1.,0.); vec2 nr=vec2(-dir.y,dir.x);
 float t=q.x*.5+.5; vec4 p=mix(pa,pb,t); float al=mix(col.a,a1,t);
 float rn=wd<0.?-wd*2./res.y:wd*F.y/p.w; float mn=1.5/res.y; if(rn<mn){al*=max(rn/mn,.3); rn=mn;}
 vec2 off=nr*rn*q.y; off.x/=asp; gl_Position=vec4(p.xy+off*p.w,0.,p.w); uv=vec2(t,q.y); c=vec4(col.rgb,al); }`, `
in vec2 uv; in vec4 c; out vec4 o;
void main(){ float y=uv.y*uv.y; float a=exp(-y*5.)*.75+exp(-y*50.)*.7; o=vec4(c.rgb*c.a*a*smoothstep(1.,.7,abs(uv.y)),1.); }`);

  // Flat triangles, and the tail of a flying light as one joined band without gaps in a bend. `side` is 0 for flat and runs from 1 to 3 across a band.
  const pTri = prog(`
layout(location=0) in vec3 P; layout(location=1) in vec4 col; layout(location=2) in float side; uniform mat4 vp; out vec4 c; out float s;
void main(){ gl_Position=vp*vec4(P,1.); gl_Position.z=0.; c=col; s=side; }`, `
in vec4 c; in float s; out vec4 o;
void main(){ if(s<.5){ o=vec4(c.rgb*c.a,1.); return; }
 float y=s-2., q=y*y, a=min(c.a*(exp(-q*5.)*.75+exp(-q*50.)*.7)*smoothstep(1.,.7,abs(y)),1.); o=vec4(c.rgb*a,smoothstep(0.,.15,a)); }`);

  const FS_VS = `out vec2 uv; void main(){ vec2 p=vec2(float((gl_VertexID<<1)&2),float(gl_VertexID&2)); uv=p; gl_Position=vec4(p*2.-1.,0.,1.); }`;
  const pDown = prog(FS_VS, `
uniform sampler2D T; uniform vec2 px; uniform float thr; in vec2 uv; out vec4 o;
void main(){ vec3 c=texture(T,uv).rgb*.5+(texture(T,uv+px*vec2(-1.,-1.)).rgb+texture(T,uv+px*vec2(1.,-1.)).rgb+texture(T,uv+px*vec2(-1.,1.)).rgb+texture(T,uv+px).rgb)*.125;
 if(thr>0.){ float l=max(c.r,max(c.g,c.b)); c*=max(l-thr,0.)/max(l,1e-4); } o=vec4(min(c,vec3(40.)),1.); }`);
  const pUp = prog(FS_VS, `
uniform sampler2D T; uniform vec2 px; in vec2 uv; out vec4 o;
void main(){ vec3 c=texture(T,uv).rgb*4.;
 c+=(texture(T,uv+px*vec2(1.,0.)).rgb+texture(T,uv+px*vec2(-1.,0.)).rgb+texture(T,uv+px*vec2(0.,1.)).rgb+texture(T,uv+px*vec2(0.,-1.)).rgb)*2.;
 c+=texture(T,uv+px).rgb+texture(T,uv-px).rgb+texture(T,uv+px*vec2(1.,-1.)).rgb+texture(T,uv+px*vec2(-1.,1.)).rgb; o=vec4(c/16.,1.); }`);
  const pComp = prog(FS_VS, `
uniform sampler2D S; uniform sampler2D Bm; uniform vec3 bg0; uniform vec3 bg1; uniform float bi; uniform float ex; uniform float tm; uniform float asp; uniform float gr; in vec2 uv; out vec4 o;
float h(vec2 p){ return fract(sin(dot(p,vec2(12.9898,78.233)))*43758.5453); }
void main(){ vec2 d=(uv-.5)*vec2(min(asp,1.6),1.); float r=length(d);
 vec3 c=texture(S,uv).rgb+bi*texture(Bm,uv).rgb; c=1.-exp(-c*ex);
 vec3 bg=mix(bg0,bg1,smoothstep(0.,.95,r)); c=bg+c*(1.-bg);
 c*=1.-.42*smoothstep(.4,1.15,r); c+=(h(uv*vec2(1733.,977.)+tm)-.5)*gr; o=vec4(c,1.); }`);

  const quad = gl.createBuffer(); gl.bindBuffer(gl.ARRAY_BUFFER, quad); gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW);
  const particles = createParticlePass(gl, quad, prog);
  const par = gl.getExtension('KHR_parallel_shader_compile');

  const MAXS = 16000, MAXL = 16000, MAXT = 12000, MAXF = 2000, MAXB = 12000;
  const sp = new Float32Array(MAXS * 9), sg = new Float32Array(MAXL * 12), tr = new Float32Array(MAXT * 7), fr = new Float32Array(MAXF * 9), bd = new Float32Array(MAXB * 7);
  let ns = 0, nl = 0, nt = 0, nf = 0, nb = 0, runs = [], linked = false, linkPolls = 0;
  const mkVao = (bytes, stride, attrs, inst) => { const v = gl.createVertexArray(); gl.bindVertexArray(v);
    if (inst) { gl.bindBuffer(gl.ARRAY_BUFFER, quad); gl.enableVertexAttribArray(0); gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0); }
    const b = gl.createBuffer(); gl.bindBuffer(gl.ARRAY_BUFFER, b); gl.bufferData(gl.ARRAY_BUFFER, bytes, gl.DYNAMIC_DRAW);
    for (const [loc, size, off] of attrs) { gl.enableVertexAttribArray(loc); gl.vertexAttribPointer(loc, size, gl.FLOAT, false, stride, off); if (inst) gl.vertexAttribDivisor(loc, 1); }
    gl.bindVertexArray(null); return {v, b}; };
  const vS = mkVao(sp.byteLength, 36, [[1, 4, 0], [2, 4, 16], [3, 1, 32]], true);
  const SPRITE = [[1, 4, 0], [2, 4, 16], [3, 1, 32]], vLight = mkVao(fr.byteLength, 36, SPRITE, true), vBand = mkVao(bd.byteLength, 28, [[0, 3, 0], [1, 4, 12], [2, 1, 8]], false), page = new Float32Array([1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, -1, 1, 0, 1]);
  const vL = mkVao(sg.byteLength, 48, [[1, 3, 0], [2, 3, 12], [3, 1, 24], [4, 4, 28], [5, 1, 44]], true);
  const vT = mkVao(tr.byteLength, 28, [[0, 3, 0], [1, 4, 12]], false);
  const vF = gl.createVertexArray();

  const finalize = () => {
    if (linked) return true;
    for (const item of pending) {
      if (!gl.getProgramParameter(item.p, gl.LINK_STATUS)) {
        const log = gl.getProgramInfoLog(item.p) || gl.getShaderInfoLog(item.sV) || gl.getShaderInfoLog(item.sF);
        throw Error(log || 'WebGL program link failed');
      }
      gl.deleteShader(item.sV); gl.deleteShader(item.sF);
      for (let i = 0, n = gl.getProgramParameter(item.p, gl.ACTIVE_UNIFORMS); i < n; i++) {
        const info = gl.getActiveUniform(item.p, i); item.u[info.name] = gl.getUniformLocation(item.p, info.name);
      }
    }
    linked = true; return true;
  };
  const ready = () => {
    if (linked) return true;
    if (par && linkPolls++ < 30 && pending.some(item => !gl.getProgramParameter(item.p, par.COMPLETION_STATUS_KHR))) return false;
    return finalize();
  };
  if (!par) finalize();

  let W = 0, Hh = 0, scene = null, mips = [], fmt = gl.R11F_G11F_B10F;
  const target = (w, h) => { const t = gl.createTexture(); gl.bindTexture(gl.TEXTURE_2D, t); gl.texStorage2D(gl.TEXTURE_2D, 1, fmt, w, h);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR); gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE); gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    const f = gl.createFramebuffer(); gl.bindFramebuffer(gl.FRAMEBUFFER, f); gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, t, 0);
    return {t, f, w, h, ok: gl.checkFramebufferStatus(gl.FRAMEBUFFER) === gl.FRAMEBUFFER_COMPLETE}; };
  const drop = x => { if (x) { gl.deleteTexture(x.t); gl.deleteFramebuffer(x.f); } };
  function resize(w, h) {
    if (w === W && h === Hh) return;
    W = w; Hh = h; if (canvas.width !== w) canvas.width = w; if (canvas.height !== h) canvas.height = h;
    drop(scene); mips.forEach(drop); mips = [];
    scene = target(w, h);
    if (!scene.ok && fmt === gl.R11F_G11F_B10F) { drop(scene); fmt = gl.RGBA16F; scene = target(w, h); }
    if (!scene.ok) { drop(scene); fmt = gl.RGBA8; scene = target(w, h); }
    let mw = max(2, w >> 2), mh = max(2, h >> 2);
    for (let i = 0; i < 2; i++) { mips.push(target(mw, mh)); if (min(mw, mh) <= 8) break; mw = max(2, mw >> 1); mh = max(2, mh >> 1); }
  }

  const put = (to, i, x, y, z, s, r, g, b, a, shape) => { to[i] = x; to[i + 1] = y; to[i + 2] = z; to[i + 3] = s; to[i + 4] = r; to[i + 5] = g; to[i + 6] = b; to[i + 7] = a; to[i + 8] = shape || 0; };
  return {gl, hdr: () => fmt === gl.R11F_G11F_B10F || fmt === gl.RGBA16F, ready, resize, setBackground: particles.setBackground, prewarmClouds: particles.prewarm, bg: particles.bg, cloud: particles.cloud,
    begin() { ns = nl = nt = nf = nb = 0; runs = []; particles.begin(); },
    sp(x, y, z, s, r, g, b, a, shape) { if (ns < MAXS) put(sp, ns++ * 9, x, y, z, s, r, g, b, a, shape); },
    // The flying lights are drawn last, one after the other, and each covers what lies behind it. So two lights that meet keep their colours and do not add up to white.
    // `runs` holds where each tail starts in the two lists, because a tail opens the next light.
    light(x, y, z, s, r, g, b, a, shape) { if (nf < MAXF) put(fr, nf++ * 9, x, y, z, s, r, g, b, a, shape); },
    // `p` holds n points of a tail, each with x, y, half the width and the strength
    band(p, n, r, g, b) {
      if (nb + (n - 1) * 6 > MAXB) return; runs.push([nb, nf]);
      const at = (i, side) => { const o = i * 4, u = max(0, i - 1) * 4, v = min(n - 1, i + 1) * 4, dx = p[v] - p[u], dy = p[v + 1] - p[u + 1], l = hypot(dx, dy) || 1, w = p[o + 2] * side / l, j = nb++ * 7;
        bd[j] = p[o] - dy * w; bd[j + 1] = p[o + 1] + dx * w; bd[j + 2] = side + 2; bd[j + 3] = r; bd[j + 4] = g; bd[j + 5] = b; bd[j + 6] = p[o + 3]; };
      for (let i = 0; i + 1 < n; i++) { at(i, -1); at(i, 1); at(i + 1, 1); at(i, -1); at(i + 1, 1); at(i + 1, -1); } },
    seg(ax, ay, az, bx, by, bz, w, r, g, b, a0, a1) { if (nl >= MAXL) return; const i = nl++ * 12; sg[i] = ax; sg[i + 1] = ay; sg[i + 2] = az; sg[i + 3] = bx; sg[i + 4] = by; sg[i + 5] = bz; sg[i + 6] = w; sg[i + 7] = r; sg[i + 8] = g; sg[i + 9] = b; sg[i + 10] = a0; sg[i + 11] = a1 === undefined ? a0 : a1; },
    tri(x, y, z, r, g, b, a) { if (nt >= MAXT) return; const i = nt++ * 7; tr[i] = x; tr[i + 1] = y; tr[i + 2] = z; tr[i + 3] = r; tr[i + 4] = g; tr[i + 5] = b; tr[i + 6] = a; },
    counts: () => [ns, nl, nt],
    end(cam, look, time) {
      if (!linked) finalize();
      gl.bindFramebuffer(gl.FRAMEBUFFER, scene.f); gl.viewport(0, 0, W, Hh); gl.clearColor(0, 0, 0, 1); gl.clear(gl.COLOR_BUFFER_BIT);
      gl.enable(gl.BLEND); gl.blendFunc(gl.ONE, gl.ONE);
      const uni = P => { gl.useProgram(P.p); gl.uniformMatrix4fv(P.u.vp, false, cam.vp); if (P.u.F) { gl.uniform2f(P.u.F, cam.F[0], cam.F[1]); gl.uniform2f(P.u.res, W, Hh); } };
      if (nt) { uni(pTri); gl.bindVertexArray(vT.v); gl.bindBuffer(gl.ARRAY_BUFFER, vT.b); gl.bufferSubData(gl.ARRAY_BUFFER, 0, tr, 0, nt * 7); gl.drawArrays(gl.TRIANGLES, 0, nt - nt % 3); }
      if (nl) { uni(pSeg); gl.bindVertexArray(vL.v); gl.bindBuffer(gl.ARRAY_BUFFER, vL.b); gl.bufferSubData(gl.ARRAY_BUFFER, 0, sg, 0, nl * 12); gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, nl); }
      if (ns) { uni(pSprite); gl.bindVertexArray(vS.v); gl.bindBuffer(gl.ARRAY_BUFFER, vS.b); gl.bufferSubData(gl.ARRAY_BUFFER, 0, sp, 0, ns * 9); gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, ns); }
      particles.render(cam, W, Hh);
      if (nb || nf) gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
      if (nb) { page[0] = 2 / cam.w; page[5] = -2 / cam.h; gl.useProgram(pTri.p); gl.uniformMatrix4fv(pTri.u.vp, false, page); gl.bindBuffer(gl.ARRAY_BUFFER, vBand.b); gl.bufferSubData(gl.ARRAY_BUFFER, 0, bd, 0, nb * 7); }
      if (nf) { uni(pSprite); gl.bindBuffer(gl.ARRAY_BUFFER, vLight.b); gl.bufferSubData(gl.ARRAY_BUFFER, 0, fr, 0, nf * 9); }
      const balls = (from, to) => { if (to <= from) return; gl.useProgram(pSprite.p); gl.bindVertexArray(vLight.v); for (const [loc, size, off] of SPRITE) gl.vertexAttribPointer(loc, size, gl.FLOAT, false, 36, from * 36 + off); gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, to - from); };
      balls(0, runs.length ? runs[0][1] : nf);
      runs.forEach(([b, l], i) => { const [b1, l1] = runs[i + 1] || [nb, nf]; gl.useProgram(pTri.p); gl.bindVertexArray(vBand.v); gl.drawArrays(gl.TRIANGLES, b, b1 - b); balls(l, l1); });
      gl.blendFunc(gl.ONE, gl.ONE);
      gl.bindVertexArray(vF); gl.disable(gl.BLEND); gl.activeTexture(gl.TEXTURE0);
      gl.useProgram(pDown.p); gl.uniform1i(pDown.u.T, 0);
      let src = scene; mips.forEach((m, i) => { gl.bindFramebuffer(gl.FRAMEBUFFER, m.f); gl.viewport(0, 0, m.w, m.h); gl.bindTexture(gl.TEXTURE_2D, src.t);
        gl.uniform2f(pDown.u.px, 1 / src.w, 1 / src.h); gl.uniform1f(pDown.u.thr, i ? 0 : look.thr); gl.drawArrays(gl.TRIANGLES, 0, 3); src = m; });
      gl.enable(gl.BLEND); gl.useProgram(pUp.p); gl.uniform1i(pUp.u.T, 0);
      for (let i = mips.length - 2; i >= 0; i--) { const m = mips[i], s = mips[i + 1]; gl.bindFramebuffer(gl.FRAMEBUFFER, m.f); gl.viewport(0, 0, m.w, m.h); gl.bindTexture(gl.TEXTURE_2D, s.t);
        gl.uniform2f(pUp.u.px, 1 / s.w, 1 / s.h); gl.drawArrays(gl.TRIANGLES, 0, 3); }
      gl.disable(gl.BLEND); gl.bindFramebuffer(gl.FRAMEBUFFER, null); gl.viewport(0, 0, W, Hh); gl.useProgram(pComp.p);
      gl.activeTexture(gl.TEXTURE0); gl.bindTexture(gl.TEXTURE_2D, scene.t); gl.uniform1i(pComp.u.S, 0);
      gl.activeTexture(gl.TEXTURE1); gl.bindTexture(gl.TEXTURE_2D, mips[0].t); gl.uniform1i(pComp.u.Bm, 1);
      gl.uniform3fv(pComp.u.bg0, look.bg0); gl.uniform3fv(pComp.u.bg1, look.bg1); gl.uniform1f(pComp.u.bi, look.bloom); gl.uniform1f(pComp.u.ex, look.expo);
      gl.uniform1f(pComp.u.tm, time % 10); gl.uniform1f(pComp.u.asp, W / Hh); gl.uniform1f(pComp.u.gr, look.grain); gl.drawArrays(gl.TRIANGLES, 0, 3);
      gl.activeTexture(gl.TEXTURE0);
    }};
}

export function createCamera() {
  const c = {yaw: 0, pitch: .5, dist: 90, tx: 0, ty: 0, tz: 0, ox: 0, oy: 0, fov: 44 * PI / 180, vp: new Float32Array(16), eye: [0, 0, 0], right: [1, 0, 0], up: [0, 1, 0], F: [1, 1], w: 1, h: 1};
  c.update = (w, h) => { c.w = w; c.h = h; const cp = cos(c.pitch), sp = sin(c.pitch), sy = sin(c.yaw), cy = cos(c.yaw);
    const bx = cp * sy, by = sp, bz = cp * cy, ex = c.tx + bx * c.dist, ey = c.ty + by * c.dist, ez = c.tz + bz * c.dist;
    const rx = cy, rz = -sy, ux = -sy * sp, uy = cp, uz = -cy * sp;
    c.eye = [ex, ey, ez]; c.right = [rx, 0, rz]; c.up = [ux, uy, uz];
    const f = 1 / Math.tan(c.fov / 2), asp = w / h, n = .5, fa = 2000; c.F = [f / asp, f];
    const V = [rx, ux, bx, 0, 0, uy, by, 0, rz, uz, bz, 0, -(rx * ex + rz * ez), -(ux * ex + uy * ey + uz * ez), -(bx * ex + by * ey + bz * ez), 1];
    const P = [f / asp, 0, 0, 0, 0, f, 0, 0, -c.ox, -c.oy, (fa + n) / (n - fa), -1, 0, 0, 2 * fa * n / (n - fa), 0];
    for (let i = 0; i < 4; i++) for (let j = 0; j < 4; j++) { let s = 0; for (let k = 0; k < 4; k++) s += P[k * 4 + j] * V[i * 4 + k]; c.vp[i * 4 + j] = s; } };
  c.project = (x, y, z) => { const m = c.vp, X = m[0] * x + m[4] * y + m[8] * z + m[12], Y = m[1] * x + m[5] * y + m[9] * z + m[13], Wc = m[3] * x + m[7] * y + m[11] * z + m[15];
    if (Wc < .05) return null; return {x: (X / Wc * .5 + .5) * c.w, y: (.5 - Y / Wc * .5) * c.h, w: Wc, s: c.F[1] / Wc * c.h * .5}; };
  return c;
}
