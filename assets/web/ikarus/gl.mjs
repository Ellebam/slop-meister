// Ikarus page, part 1: a small WebGL 2 renderer, the camera and the particle cloud. No library.
// Hand-written, no library. Synthetic data only.
export const TAU = Math.PI * 2;
export const {sin, cos, abs, min, max, sqrt, floor, exp, PI, hypot} = Math;
export const clamp = (v, a, b) => v < a ? a : v > b ? b : v;
export const lerp = (a, b, t) => a + (b - a) * t;
export const sstep = t => { t = clamp(t, 0, 1); return t * t * (3 - 2 * t); };
export const easeIO = t => t < .5 ? 2 * t * t : 1 - 2 * (1 - t) * (1 - t);
export function mulberry(a) { return () => { a |= 0; a = a + 0x6D2B79F5 | 0; let t = Math.imul(a ^ a >>> 15, 1 | a); t = t + Math.imul(t ^ t >>> 7, 61 | t) ^ t; return ((t ^ t >>> 14) >>> 0) / 4294967296; }; }
export const hex = h => [1, 3, 5].map(i => parseInt(h.slice(i, i + 2), 16) / 255);
export const mix3 = (a, b, t) => [lerp(a[0], b[0], t), lerp(a[1], b[1], t), lerp(a[2], b[2], t)];

export function createRenderer(canvas) {
  const gl = canvas.getContext('webgl2', {antialias: false, alpha: false, depth: false, stencil: false, powerPreference: 'high-performance'});
  if (!gl) return null;
  gl.getExtension('EXT_color_buffer_float'); gl.getExtension('EXT_color_buffer_half_float'); gl.getExtension('OES_texture_float_linear');
  const H = '#version 300 es\nprecision highp float;\n';
  const sh = (type, src) => { const s = gl.createShader(type); gl.shaderSource(s, H + src); gl.compileShader(s); if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw Error(gl.getShaderInfoLog(s)); return s; };
  const prog = (vs, fs) => { const p = gl.createProgram(); gl.attachShader(p, sh(gl.VERTEX_SHADER, vs)); gl.attachShader(p, sh(gl.FRAGMENT_SHADER, fs)); gl.linkProgram(p);
    if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw Error(gl.getProgramInfoLog(p));
    const u = {}; for (let i = 0, n = gl.getProgramParameter(p, gl.ACTIVE_UNIFORMS); i < n; i++) { const info = gl.getActiveUniform(p, i); u[info.name] = gl.getUniformLocation(p, info.name); } return {p, u}; };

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
 o=vec4(c.rgb*c.a*a,1.); }`);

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

  const pTri = prog(`
