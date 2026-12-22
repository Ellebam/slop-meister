// GPU-accelerated particle clouds and background starfield/motes for Ikarus.
const TAU = Math.PI * 2, {sin, cos, abs, min, max, floor, exp} = Math;
const clamp = (v, a, b) => v < a ? a : v > b ? b : v;
const mulberry = a => () => { a |= 0; a = a + 0x6D2B79F5 | 0; let t = Math.imul(a ^ a >>> 15, 1 | a); t = t + Math.imul(t ^ t >>> 7, 61 | t) ^ t; return ((t ^ t >>> 14) >>> 0) / 4294967296; };
const hex = h => [1, 3, 5].map(i => parseInt(h.slice(i, i + 2), 16) / 255);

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

const pickFrom = (rnd, m) => { let v = rnd() * 100; for (const [c, w] of CLOUD_PAL[m]) if ((v -= w) <= 0) return c; return CLOUD_PAL[m][0][0]; };

function buildCloudData(n) {
  const rnd = mulberry(127 + n * 31), R = (a, b) => a + rnd() * (b - a), out = new Float32Array(n * 17);
  for (let i = 0; i < n; i++) {
    const o = i * 17, c0 = pickFrom(rnd, 0), c1 = pickFrom(rnd, 1), c2 = pickFrom(rnd, 2);
    out[o] = R(0, TAU); out[o + 1] = Math.acos(R(-1, 1)); out[o + 2] = R(.72, 1.27); out[o + 3] = R(0, TAU);
    out[o + 4] = R(.2, 1); out[o + 5] = rnd() < .08 ? R(1.5, 2.6) : R(.3, 1.2); out[o + 6] = R(0, TAU); out[o + 7] = R(2.5, 10.5);
    out[o + 8] = c0[0]; out[o + 9] = c0[1]; out[o + 10] = c0[2];
    out[o + 11] = c1[0]; out[o + 12] = c1[1]; out[o + 13] = c1[2];
    out[o + 14] = c2[0]; out[o + 15] = c2[1]; out[o + 16] = c2[2];
  }
  return out;
}

const GLOW_FS = `
in vec2 uv; in vec4 c; out vec4 o;
void main(){ float d=length(uv); float a=(exp(-d*d*5.)*.85+exp(-d*d*70.)*.9)*smoothstep(1.,.75,d); o=vec4(c.rgb*c.a*a,1.); }`;

const CLOUD_VS = `
layout(location=0) in vec2 q; layout(location=1) in vec4 aSph; layout(location=2) in vec4 aAnim;
layout(location=3) in vec3 aC0; layout(location=4) in vec3 aC1; layout(location=5) in vec3 aC2;
uniform mat4 vp; uniform vec2 F; uniform vec2 res;
uniform vec4 uPosRad; uniform vec4 uRot; uniform vec4 uTimeW; uniform vec4 uParams; uniform vec3 uTint;
out vec2 uv; out vec4 c;
void main(){
  float t=uTimeW.x, th=aSph.x+sin(aSph.w+t*aAnim.x)*.15, ph=aSph.y+cos(aSph.w+t*aAnim.x*.8)*.1;
  float deform=1.+.20*sin(3.*th+1.1*t)*sin(2.*ph-.8*t)+.13*sin(5.*th-1.6*t+1.3)*cos(3.*ph+.5*t)+.08*sin(7.*th+2.2*t)*sin(4.*ph+1.4*t)+uParams.x*.22*sin(3.2*t+2.*ph);
  float rr=aSph.z*deform*uPosRad.w, sph=sin(ph), x=rr*sph*cos(th), y=rr*cos(ph), z=rr*sph*sin(th);
  float x1=x*uRot.x+z*uRot.y, z1=-x*uRot.y+z*uRot.x;
  vec3 wp=uPosRad.xyz+vec3(x1,y*uRot.z-z1*uRot.w,y*uRot.w+z1*uRot.z);
  vec4 p=vp*vec4(wp,1.); if(p.w<.05){gl_Position=vec4(2.,2.,2.,1.);return;}
  float tk=uParams.w; vec3 col=mix(aC0*uTimeW.y+aC1*uTimeW.z+aC2*uTimeW.w,uTint,tk);
  float a=(.35+.65*abs(sin(aAnim.z+t*aAnim.w)))*uParams.z*(aAnim.y>1.4?1.5:.95);
  float rn=aAnim.y*uParams.y*F.y/p.w, mn=1.7/res.y; if(rn<mn){a*=max(rn/mn,.2); rn=mn;}
  vec2 off=q*rn; off.x*=res.y/res.x; gl_Position=vec4(p.xy+off*p.w,0.,p.w); uv=q; c=vec4(col,a);
}`;

const STAR_VS = `
layout(location=0) in vec2 q; layout(location=1) in vec4 aPosS; layout(location=2) in vec4 aCol; layout(location=3) in vec3 aAnim;
uniform mat4 vp; uniform vec2 F; uniform vec2 res; uniform float tm; uniform float dim;
out vec2 uv; out vec4 c;
void main(){
  vec3 wp=aPosS.xyz; float a=aCol.a;
  if(aAnim.z>.5){ wp+=vec3(sin(tm*aAnim.y*.3+aAnim.x)*4.,cos(tm*aAnim.y*.25+aAnim.x)*2.5,cos(tm*aAnim.y*.3+aAnim.x*2.)*4.); a*=dim; }
  else { a=.45+.35*sin(aAnim.x+tm*aAnim.y); }
  vec4 p=vp*vec4(wp,1.); if(p.w<.05){gl_Position=vec4(2.,2.,2.,1.);return;}
  float rn=aPosS.w<0.?-aPosS.w*2./res.y:aPosS.w*F.y/p.w; float mn=1.7/res.y; if(rn<mn){a*=max(rn/mn,.2); rn=mn;}
  vec2 off=q*rn; off.x*=res.y/res.x; gl_Position=vec4(p.xy+off*p.w,0.,p.w); uv=q; c=vec4(aCol.rgb,a);
}`;