layout(location=0) in vec3 P; layout(location=1) in vec4 col; uniform mat4 vp; out vec4 c;
void main(){ gl_Position=vp*vec4(P,1.); gl_Position.z=0.; c=col; }`, `
in vec4 c; out vec4 o; void main(){ o=vec4(c.rgb*c.a,1.); }`);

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

  const MAXS = 60000, MAXL = 40000, MAXT = 45000;
  const sp = new Float32Array(MAXS * 9), sg = new Float32Array(MAXL * 12), tr = new Float32Array(MAXT * 7);
  let ns = 0, nl = 0, nt = 0;
  const quad = gl.createBuffer(); gl.bindBuffer(gl.ARRAY_BUFFER, quad); gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW);
  const mkVao = (bytes, stride, attrs, inst) => { const v = gl.createVertexArray(); gl.bindVertexArray(v);
    if (inst) { gl.bindBuffer(gl.ARRAY_BUFFER, quad); gl.enableVertexAttribArray(0); gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0); }
    const b = gl.createBuffer(); gl.bindBuffer(gl.ARRAY_BUFFER, b); gl.bufferData(gl.ARRAY_BUFFER, bytes, gl.DYNAMIC_DRAW);
    for (const [loc, size, off] of attrs) { gl.enableVertexAttribArray(loc); gl.vertexAttribPointer(loc, size, gl.FLOAT, false, stride, off); if (inst) gl.vertexAttribDivisor(loc, 1); }
    gl.bindVertexArray(null); return {v, b}; };
  const vS = mkVao(sp.byteLength, 36, [[1, 4, 0], [2, 4, 16], [3, 1, 32]], true);
  const vL = mkVao(sg.byteLength, 48, [[1, 3, 0], [2, 3, 12], [3, 1, 24], [4, 4, 28], [5, 1, 44]], true);
  const vT = mkVao(tr.byteLength, 28, [[0, 3, 0], [1, 4, 12]], false);
  const vF = gl.createVertexArray();

  let W = 0, Hh = 0, scene = null, mips = [], fmt = gl.RGBA16F;
  const target = (w, h) => { const t = gl.createTexture(); gl.bindTexture(gl.TEXTURE_2D, t); gl.texStorage2D(gl.TEXTURE_2D, 1, fmt, w, h);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR); gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE); gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    const f = gl.createFramebuffer(); gl.bindFramebuffer(gl.FRAMEBUFFER, f); gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, t, 0);
    return {t, f, w, h, ok: gl.checkFramebufferStatus(gl.FRAMEBUFFER) === gl.FRAMEBUFFER_COMPLETE}; };
  const drop = x => { if (x) { gl.deleteTexture(x.t); gl.deleteFramebuffer(x.f); } };
  function resize(w, h) {
    if (w === W && h === Hh) return; W = w; Hh = h; canvas.width = w; canvas.height = h;
    drop(scene); mips.forEach(drop); mips = [];
    scene = target(w, h); if (!scene.ok) { drop(scene); fmt = gl.RGBA8; scene = target(w, h); }
    let mw = w, mh = h; for (let i = 0; i < 6; i++) { mw = max(2, mw >> 1); mh = max(2, mh >> 1); mips.push(target(mw, mh)); if (min(mw, mh) <= 8) break; }
  }

  const R = {gl, hdr: () => fmt === gl.RGBA16F, resize,
    begin() { ns = nl = nt = 0; },
    // sprite: world position, radius (negative means pixels), colour, alpha, shape 0 glow 1 disc 2 sparkle 3 ring 4 diamond
    sp(x, y, z, s, r, g, b, a, shape) { if (ns >= MAXS) return; const i = ns++ * 9; sp[i] = x; sp[i + 1] = y; sp[i + 2] = z; sp[i + 3] = s; sp[i + 4] = r; sp[i + 5] = g; sp[i + 6] = b; sp[i + 7] = a; sp[i + 8] = shape || 0; },
    // segment: two world points, half width (negative means pixels), colour, alpha at start and end
    seg(ax, ay, az, bx, by, bz, w, r, g, b, a0, a1) { if (nl >= MAXL) return; const i = nl++ * 12; sg[i] = ax; sg[i + 1] = ay; sg[i + 2] = az; sg[i + 3] = bx; sg[i + 4] = by; sg[i + 5] = bz; sg[i + 6] = w; sg[i + 7] = r; sg[i + 8] = g; sg[i + 9] = b; sg[i + 10] = a0; sg[i + 11] = a1 === undefined ? a0 : a1; },
    tri(x, y, z, r, g, b, a) { if (nt >= MAXT) return; const i = nt++ * 7; tr[i] = x; tr[i + 1] = y; tr[i + 2] = z; tr[i + 3] = r; tr[i + 4] = g; tr[i + 5] = b; tr[i + 6] = a; },
    counts: () => [ns, nl, nt],
    end(cam, look, time) {
      gl.bindFramebuffer(gl.FRAMEBUFFER, scene.f); gl.viewport(0, 0, W, Hh); gl.clearColor(0, 0, 0, 1); gl.clear(gl.COLOR_BUFFER_BIT);
      gl.enable(gl.BLEND); gl.blendFunc(gl.ONE, gl.ONE);
      const uni = P => { gl.useProgram(P.p); gl.uniformMatrix4fv(P.u.vp, false, cam.vp); if (P.u.F) { gl.uniform2f(P.u.F, cam.F[0], cam.F[1]); gl.uniform2f(P.u.res, W, Hh); } };
      if (nt) { uni(pTri); gl.bindVertexArray(vT.v); gl.bindBuffer(gl.ARRAY_BUFFER, vT.b); gl.bufferSubData(gl.ARRAY_BUFFER, 0, tr, 0, nt * 7); gl.drawArrays(gl.TRIANGLES, 0, nt - nt % 3); }
      if (nl) { uni(pSeg); gl.bindVertexArray(vL.v); gl.bindBuffer(gl.ARRAY_BUFFER, vL.b); gl.bufferSubData(gl.ARRAY_BUFFER, 0, sg, 0, nl * 12); gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, nl); }
      if (ns) { uni(pSprite); gl.bindVertexArray(vS.v); gl.bindBuffer(gl.ARRAY_BUFFER, vS.b); gl.bufferSubData(gl.ARRAY_BUFFER, 0, sp, 0, ns * 9); gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, ns); }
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
  return R;
}

export function createCamera() {
  const c = {yaw: 0, pitch: .5, dist: 90, tx: 0, ty: 0, tz: 0, fov: 44 * PI / 180, vp: new Float32Array(16), eye: [0, 0, 0], right: [1, 0, 0], up: [0, 1, 0], F: [1, 1], w: 1, h: 1};
  c.update = (w, h) => { c.w = w; c.h = h; const cp = cos(c.pitch), sp = sin(c.pitch), sy = sin(c.yaw), cy = cos(c.yaw);
    const bx = cp * sy, by = sp, bz = cp * cy, ex = c.tx + bx * c.dist, ey = c.ty + by * c.dist, ez = c.tz + bz * c.dist;
    const rx = cy, rz = -sy, ux = -sy * sp, uy = cp, uz = -cy * sp;
    c.eye = [ex, ey, ez]; c.right = [rx, 0, rz]; c.up = [ux, uy, uz];
    const f = 1 / Math.tan(c.fov / 2), asp = w / h, n = .5, fa = 2000; c.F = [f / asp, f];
    const V = [rx, ux, bx, 0, 0, uy, by, 0, rz, uz, bz, 0, -(rx * ex + rz * ez), -(ux * ex + uy * ey + uz * ez), -(bx * ex + by * ey + bz * ez), 1];
    const P = [f / asp, 0, 0, 0, 0, f, 0, 0, 0, 0, (fa + n) / (n - fa), -1, 0, 0, 2 * fa * n / (n - fa), 0];
    for (let i = 0; i < 4; i++) for (let j = 0; j < 4; j++) { let s = 0; for (let k = 0; k < 4; k++) s += P[k * 4 + j] * V[i * 4 + k]; c.vp[i * 4 + j] = s; } };
  // screen position in CSS pixels, s is pixels per world unit at that depth
  c.project = (x, y, z) => { const m = c.vp, X = m[0] * x + m[4] * y + m[8] * z + m[12], Y = m[1] * x + m[5] * y + m[9] * z + m[13], Wc = m[3] * x + m[7] * y + m[11] * z + m[15];
    if (Wc < .05) return null; return {x: (X / Wc * .5 + .5) * c.w, y: (.5 - Y / Wc * .5) * c.h, w: Wc, s: c.F[1] / Wc * c.h * .5}; };
  return c;
}

// The particle cloud of an agent, in world space.
export const CLOUD_PAL = [
  [['#4fa8ff', 20], ['#4de4d2', 19], ['#ff5fb7', 15], ['#ffca5c', 13], ['#ff7a6f', 10], ['#9ccdff', 10], ['#7ef0c0', 7], ['#dfeeff', 6]],
  [['#4de4d2', 28], ['#56e0d6', 22], ['#69b7ff', 18], ['#7ef0c0', 16], ['#9ccdff', 10], ['#dfeeff', 6]],
  [['#ff5fb7', 24], ['#ffca5c', 22], ['#ff7a6f', 18], ['#b48cff', 16], ['#ffd9a0', 12], ['#dfeeff', 8]],
].map(p => p.map(([h, w]) => [hex(h), w]));
export const CLOUD_MODE = [
  {sy: .28, sz: .18, emit: 50, bolt: [.9, 2], burst: [12, 16, .8, 1.8], energy: t => .28 + .1 * sin(.6 * t)},
  {sy: .16, sz: .1, emit: 90, bolt: [.7, 1.6], burst: [8, 10, 1, 2], energy: t => .42 + .16 * abs(sin(2.3 * t) * sin(.9 * t + .5))},
  {sy: .9, sz: .5, emit: 160, bolt: [.25, .85], burst: [30, 56, .25, .85], energy: t => .62 + .38 * abs(sin(3.1 * t) * sin(1.27 * t + 1))},
];
export function cloudDeform(th, ph, t, e) {
  return 1 + .20 * sin(3 * th + 1.1 * t) * sin(2 * ph - .8 * t) + .13 * sin(5 * th - 1.6 * t + 1.3) * cos(3 * ph + .5 * t) + .08 * sin(7 * th + 2.2 * t) * sin(4 * ph + 1.4 * t) + e * .22 * sin(3.2 * t + 2 * ph);
}
export class Cloud {
  constructor(n, rnd, big) {
    this.rnd = rnd; this.big = big; this.k = n / 806; this.w = [1, 0, 0]; this.energy = .3; this.ry = rnd() * TAU; this.rz = rnd() * TAU; this.carry = 0; this.boltT = 1; this.burstT = .4; this.ringT = 0; this.ph0 = rnd() * 50;
    this.sparks = []; this.bolts = []; this.rings = []; this.maxSparks = big ? 420 : max(14, floor(n * .45)); this.maxBolts = big ? 10 : 2;
    const R = (a, b) => a + rnd() * (b - a), pick = m => { let v = rnd() * 100; for (const [c, w] of CLOUD_PAL[m]) if ((v -= w) <= 0) return c; return CLOUD_PAL[m][0][0]; };
    this.pick = pick; this.R = R;
    this.body = Array.from({length: n}, () => ({th: R(0, TAU), ph: Math.acos(R(-1, 1)), sh: R(.72, 1.27), dr: R(0, TAU), df: R(.2, 1), size: rnd() < .08 ? R(1.5, 2.6) : R(.3, 1.2), c: [pick(0), pick(1), pick(2)], tw: R(0, TAU), tf: R(2.5, 10.5)}));
    this.o = [0, 0, 0];
  }
  spawn(mode) { if (this.sparks.length >= this.maxSparks) return; const R = this.R;
    this.sparks.push({th: R(0, TAU), ph: Math.acos(R(-1, 1)), r: mode === 1 ? R(1.9, 2.8) : R(1.02, 1.12), vr: mode === 1 ? -R(.35, 1.05) : R(.25, 1.15), size: R(.25, 1.15), c: this.pick(mode), age: 0, life: R(1.5, 4)}); }
  step(t, dt, mode) {
    const m = CLOUD_MODE[mode], R = this.R, k = min(dt * 4, 1); t += this.ph0;
    for (let i = 0; i < 3; i++) this.w[i] += ((i === mode ? 1 : 0) - this.w[i]) * k;
    this.energy += (m.energy(t) - this.energy) * (1 - exp(-dt * 4.2)); this.ry += dt * m.sy * (1 + .8 * this.energy); this.rz += dt * m.sz;
    this.carry += dt * m.emit * 1.3 * this.k; while (this.carry >= 1) { this.spawn(mode); this.carry--; }
    this.burstT -= dt; if (this.burstT <= 0) { for (let i = 0, n = R(m.burst[0], m.burst[1]) * this.k; i < n; i++) this.spawn(mode); this.burstT = R(m.burst[2], m.burst[3]); }
    this.boltT -= dt;
    if (this.boltT <= 0) { for (let i = 0; i < (mode === 2 ? (this.big ? 3 : 1) : (this.big ? 1 : 0)); i++) { const a = this.body[floor(R(0, this.body.length))]; let b;
        for (let j = 0; j < 24; j++) { const p = this.body[floor(R(0, this.body.length))]; if (abs(p.th - a.th) + abs(p.ph - a.ph) > .25) { b = p; break; } }
        if (b && this.bolts.length < this.maxBolts) this.bolts.push({a, b, seed: R(0, 100), age: 0, life: R(.28, .58)}); } this.boltT = R(m.bolt[0], m.bolt[1]); }
    this.ringT -= dt;
    if (mode && this.ringT <= 0) { if (this.rings.length < (this.big ? 10 : 3)) this.rings.push({r: mode === 1 ? 2.2 : .5, v: mode === 1 ? -R(.8, 1.2) : R(1, 1.6), a: .28, mode}); this.ringT = mode === 1 ? R(.6, 1.2) : R(.35, .85); }
    // Compact sparks, bolts and rings in place so steady frames allocate zero arrays.
    let ws = 0;
    for (let i = 0; i < this.sparks.length; i++) { const p = this.sparks[i]; p.age += dt; p.r += p.vr * dt * (.7 + 1.3 * this.energy); if (p.age < p.life && p.r < 4 && p.r > .75) this.sparks[ws++] = p; }
    this.sparks.length = ws;
    let wb = 0;
    for (let i = 0; i < this.bolts.length; i++) { const b = this.bolts[i]; b.age += dt; if (b.age < b.life) this.bolts[wb++] = b; }
    this.bolts.length = wb;
    let wr = 0; const ringDecay = Math.pow(.962, dt * 60);
    for (let i = 0; i < this.rings.length; i++) { const r = this.rings[i]; r.r += r.v * dt; r.a *= ringDecay; if (r.r > .05 && r.r < 5 && r.a > .01) this.rings[wr++] = r; }
    this.rings.length = wr;
  }
  at(th, ph, r) { const x = r * sin(ph) * cos(th), y = r * cos(ph), z = r * sin(ph) * sin(th), cy = cos(this.ry), sy = sin(this.ry);
    const x1 = x * cy + z * sy, z1 = -x * sy + z * cy, ax = .45 * sin(this.rz), ca = cos(ax), sa = sin(ax), o = this.o;
    o[0] = x1; o[1] = y * ca - z1 * sa; o[2] = y * sa + z1 * ca; return o; }
  // draws at a world position with a radius. tint and tintK pull the base colours toward a theme colour. gain scales brightness.
  draw(R, cx, cy, cz, rad, t, tint, tintK, gain, dens) {
    t += this.ph0; const w0 = this.w[0], w1 = this.w[1], w2 = this.w[2], e = this.energy;
    const hr = .82 * w0 + .7 * w1 + w2, hg = .91 * w0 + .94 * w1 + .84 * w2, hb = w0 + .9 * w1 + .75 * w2;
    R.sp(cx, cy, cz, rad * (.16 + .1 * e) * 5, hr, hg, hb, .22 * gain, 0);
    // Hoist the cloud's rotation trig once per cloud instead of recomputing per particle.
    const cry = cos(this.ry), sry = sin(this.ry), axr = .45 * sin(this.rz), cax = cos(axr), sax = sin(axr);
    const t0 = tint[0], t1 = tint[1], t2 = tint[2];
    const step = dens < 1 ? 2 : 1, tk = tintK || 0, ik = 1 - tk, szScale = rad * .021 * (this.big ? 1 : 1.9);
    const t11 = 1.1 * t, t08 = .8 * t, t16 = 1.6 * t, t05 = .5 * t, t22 = 2.2 * t, t14 = 1.4 * t, t32 = 3.2 * t, e22 = e * .22;
    const body = this.body;
    for (let i = 0; i < body.length; i += step) {
      const p = body[i], th = p.th + sin(p.dr + t * p.df) * .15, ph = p.ph + cos(p.dr + t * p.df * .8) * .1;
      const deform = 1 + .20 * sin(3 * th + t11) * sin(2 * ph - t08) + .13 * sin(5 * th - t16 + 1.3) * cos(3 * ph + t05) + .08 * sin(7 * th + t22) * sin(4 * ph + t14) + e22 * sin(t32 + 2 * ph);
      const rr = p.sh * deform * rad, sph = sin(ph), cph = cos(ph), x = rr * sph * cos(th), y = rr * cph, z = rr * sph * sin(th);
      const x1 = x * cry + z * sry, z1 = -x * sry + z * cry, c = p.c;
      const r = (c[0][0] * w0 + c[1][0] * w1 + c[2][0] * w2) * ik + t0 * tk, g = (c[0][1] * w0 + c[1][1] * w1 + c[2][1] * w2) * ik + t1 * tk, b = (c[0][2] * w0 + c[1][2] * w1 + c[2][2] * w2) * ik + t2 * tk;
      const a = (.35 + .65 * abs(sin(p.tw + t * p.tf))) * gain * (p.size > 1.4 ? 1.5 : .95);
      R.sp(cx + x1, cy + y * cax - z1 * sax, cz + y * sax + z1 * cax, p.size * szScale, r, g, b, a, 0);
    }
    const spScale = rad * .016 * (this.big ? 1 : 1.9);
    for (let i = 0; i < this.sparks.length; i++) {
      const p = this.sparks[i], deform = 1 + .20 * sin(3 * p.th + t11) * sin(2 * p.ph - t08) + .13 * sin(5 * p.th - t16 + 1.3) * cos(3 * p.ph + t05) + .08 * sin(7 * p.th + t22) * sin(4 * p.ph + t14) + e22 * sin(t32 + 2 * p.ph);
      const rr = p.r * deform * rad, sph = sin(p.ph), x = rr * sph * cos(p.th), y = rr * cos(p.ph), z = rr * sph * sin(p.th);
      const x1 = x * cry + z * sry, z1 = -x * sry + z * cry, a = clamp((p.life - p.age) / .7, 0, .7) * gain;
      R.sp(cx + x1, cy + y * cax - z1 * sax, cz + y * sax + z1 * cax, p.size * spScale, p.c[0] * ik + t0 * tk, p.c[1] * ik + t1 * tk, p.c[2] * ik + t2 * tk, a, 0);
    }
    for (const b of this.bolts) { const k = b.age / b.life, al = (k < .15 ? k / .15 : 1 - (k - .15) / .85) * .9 * gain;
      let q = this.at(b.a.th, b.a.ph, b.a.sh * rad), ax = cx + q[0], ay = cy + q[1], az = cz + q[2]; q = this.at(b.b.th, b.b.ph, b.b.sh * rad); const bx = cx + q[0], by = cy + q[1], bz = cz + q[2];
      let px = ax, py = ay, pz = az;
      for (let s = 1; s <= 7; s++) { const f = s / 7, tp = s === 7 ? 0 : (1 - abs(f - .5) * 2 + .3) * rad * .07;
        const nx = ax + (bx - ax) * f + sin(b.seed + s * 12.9 + t * 40) * tp, ny = ay + (by - ay) * f + cos(b.seed * 1.7 + s * 7.3 + t * 37) * tp, nz = az + (bz - az) * f + sin(b.seed * 2.3 + s * 5.1 + t * 33) * tp;
        R.seg(px, py, pz, nx, ny, nz, rad * .012, .94, .98, 1, al); px = nx; py = ny; pz = nz; }
      R.sp(ax, ay, az, rad * .05, .94, .98, 1, al, 0); R.sp(bx, by, bz, rad * .05, .94, .98, 1, al, 0); }
    for (const r of this.rings) { const col = r.mode === 1 ? [.34, .88, .84] : [1, .59, .71], n = this.big ? 40 : 20, rr = r.r * rad;
      let x = rr, z = 0, px = cx + x * cry, py = cy + x * sry * sax * .8, pz = cz - x * sry * cax;
      for (let s = 1; s <= n; s++) { const an = s / n * TAU; x = rr * cos(an); z = rr * sin(an);
        const x1 = x * cry + z * sry, z1 = -x * sry + z * cry, nx = cx + x1, ny = cy - z1 * sax * .8, nz = cz + z1 * cax;
        R.seg(px, py, pz, nx, ny, nz, rad * .008, col[0], col[1], col[2], r.a * gain * 1.6); px = nx; py = ny; pz = nz; } }
  }
}