export function createParticlePass(gl, quad, compile) {
  const pCloud = compile(CLOUD_VS, GLOW_FS);
  const pStar = compile(STAR_VS, GLOW_FS);
  const cloudVaos = new Map(), queue = [];
  let qLen = 0, bgVao = null, bgCount = 0, bgTime = 0, bgDim = 1, bgDraw = false;

  const mkInst = (data, stride, attrs) => {
    const v = gl.createVertexArray(); gl.bindVertexArray(v);
    gl.bindBuffer(gl.ARRAY_BUFFER, quad); gl.enableVertexAttribArray(0); gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
    const b = gl.createBuffer(); gl.bindBuffer(gl.ARRAY_BUFFER, b); gl.bufferData(gl.ARRAY_BUFFER, data, gl.STATIC_DRAW);
    for (const [loc, size, off] of attrs) { gl.enableVertexAttribArray(loc); gl.vertexAttribPointer(loc, size, gl.FLOAT, false, stride, off); gl.vertexAttribDivisor(loc, 1); }
    gl.bindVertexArray(null); return {v, b};
  };
  const getCloudVao = n => {
    let entry = cloudVaos.get(n);
    if (!entry) {
      entry = mkInst(buildCloudData(n), 68, [[1, 4, 0], [2, 4, 16], [3, 3, 32], [4, 3, 44], [5, 3, 56]]);
      cloudVaos.set(n, entry);
    }
    return entry.v;
  };
  return {
    begin() { qLen = 0; bgDraw = false; },
    prewarm(counts) { for (const n of counts) if (n > 0) getCloudVao(n); },
    setBackground(stars, motes) {
      if (bgVao) { gl.deleteVertexArray(bgVao.v); gl.deleteBuffer(bgVao.b); bgVao = null; }
      const n = stars.length + motes.length, data = new Float32Array(n * 11);
      let o = 0;
      for (const s of stars) {
        data[o] = s[0]; data[o + 1] = s[1]; data[o + 2] = s[2]; data[o + 3] = -s[3];
        data[o + 4] = .86; data[o + 5] = .9; data[o + 6] = 1; data[o + 7] = 1;
        data[o + 8] = s[4]; data[o + 9] = s[5]; data[o + 10] = 0; o += 11;
      }
      for (const d of motes) {
        const c = d[5];
        data[o] = d[0]; data[o + 1] = d[1]; data[o + 2] = d[2]; data[o + 3] = .13;
        data[o + 4] = c[0]; data[o + 5] = c[1]; data[o + 6] = c[2]; data[o + 7] = .3;
        data[o + 8] = d[3]; data[o + 9] = d[4]; data[o + 10] = 1; o += 11;
      }
      bgCount = n;
      bgVao = n ? mkInst(data, 44, [[1, 4, 0], [2, 4, 16], [3, 3, 32]]) : null;
    },
    bg(time, dim) { bgTime = time; bgDim = dim; bgDraw = true; },
    cloud(n, cx, cy, cz, rad, cry, sry, cax, sax, t, w0, w1, w2, energy, szScale, gain, tintK, t0, t1, t2, dens) {
      let d = queue[qLen]; if (!d) { d = {}; queue[qLen] = d; }
      d.n = n; d.cx = cx; d.cy = cy; d.cz = cz; d.rad = rad; d.cry = cry; d.sry = sry; d.cax = cax; d.sax = sax;
      d.t = t; d.w0 = w0; d.w1 = w1; d.w2 = w2; d.energy = energy; d.szScale = szScale; d.gain = gain;
      d.tintK = tintK; d.t0 = t0; d.t1 = t1; d.t2 = t2; d.count = dens < 1 ? (n >> 1) : n; qLen++;
    },
    render(cam, W, Hh) {
      if (bgDraw && bgVao && bgCount) {
        const P = pStar; gl.useProgram(P.p); gl.uniformMatrix4fv(P.u.vp, false, cam.vp);
        gl.uniform2f(P.u.F, cam.F[0], cam.F[1]); gl.uniform2f(P.u.res, W, Hh);
        gl.uniform1f(P.u.tm, bgTime); gl.uniform1f(P.u.dim, bgDim);
        gl.bindVertexArray(bgVao.v); gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, bgCount);
      }
      if (qLen) {
        const P = pCloud; gl.useProgram(P.p); gl.uniformMatrix4fv(P.u.vp, false, cam.vp);
        gl.uniform2f(P.u.F, cam.F[0], cam.F[1]); gl.uniform2f(P.u.res, W, Hh);
        let boundN = -1;
        for (let i = 0; i < qLen; i++) {
          const d = queue[i];
          if (d.n !== boundN) { gl.bindVertexArray(getCloudVao(d.n)); boundN = d.n; }
          gl.uniform4f(P.u.uPosRad, d.cx, d.cy, d.cz, d.rad);
          gl.uniform4f(P.u.uRot, d.cry, d.sry, d.cax, d.sax);
          gl.uniform4f(P.u.uTimeW, d.t, d.w0, d.w1, d.w2);
          gl.uniform4f(P.u.uParams, d.energy, d.szScale, d.gain, d.tintK);
          gl.uniform3f(P.u.uTint, d.t0, d.t1, d.t2);
          gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, d.count);
        }
      }
    },
  };
}

export class Cloud {
  constructor(n, rnd, big) {
    this.rnd = rnd; this.big = big; this.n = n; this.k = n / 806; this.w = [1, 0, 0]; this.energy = .3;
    this.ry = rnd() * TAU; this.rz = rnd() * TAU; this.carry = 0; this.boltT = 1; this.burstT = .4; this.ringT = 0; this.ph0 = rnd() * 50;
    this.sparks = []; this.bolts = []; this.rings = []; this.maxSparks = big ? 180 : max(12, floor(n * .25)); this.maxBolts = big ? 10 : 2;
    const R = (a, b) => a + rnd() * (b - a);
    this.pick = m => pickFrom(rnd, m); this.R = R;
    // Only 16 lightweight anchor points needed on CPU for rare lightning bolts; full body renders on GPU.
    this.anchors = Array.from({length: 16}, () => ({th: R(0, TAU), ph: Math.acos(R(-1, 1)), sh: R(.72, 1.27)}));
    this.o = [0, 0, 0];
  }
  spawn(mode) { if (this.sparks.length >= this.maxSparks) return; const R = this.R, th = R(0, TAU), ph = Math.acos(R(-1, 1)), sph = sin(ph);
    this.sparks.push({ux: sph * cos(th), uy: cos(ph), uz: sph * sin(th), r: mode === 1 ? R(1.9, 2.8) : R(1.02, 1.12), vr: mode === 1 ? -R(.35, 1.05) : R(.25, 1.15), size: R(.25, 1.15), c: this.pick(mode), age: 0, life: R(1.5, 4)}); }
  step(t, dt, mode) {
    const m = CLOUD_MODE[mode], R = this.R, k = min(dt * 4, 1); t += this.ph0;
    for (let i = 0; i < 3; i++) this.w[i] += ((i === mode ? 1 : 0) - this.w[i]) * k;
    this.energy += (m.energy(t) - this.energy) * (1 - exp(-dt * 4.2)); this.ry += dt * m.sy * (1 + .8 * this.energy); this.rz += dt * m.sz;
    this.carry += dt * m.emit * 1.3 * this.k; while (this.carry >= 1) { this.spawn(mode); this.carry--; }
    this.burstT -= dt; if (this.burstT <= 0) { for (let i = 0, n = R(m.burst[0], m.burst[1]) * this.k; i < n; i++) this.spawn(mode); this.burstT = R(m.burst[2], m.burst[3]); }
    this.boltT -= dt;
    if (this.boltT <= 0) { for (let i = 0; i < (mode === 2 ? (this.big ? 3 : 1) : (this.big ? 1 : 0)); i++) { const a = this.anchors[floor(R(0, this.anchors.length))]; let b;
        for (let j = 0; j < 12; j++) { const p = this.anchors[floor(R(0, this.anchors.length))]; if (abs(p.th - a.th) + abs(p.ph - a.ph) > .25) { b = p; break; } }
        if (b && this.bolts.length < this.maxBolts) this.bolts.push({a, b, seed: R(0, 100), age: 0, life: R(.28, .58)}); } this.boltT = R(m.bolt[0], m.bolt[1]); }
    this.ringT -= dt;
    if (mode && this.ringT <= 0) { if (this.rings.length < (this.big ? 10 : 3)) this.rings.push({r: mode === 1 ? 2.2 : .5, v: mode === 1 ? -R(.8, 1.2) : R(1, 1.6), a: .28, mode}); this.ringT = mode === 1 ? R(.6, 1.2) : R(.35, .85); }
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
  draw(R, cx, cy, cz, rad, t, tint, tintK, gain, dens) {
    t += this.ph0; const w0 = this.w[0], w1 = this.w[1], w2 = this.w[2], e = this.energy;
    const hr = .82 * w0 + .7 * w1 + w2, hg = .91 * w0 + .94 * w1 + .84 * w2, hb = w0 + .9 * w1 + .75 * w2;
    R.sp(cx, cy, cz, rad * (.16 + .1 * e) * 5, hr, hg, hb, .22 * gain, 0);
    const cry = cos(this.ry), sry = sin(this.ry), axr = .45 * sin(this.rz), cax = cos(axr), sax = sin(axr);
    const t0 = tint[0], t1 = tint[1], t2 = tint[2], tk = tintK || 0, ik = 1 - tk, szScale = rad * .021 * (this.big ? 1 : 1.9);
    R.cloud(this.n, cx, cy, cz, rad, cry, sry, cax, sax, t, w0, w1, w2, e, szScale, gain, tk, t0, t1, t2, dens);
    const spScale = rad * .016 * (this.big ? 1 : 1.9);
    for (let i = 0; i < this.sparks.length; i++) {
      const p = this.sparks[i], rr = p.r * rad, x = rr * p.ux, y = rr * p.uy, z = rr * p.uz;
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
