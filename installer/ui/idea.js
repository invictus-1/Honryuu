// SPDX-License-Identifier: GPL-3.0-or-later
// The dragon gate 登竜門: a carp swims up the waterfall and becomes a dragon. Removing brings it back.
// The river is the app's own (scene.js). The cliff stands in a canvas of its own before it, and the
// animals are drawn over both. They're there at once; river and cliff need some seconds on the
// graphics card first, and until then `still.webp` stands in for them.
"use strict";
window.IDEA = (() => {
  const WL = 353, CX = 470, LIP = 98, TAU = Math.PI * 2;      // waterline, middle of the fall, its upper edge
  const VX = 280, VY = 24, VW = 380, VH = 520;                // where the cliff's own canvas lies
  const clamp = (x, a = 0, b = 1) => x < a ? a : x > b ? b : x, mix = (a, b, k) => a + (b - a) * k;
  const ease = (a, b, x) => { x = clamp((x - a) / (b - a)); return x * x * (3 - 2 * x); };
  let seed = 7;
  const rnd = (a = 0, b = 1) => { seed = (seed * 16807) % 2147483647; return a + (b - a) * seed / 2147483647; };
  const rgba = (h, al) => { const n = parseInt(h.slice(1), 16); return `rgba(${n >> 16},${n >> 8 & 255},${n & 255},${al})`; };

  // rock: shade, stone, edge / fall: depth, foam / mist / lit: the water the carp has passed
  // dragon d: shade, body, light, ink, mane, mane light, horn, glow
  const WEAR = {
    keiryu: { rock: ["#040f15", "#12323c", "#3f7480"], fall: ["#1d5563", "#d9f4f4"], mist: "#24505c", lit: "#ffe2a0", d: ["#0c4254", "#2b94b0", "#e9ffff", "#04202b", "#7fdde6", "#f4ffff", "#f3d68c", "#8ff0ff"] },
    koyo: { hide: 1, rock: ["#1b080b", "#4b2020", "#a8553a"], fall: ["#7a3b30", "#ffe6c8"], mist: "#7a4034", lit: "#ffd070", d: ["#7c2a18", "#e98b45", "#fff3d6", "#2b0c0a", "#ffc27a", "#fff3dc", "#ffe9b0", "#ffb866"] },
    hana: { rock: ["#5d6484", "#98a1bd", "#f2edf6"], fall: ["#9cc0d8", "#ffffff"], mist: "#fbeef1", lit: "#ffa9c2", light: 1, d: ["#2f6d93", "#62a9c9", "#ffffff", "#274a68", "#e27b9f", "#ffdbe6", "#c98a2c", "#ffffff"] },
    yuki: { rock: ["#0b1730", "#33507c", "#d7e6f8"], fall: ["#3c6ba8", "#f2f9ff"], mist: "#6b8dbb", lit: "#8df5c9", d: ["#1c3f7c", "#5f9fea", "#f4fbff", "#081630", "#86f0c6", "#eafff6", "#e9d9a6", "#9fd0ff"] },
    nami: { rock: ["#22395c", "#5b7890", "#e9dfc4"], fall: ["#7fa3b8", "#fbf6e6"], mist: "#f6efdc", lit: "#e9b25a", light: 1, line: 1, d: ["#1d4274", "#3f74aa", "#fbf4e0", "#12203f", "#f7efd9", "#ffffff", "#d19a34", "#fbf4e0"] },
    hotaru: { rock: ["#030c07", "#173b28", "#5d9560"], fall: ["#25583f", "#ecfbd8"], mist: "#2f6045", lit: "#e2ff7c", d: ["#1d5a35", "#78c552", "#faffdc", "#04150a", "#cdf57c", "#fbffe2", "#f5d488", "#d6ff80"] },
    unga: { rock: ["#08050f", "#30224f", "#a763c9"], fall: ["#54317f", "#f3dcff"], mist: "#4b3375", lit: "#7ff3ff", d: ["#5a2086", "#e05aae", "#fff0fb", "#16062a", "#86ecff", "#eefdff", "#ffd27a", "#ff8fd0"] },
    yogan: { rock: ["#0c0404", "#3b1a14", "#b0471f"], fall: ["#8a2a0c", "#ffd58c"], mist: "#5f2a1c", lit: "#fff0a0", d: ["#8a2408", "#ff7a2c", "#fff2c0", "#260703", "#ffb54a", "#fff5cf", "#ffe39a", "#ff9a3c"] },
  };
  let A, g, calm, wear = WEAR.keiryu, mode = "", since = 0, P = 0, t = 0, fallH = 0, flow = 1, rock = 1, rockTo = 1, flash = 0, litK = 1;

  // ---------- paths the creatures follow: the body goes where the head has been ----------
  class Path {
    constructor() { this.x = []; this.y = []; this.l = []; this.next = null; }
    get end() { return this.l[this.l.length - 1]; }
    add(x, y) {
      const n = this.l.length;
      if (!n) { this.x.push(x); this.y.push(y); this.l.push(0); return; }
      const d = Math.hypot(x - this.x[n - 1], y - this.y[n - 1]);
      if (d < .6) return;
      this.x.push(x); this.y.push(y); this.l.push(this.l[n - 1] + d);
    }
    find(u) {
      if (this.next) while (this.end < u + 4) this.next(this);
      let a = 0, b = this.l.length - 1;
      while (b - a > 1) { const m = a + b >> 1; if (this.l[m] > u) b = m; else a = m; }
      return a;
    }
    at(u, o) {
      const i = this.find(u), l = this.l, k = (u - l[i]) / (l[i + 1] - l[i] || 1);
      o.x = mix(this.x[i], this.x[i + 1], k); o.y = mix(this.y[i], this.y[i + 1], k);
      return o;
    }
    /** Keeps only what lies behind `u` (not more than `keep`), so that something new can follow. */
    cut(u, keep) {
      const i = this.find(u), p = this.at(u, {}), from = this.find(Math.max(0, u - keep)), l0 = this.l[from];
      this.x = this.x.slice(from, i + 1); this.y = this.y.slice(from, i + 1); this.l = this.l.slice(from, i + 1).map(v => v - l0);
      this.add(p.x, p.y); this.next = null; return this.end;
    }
    /** Follows the old way on until it heads the right way for a soft turn. */
    onward(u, good) {
      for (let i = 0; i < 140; i++) { const a = this.at(u - 2, {}), b = this.at(u + 2, {}), d = Math.hypot(b.x - a.x, b.y - a.y) || 1; if (good((b.x - a.x) / d, (b.y - a.y) / d, b.x)) break; u += 6; }
      return u;
    }
    /** A soft curve from the end to x, y, arriving with the direction dx, dy. */
    curve(x, y, dx, dy, pull0, pull1) {
      const n = this.l.length - 1, j = Math.max(0, n - 4), x0 = this.x[n], y0 = this.y[n];
      const tx = x0 - this.x[j], ty = y0 - this.y[j], d = Math.hypot(tx, ty) || 1, e = Math.hypot(dx, dy) || 1;
      const x1 = x0 + tx / d * pull0, y1 = y0 + ty / d * pull0, x2 = x - dx / e * pull1, y2 = y - dy / e * pull1;
      for (let i = 1; i <= 80; i++) { const k = i / 80, m = 1 - k; this.add(m * m * m * x0 + 3 * m * m * k * x1 + 3 * m * k * k * x2 + k * k * k * x, m * m * m * y0 + 3 * m * m * k * y1 + 3 * m * k * k * y2 + k * k * k * y); }
    }
    through(ps) {
      const n = this.l.length - 1, q = [[this.x[Math.max(0, n - 12)], this.y[Math.max(0, n - 12)]], [this.x[n], this.y[n]], ...ps];
      for (let i = 1; i < q.length - 2; i++) for (let j = 1; j <= 30; j++) {
        const k = j / 30, a = q[i - 1], b = q[i], c = q[i + 1], d = q[i + 2], f = m => .5 * (2 * b[m] + (c[m] - a[m]) * k + (2 * a[m] - 5 * b[m] + 4 * c[m] - d[m]) * k * k + (3 * b[m] - a[m] - 3 * c[m] + d[m]) * k * k * k);
        this.add(f(0), f(1));
      }
    }
  }
  // The carp's world is one sheet of water: y > 0 lies flat in front of us, y < 0 stands up as the fall.
  const FLAT = .5, foldY = y => y > 0 ? WL + y * FLAT : WL + y;
  const koi = { path: null, u: 0, v: 46, size: 1, al: 1, lift: 0, swim: 0, shine: 0, climb: false };
  const dra = { path: null, u: 0, v: 60, len: 560, al: 0, enter: 1e9, swim: 0, grow: 1, hot: 0 };
  const POND = { x: 618, y: 146, rx: 122, ry: 92 }, SKY = { x: 664, y: 152, rx: 126, ry: 86 };
  const pond = (path, th) => { let a = th; path.next = p => { a += .03; p.add(POND.x + Math.cos(a) * POND.rx, POND.y + Math.sin(a) * POND.ry); }; };
  const sky = (path, th) => { // against the clock: over the moon to the left, under it to the right
    let a = th; path.next = p => { a -= .02; const r = 1 + Math.min(1, (th - a) / 1.5) * (.05 * Math.sin(a * 3 + 1) + .04 * Math.sin(a * .7)); p.add(SKY.x + Math.cos(a) * SKY.rx * r, SKY.y + Math.sin(a) * SKY.ry * r); };
  };

  // ---------- drops and rings ----------
  const MAX = 420, dr = Array.from({ length: MAX }, () => ({ t: 9, life: 1, x: 0, y: 0, vx: 0, vy: 0, s: 1, g: 1, hot: 0 })); let di = 0;
  function spray(x, y, vx, vy, s, life, hot = 0, grav = 420) { const d = dr[di = (di + 1) % MAX]; d.x = x; d.y = y; d.vx = vx; d.vy = vy; d.s = s; d.t = 0; d.life = life; d.hot = hot; d.g = grav; }
  function drops(dt) {
    const w = wear, col = [w.light ? "#ffffff" : w.fall[1], w.light ? w.d[1] : w.d[7]];
    for (let hot = 0; hot < 2; hot++) for (let b = 1; b <= 3; b++) {
      g.beginPath();
      for (const d of dr) {
        if (d.t >= d.life || d.hot !== hot) continue;
        const f = 1 - d.t / d.life; if (Math.ceil(f * 3) !== b) continue;
        const l = .018, r = d.s * (.5 + .5 * f), q = Math.hypot(d.vx, d.vy) || 1, nx = -d.vy / q * r, ny = d.vx / q * r;
        g.moveTo(d.x + nx, d.y + ny); g.lineTo(d.x - d.vx * l - d.vx / q * r, d.y - d.vy * l - d.vy / q * r); g.lineTo(d.x - nx, d.y - ny);
        g.arc(d.x, d.y, r, Math.atan2(-ny, -nx), Math.atan2(ny, nx), false);
      }
      g.fillStyle = rgba(col[hot], .28 * b); g.fill();
      if (w.line) { g.lineWidth = .7; g.strokeStyle = rgba(w.d[3], .3 * b); g.stroke(); }
    }
    for (const d of dr) if (d.t < d.life) { d.t += dt; d.vy += d.g * dt; d.x += d.vx * dt; d.y += d.vy * dt; }
  }
  const rings = [];
  const ring = (x, y, size, life, width = 1.4) => { rings.push({ x, y, size, life, t: 0, width }); if (rings.length > 24) rings.shift(); };
  function ripples(dt) {
    for (let i = rings.length - 1; i >= 0; i--) {
      const r = rings[i]; r.t += dt; const k = r.t / r.life; if (k >= 1) { rings.splice(i, 1); continue; }
      const s = r.size * (1 - (1 - k) * (1 - k)), al = Math.min(1, k * 8) * (1 - k);
      g.lineWidth = r.width * 2.2; g.strokeStyle = rgba(wear.rock[0], al * .2); g.beginPath(); g.ellipse(r.x, r.y + 2.5, s * .97, s * .26, 0, 0, TAU); g.stroke();
      g.lineWidth = r.width * (1 - k * .4); g.strokeStyle = rgba(wear.line ? wear.d[3] : wear.light ? "#ffffff" : wear.fall[1], al * .8);
      g.beginPath(); g.ellipse(r.x, r.y, s, s * .27, 0, 0, TAU); g.stroke();
    }
  }

  // ---------- shapes ----------
  const table = (xs, ys) => s => { let i = 1; while (i < xs.length - 1 && xs[i] < s) i++; const k = clamp((s - xs[i - 1]) / (xs[i] - xs[i - 1])), m = k * k * (3 - 2 * k); return ys[i - 1] + (ys[i] - ys[i - 1]) * m; };
  /** Goes on softly through points [x,y,...]. */
  function soft(p, from = 0) { for (let i = from; i < p.length - 2; i += 2) g.quadraticCurveTo(p[i], p[i + 1], (p[i] + p[i + 2]) / 2, (p[i + 1] + p[i + 3]) / 2); g.lineTo(p[p.length - 2], p[p.length - 1]); }
  /** A brush stroke through points: thick at the root, thin at the end. */
  function brush(p, w0, w1 = 0, belly = 0) {
    const n = p.length / 2, L = [], R = [];
    for (let i = 0; i < n; i++) {
      const a = Math.max(0, i - 1) * 2, b = Math.min(n - 1, i + 1) * 2, dx = p[b] - p[a], dy = p[b + 1] - p[a + 1], d = Math.hypot(dx, dy) || 1, k = i / (n - 1);
      const w = mix(w0, w1, k) + belly * Math.sin(k * Math.PI);
      L.push(p[i * 2] + dy / d * w, p[i * 2 + 1] - dx / d * w); R.unshift(p[i * 2] - dy / d * w, p[i * 2 + 1] + dx / d * w);
    }
    g.moveTo(L[0], L[1]); soft(L, 2); g.lineTo(R[0], R[1]); soft(R, 2); g.closePath();
  }

  // ---------- the carp, seen from above ----------
  const KN = 64, kx = new Float32Array(KN), ky = new Float32Array(KN), wx = new Float32Array(KN), wy = new Float32Array(KN), knx = new Float32Array(KN), kny = new Float32Array(KN), tmp = {}, TAIL = 1.5;
  const kw = table([0, .015, .05, .11, .2, .32, .45, .6, .75, .88, 1, 1.5], [.012, .032, .058, .082, .101, .108, .102, .080, .052, .031, .023, .01]);
  const PATCH = [[.045, .155, -.055, .062], [.27, .44, -.09, .075], [.55, .70, -.06, .085], [.83, .95, -.05, .04]];
  const X = (s, a) => { const q = clamp(s / TAIL * (KN - 1), 0, KN - 1.001), i = q | 0, k = q - i; return mix(kx[i], kx[i + 1], k) + mix(knx[i], knx[i + 1], k) * a; };
  const Y = (s, a) => { const q = clamp(s / TAIL * (KN - 1), 0, KN - 1.001), i = q | 0, k = q - i; return mix(ky[i], ky[i + 1], k) + mix(kny[i], kny[i + 1], k) * a; };
  const strip = (s0, s1, lo, hi, n = 34) => { for (let i = 0; i <= n; i++) { const s = mix(s0, s1, i / n), a = hi(s); i ? g.lineTo(X(s, a), Y(s, a)) : g.moveTo(X(s, a), Y(s, a)); } for (let i = n; i >= 0; i--) { const s = mix(s0, s1, i / n), a = lo(s); g.lineTo(X(s, a), Y(s, a)); } g.closePath(); };
  const kbody = k => strip(0, 1, s => -kw(s) * k, s => kw(s) * k, 46);
  function fish(dt) {
    if (koi.al <= .01) return;
    const L = 154 * koi.size, o = koi, w = wear; o.swim += dt * (calm ? 0 : 2.4 + o.v * .035);
    for (let i = 0; i < KN; i++) { o.path.at(Math.max(0, o.u - i / (KN - 1) * TAIL * L), tmp); kx[i] = tmp.x; ky[i] = tmp.y; }
    for (let i = 0; i < KN; i++) {
      const s = i / (KN - 1) * TAIL, a = Math.max(0, i - 2), b = Math.min(KN - 1, i + 2), dx = kx[a] - kx[b], dy = ky[a] - ky[b], d = Math.hypot(dx, dy) || 1;
      const off = L * (.010 + .058 * s * s) * Math.sin(s * 5.2 - o.swim * 2);
      wx[i] = kx[i] + dy / d * off; wy[i] = ky[i] - dx / d * off;
    }
    for (let i = 0; i < KN; i++) {
      const a = Math.max(0, i - 1), b = Math.min(KN - 1, i + 1), dx = wx[a] - wx[b], dy = wy[a] - wy[b], d = Math.hypot(dx, dy) || 1, f = mix(.62, 1, ease(34, -14, wy[i]));
      knx[i] = dy / d * L; kny[i] = -dx / d * L * f;
    }
    for (let i = 0; i < KN; i++) { kx[i] = wx[i]; ky[i] = foldY(wy[i]) - o.lift * 10; }
    const white = "#fffaf2", red = w.line ? "#c8321f" : "#ee4a26", deepRed = "#b5240f", ink = w.line ? w.d[3] : w.light ? "#6b4a55" : "#24303a", sh = w.light ? "#c9b7bd" : "#8fa5ad";
    g.save(); g.globalAlpha = o.al; g.lineJoin = g.lineCap = "round";
    // its shadow, further away the higher it jumps
    g.save(); g.translate(4 + o.lift * 16, (o.climb ? 5 : 11) + o.lift * 30); g.fillStyle = rgba(w.rock[0], o.climb ? .2 : w.light ? .17 : .34); g.beginPath(); kbody(1.02); if (!o.climb) strip(1, 1.42, s => -(.03 + (s - 1) * .2), s => .03 + (s - 1) * .2, 8); g.fill(); g.restore();
    if (o.shine > .01) { const sx = X(.35, 0), sy = Y(.35, 0), r = L * (.75 + .35 * o.shine), q = g.createRadialGradient(sx, sy, 4, sx, sy, r); q.addColorStop(0, rgba(w.lit, .8 * o.shine)); q.addColorStop(.4, rgba(w.lit, .32 * o.shine)); q.addColorStop(1, rgba(w.lit, 0)); g.fillStyle = q; g.fillRect(sx - r, sy - r, r * 2, r * 2); }
    if (o.climb) for (let k = 0; k < 4; k++) for (const side of [-1, 1]) { // the water parts before it
      const pts = [], e = .30 + k * .08 + .05 * Math.sin(o.swim * 3 + k * 2 + side); for (let i = 0; i <= 8; i++) { const m = i / 8, s = -.045 + k * .03 + m * e, a = side * ((.035 + k * .02) + (.13 + .025 * k) * Math.sqrt(m) + .012 * Math.sin(m * 9 - o.swim * 6 + k * 2)); pts.push(X(Math.max(0, s), a), Y(Math.max(0, s), a) - Math.min(0, s) * -L); }
      g.beginPath(); brush(pts, L * .004, .2, L * (.010 - k * .0015)); g.fillStyle = rgba(w.light ? "#ffffff" : w.fall[1], .62 - k * .11); g.fill(); if (w.line) { g.lineWidth = .8; g.strokeStyle = rgba(ink, .7); g.stroke(); }
    }
    // the tail: two long veils, each laid over itself
    const wave = (s, ph) => .085 * (s - 1) * Math.sin(s * 9 - o.swim * 2 + ph);
    for (let lay = 0; lay < 2; lay++) for (const side of [-1, 1]) {
      const long = lay ? .42 : .52, wide = lay ? .125 : .165, nk = lay ? .74 : .56, pts = [], inn = [];
      for (let i = 0; i <= 10; i++) { const k = i / 10, s = .975 + long * k, a = side * (.018 + wide * Math.pow(k, .8) * (1 - .18 * k * k)) + wave(s, side + lay); pts.push(X(s, a), Y(s, a)); }
      for (let i = 10; i >= 0; i--) { const k = i / 10, s = .975 + long * k, a = side * (k < nk ? -.012 : -.012 + (wide * .80 + .012) * Math.pow((k - nk) / (1 - nk), 1.15)) + wave(s, side + lay); inn.push(X(s, a), Y(s, a)); }
      const q = g.createLinearGradient(X(1, 0), Y(1, 0), X(1.42, side * wide), Y(1.42, side * wide)); q.addColorStop(0, rgba(lay ? red : white, .9)); q.addColorStop(.35, rgba(white, .72)); q.addColorStop(1, rgba(white, w.line ? .65 : .2));
      g.fillStyle = q; g.beginPath(); g.moveTo(pts[0], pts[1]); soft(pts, 2); soft(inn, 0); g.closePath(); g.fill();
      g.lineWidth = w.line ? 1 : .5; g.strokeStyle = rgba(ink, w.line ? .8 : .28); g.stroke();
      g.beginPath(); for (let r = 1; r < 6; r++) { const c = r / 6; for (let i = 0; i <= 6; i++) { const k = i / 6, s = .99 + long * (.60 + .36 * c) * k, a = side * (.006 + .012 * c + wide * (.12 + .80 * c) * Math.pow(k, .9) * (1 - .15 * k)) + wave(s, side + lay); i ? g.lineTo(X(s, a), Y(s, a)) : g.moveTo(X(s, a), Y(s, a)); } }
      g.lineWidth = .55; g.strokeStyle = rgba(lay ? white : deepRed, lay ? .5 : .22); g.stroke();
    }
    // paired fins: fans that open and close
    const fan = (s0, a0, len, open, spread, side) => {
      const n = 9, rx = X(s0, side * a0), ry = Y(s0, side * a0), ex = [];
      for (let i = 0; i <= n; i++) { const k = i / n, an = open + spread * (k - .5), l = len * (.72 + .42 * Math.sin(Math.PI * Math.pow(1 - k, .8))) * (i % 2 ? 1 : .965), s = s0 + Math.cos(an) * l, a = side * (a0 + Math.sin(an) * l); ex.push(X(s, a), Y(s, a)); }
      const m = n + 1 >> 1, q = g.createRadialGradient(rx, ry, 1, rx, ry, Math.hypot(ex[m * 2] - rx, ex[m * 2 + 1] - ry) + 3); q.addColorStop(0, rgba(red, .85)); q.addColorStop(.30, rgba(white, .82)); q.addColorStop(1, rgba(white, w.line ? .7 : .34));
      g.fillStyle = q; g.beginPath(); g.moveTo(rx, ry); g.lineTo(ex[0], ex[1]); soft(ex, 2); g.closePath(); g.fill(); g.lineWidth = w.line ? 1 : .5; g.strokeStyle = rgba(ink, w.line ? .8 : .3); g.stroke();
      g.beginPath(); for (let i = 1; i < n; i++) { g.moveTo(rx, ry); g.lineTo(mix(rx, ex[i * 2], .93), mix(ry, ex[i * 2 + 1], .93)); } g.lineWidth = .5; g.strokeStyle = rgba(ink, .25); g.stroke();
    };
    const beat = Math.sin(o.swim * 1.25), b2 = Math.sin(o.swim * 1.25 + 1.1);
    for (const side of [-1, 1]) { fan(.61, .066, .12, .55 + .10 * b2 * side, .75, side); fan(.215, .088, .215, .88 + .20 * beat + .05 * side, 1.0, side); }
    // the body: shade first, then the light from outside in
    g.beginPath(); kbody(1); g.fillStyle = sh; g.fill();
    g.save(); g.clip();
    for (const [k, al] of [[.93, .42], [.82, .5], [.66, .65]]) { g.beginPath(); strip(0, 1, s => -kw(s) * k - .004, s => kw(s) * k - .004, 30); g.fillStyle = rgba(white, al); g.fill(); }
    PATCH.forEach(([s0, s1, a0, a1], j) => {
      for (let lay = 0; lay < 2; lay++) {
        const pts = [], cs = (s0 + s1) / 2, ca = (a0 + a1) / 2, rs = (s1 - s0) / 2, ra = (a1 - a0) / 2 * 1.15;
        for (let i = 0; i <= 22; i++) { const an = i / 22 * TAU, r = (1 + .16 * Math.sin(an * 3 + j * 2) + .09 * Math.sin(an * 5 + j)) * (lay ? .86 : 1.04), s = cs + Math.cos(an) * rs * r, a = ca + Math.sin(an) * ra * r; pts.push(X(s, a), Y(s, a)); }
        g.beginPath(); g.moveTo(pts[0], pts[1]); soft(pts, 2); g.closePath(); g.fillStyle = rgba(red, lay ? .85 : .55); g.fill();
      }
    });
    // two touches of ink
    for (const [s, a, r] of [[.49, -.055, .016], [.755, .020, .013]]) { g.beginPath(); for (let i = 0; i <= 12; i++) { const an = i / 12 * TAU, q = r * (1 + .25 * Math.sin(an * 3)), ss = s + Math.cos(an) * q * 1.7, aa = a + Math.sin(an) * q; i ? g.lineTo(X(ss, aa), Y(ss, aa)) : g.moveTo(X(ss, aa), Y(ss, aa)); } g.fillStyle = rgba("#1d2126", .78); g.fill(); }
    if (o.size > .4) { // scales
      g.beginPath();
      for (let r = 0; r < 25; r++) { const s = .205 + r * .0305, m = kw(s); for (let c = -4; c <= 4; c++) { const a = (c + (r & 1 ? .5 : 0)) * .0262; if (Math.abs(a) > m * .97) continue; const h = .0125; g.moveTo(X(s, a - h), Y(s, a - h)); g.quadraticCurveTo(X(s + .036, a), Y(s + .036, a), X(s, a + h), Y(s, a + h)); } }
      g.lineWidth = .55; g.strokeStyle = rgba(w.line ? w.d[3] : "#5d1d10", .30); g.stroke();
    }
    // shade on one side, light on the back
    g.beginPath(); strip(.02, 1, s => -kw(s) * 1.1, s => -kw(s) * .62, 26); g.fillStyle = rgba(w.light ? "#5a3f55" : w.rock[0], .20); g.fill();
    g.beginPath(); strip(.10, .86, s => kw(s) * (.40 - .10 * Math.sin((s - .1) / .76 * Math.PI)), s => kw(s) * (.40 + .13 * Math.sin((s - .1) / .76 * Math.PI)), 24); g.fillStyle = "rgba(255,255,255,.55)"; g.fill();
    g.beginPath(); for (const side of [-1, 1]) { g.moveTo(X(.16, side * .022), Y(.16, side * .022)); g.quadraticCurveTo(X(.215, side * .055), Y(.215, side * .055), X(.165, side * .097), Y(.165, side * .097)); } g.lineWidth = .9; g.strokeStyle = rgba(ink, .42); g.stroke();
    g.restore();
    g.beginPath(); kbody(1); g.lineWidth = w.line ? 1.5 : .8; g.strokeStyle = rgba(ink, w.line ? .95 : .45); g.stroke();
    { // the fin on the back, leaning with the stroke
      const pts = [], k2 = []; for (let i = 0; i <= 9; i++) { const k = i / 9, s = .30 + .34 * k, a = .016 * Math.sin(s * 6 - o.swim * 2) - .034 * Math.sin(Math.PI * Math.pow(k, .6)); pts.push(X(s + .03 * k, a), Y(s + .03 * k, a)); k2.push(X(s, .004), Y(s, .004)); }
      g.beginPath(); g.moveTo(k2[0], k2[1]); soft(pts, 0); for (let i = 9; i >= 0; i--) g.lineTo(k2[i * 2], k2[i * 2 + 1]); g.closePath(); g.fillStyle = rgba(white, .62); g.fill(); g.lineWidth = .6; g.strokeStyle = rgba(ink, .4); g.stroke();
      g.beginPath(); for (let i = 1; i < 9; i++) { g.moveTo(k2[i * 2], k2[i * 2 + 1]); g.lineTo(pts[i * 2], pts[i * 2 + 1]); } g.lineWidth = .5; g.strokeStyle = rgba(deepRed, .45); g.stroke();
    }
    for (const side of [-1, 1]) { // eyes, barbels, nostrils
      const ex = X(.083, side * .062), ey = Y(.083, side * .062), r = L * .0145;
      g.fillStyle = "#f2d9a0"; g.beginPath(); g.arc(ex, ey, r * 1.25, 0, TAU); g.fill(); g.lineWidth = .6; g.strokeStyle = rgba(ink, .7); g.stroke();
      g.fillStyle = "#0c0f12"; g.beginPath(); g.arc(ex, ey, r * .85, 0, TAU); g.fill(); g.fillStyle = "#fff"; g.beginPath(); g.arc(ex - r * .25, ey - r * .35, r * .3, 0, TAU); g.fill();
      g.beginPath(); g.moveTo(X(.018, side * .03), Y(.018, side * .03)); g.quadraticCurveTo(X(.004, side * .07), Y(.004, side * .07), X(.04 + .008 * beat, side * .095), Y(.04 + .008 * beat, side * .095)); g.lineWidth = L * .008; g.strokeStyle = rgba(w.line ? ink : white, .9); g.stroke();
      g.fillStyle = rgba(ink, .55); g.beginPath(); g.arc(X(.036, side * .020), Y(.036, side * .020), L * .0045, 0, TAU); g.fill();
    }
    if (!o.climb && !w.line) { g.beginPath(); kbody(1); g.fillStyle = rgba(w.light ? "#8fb7cf" : w.fall[0], .16); g.fill(); } // a film of water over it
    g.restore();
  }

  // ---------- the dragon ----------
  // Its body is a tube that turns so that the back is always up: bc is how much of its side we see, bv how much of its back.
  const DN = 110, F32 = () => new Float32Array(DN), bx = F32(), by = F32(), ox = F32(), oy = F32(), nx = F32(), ny = F32(), tx = F32(), ty = F32(), bc = F32(), bv = F32(), br = F32();
  const prof = table([0, .05, .14, .32, .5, .7, .86, .96, 1], [.70, .66, .76, 1, .98, .70, .38, .16, .06]);
  const skull = [[-.30, .27, .27, .27], [-.12, .31, .28, .31], [.05, .35, .25, .34], [.18, .38, .19, .34], [.29, .35, .15, .29], [.38, .23, .13, .22], [.55, .165, .12, .185], [.72, .165, .11, .19], [.84, .215, .095, .215], [.94, .205, .08, .20], [1.01, .12, .05, .13], [1.035, .03, .02, .05]];
  const jaw = [[-.04, .02, .02, .05], [.03, .07, .08, .16], [.2, .07, .12, .20], [.42, .05, .09, .155], [.60, .05, .10, .14], [.70, .055, .115, .125], [.77, .05, .10, .09], [.82, .02, .05, .05], [.835, -.01, .01, .01]];
  const MANE = Array.from({ length: 22 }, (_, i) => ({ b: i / 22 * TAU + rnd(-.1, .1), l: rnd(.75, 1.35), ph: rnd(0, 6), w: rnd(.8, 1.3) }));
  const px = (i, a, f = 0) => bx[i] + nx[i] * a + tx[i] * f, py = (i, a, f = 0) => by[i] + ny[i] * a + ty[i] * f;
  function dragon(dt) {
    const o = dra, w = wear, D = w.d; if (o.al <= .01) return;
    const len = o.len * o.grow, R = 13.8 * mix(.75, 1, o.grow), HL = 50 * mix(.72, 1, o.grow); o.swim += dt * (calm ? 0 : 1.5 + o.v * .006);
    let first = 0;
    for (let i = 0; i < DN; i++) { const u = o.u - i / (DN - 1) * len; o.path.at(Math.max(0, u), tmp); ox[i] = tmp.x; oy[i] = tmp.y; if (u >= o.enter) first = i + 1; }
    if (first >= DN - 4) return;
    for (let i = 0; i < DN; i++) { const s = i / (DN - 1), a = Math.max(0, i - 2), b = Math.min(DN - 1, i + 2), dx = ox[a] - ox[b], dy = oy[a] - oy[b], d = Math.hypot(dx, dy) || 1, off = 10 * o.grow * ease(.01, .22, s) * Math.sin(s * 15 - o.swim * 2.1) * (1 + .5 * s); bx[i] = ox[i] + dy / d * off; by[i] = oy[i] - dx / d * off; }
    for (let i = 0; i < DN; i++) {
      const a = Math.max(0, i - 2), b = Math.min(DN - 1, i + 2), dx = bx[a] - bx[b], dy = by[a] - by[b], d = Math.hypot(dx, dy) || 1;
      tx[i] = dx / d; ty[i] = dy / d; nx[i] = dy / d; ny[i] = -dx / d;
      const c = dx / d, v = Math.abs(dy / d) * .42, q = Math.hypot(c, v) || 1; bc[i] = c / q; bv[i] = v / q; br[i] = prof(i / (DN - 1)) * R;
    }
    const headOn = first === 0;
    const tube = k => { g.moveTo(px(first, br[first] * k), py(first, br[first] * k)); for (let i = first + 1; i < DN; i++) g.lineTo(px(i, br[i] * k), py(i, br[i] * k)); for (let i = DN - 1; i >= first; i--) g.lineTo(px(i, -br[i] * k), py(i, -br[i] * k)); g.closePath(); };
    g.save(); g.globalAlpha = o.al; g.lineJoin = g.lineCap = "round";
    if (!w.line) { g.beginPath(); g.moveTo(bx[first], by[first]); for (let i = first + 2; i < DN; i += 2) g.lineTo(bx[i], by[i]); for (const [lw, q] of [[88, .010], [80, .012], [72, .014], [64, .016], [56, .018], [48, .020], [40, .024], [33, .03]]) { g.lineWidth = lw; g.strokeStyle = rgba(D[7], q * (w.light ? 2.2 : 1.3)); g.stroke(); } }
    // a leg: f along the body, dn down from it, out to its side
    const leg = (s, far, fwd) => {
      const i = Math.round(s * (DN - 1)); if (i < first) return;
      const c = bc[i], zs = (c >= 0 ? 1 : -1) * (far ? -1 : 1), sw = Math.sin(o.swim * 1.2 + s * 9 + far) * .12, u = R * 1.06;
      const q = (f, dn, out) => { const a = -dn * c - zs * out * bv[i]; return [px(i, a * u, f * u), py(i, a * u, f * u)]; };
      const p0 = q(.5, .05, .35), p1 = q(-.95 + sw, 1.55, 1.35), p2 = q(fwd + sw * 2, 2.15 + sw, 2.1), seg = [];
      for (let k = 0; k <= 8; k++) { const m = k / 8, n = 1 - m; seg.push(n * n * p0[0] + 2 * n * m * p1[0] + m * m * p2[0], n * n * p0[1] + 2 * n * m * p1[1] + m * m * p2[1]); }
      const skin = far ? D[0] : D[1], line = rgba(D[3], .85); g.lineWidth = w.line ? 1.3 : .8;
      for (let k = 0; k < 4; k++) {
        const an = -.75 + k * .5, cf = Math.cos(an) * (k ? 1 : .8), cd = Math.sin(an) * (k ? 1 : .8), f = fwd + .1 + sw * 2, d = 2.2 + sw;
        const a = q(f, d, 2.2), b = q(f + cf * .65, d + cd * .65 - .06, 2.3), e = q(f + cf * 1.25, d + cd * 1.2 + .30, 2.35);
        g.beginPath(); brush([a[0], a[1], b[0], b[1], e[0], e[1]], u * .20, .15); g.fillStyle = skin; g.fill(); g.strokeStyle = line; g.stroke();
        g.beginPath(); brush([b[0], b[1], mix(b[0], e[0], .6), mix(b[1], e[1], .6) , e[0], e[1]], u * .11, .1); g.fillStyle = D[6]; g.fill();
      }
      const e0 = q(-.35 + sw, 1.35, 1.2), e1 = q(-1.2, 1.35, 1.3), e2 = q(-2.0 + sw, .95 + sw, 1.2); g.beginPath(); brush([e0[0], e0[1], e1[0], e1[1], e2[0], e2[1]], u * .24, .1); g.fillStyle = rgba(far ? D[4] : D[5], far ? .5 : .9); g.fill(); g.lineWidth = .6; g.strokeStyle = line; g.stroke();
      g.beginPath(); brush(seg, u * .66, u * .24, u * .05); g.fillStyle = skin; g.fill(); g.lineWidth = w.line ? 1.3 : .8; g.stroke();
      g.beginPath(); g.arc(p2[0], p2[1], u * .34, 0, TAU); g.fillStyle = skin; g.fill();
      if (far) return;
      g.beginPath(); g.arc(p0[0], p0[1], u * .64, 0, TAU); g.fill(); // grows out of the body
      const sh = seg.map((z, k) => z + (k & 1 ? -u * .12 : u * .08)); g.beginPath(); brush(sh, u * .10, u * .03, u * .22); g.fillStyle = rgba(D[2], .30); g.fill();
      g.beginPath(); for (let k = 2; k < 14; k += 2) { const a = u * mix(.42, .12, k / 16); g.moveTo(seg[k] - a, seg[k + 1] - a * .4); g.quadraticCurveTo(seg[k], seg[k + 1] + a, seg[k] + a, seg[k + 1] - a * .4); } g.lineWidth = .7; g.strokeStyle = rgba(D[3], .5); g.stroke();
    };
    leg(.215, 1, .55); leg(.60, 1, .55);
    const ridge = (k, fill) => { // flames along the back
      g.beginPath();
      for (let i = Math.max(first, 3); i < DN - 5; i += 2) {
        const h = R * (.95 + .22 * Math.sin(i * 1.9)) * (.45 + .55 * br[i] / R) * k, c = bc[i], a0 = br[i] * c * .86, a1 = br[i + 3] * bc[i + 3] * .86, f = Math.sin(o.swim * 3 - i * .5) * 1.4, j = Math.min(DN - 1, i + 4);
        g.moveTo(px(i, a0), py(i, a0)); g.quadraticCurveTo(px(i + 1, a0 + h * .75 * c), py(i + 1, a0 + h * .75 * c), px(j, a0 * .95 + h * c, f), py(j, a0 * .95 + h * c, f)); g.quadraticCurveTo(px(i + 3, a1 + h * .30 * c), py(i + 3, a1 + h * .30 * c), px(i + 3, a1), py(i + 3, a1));
      }
      g.fillStyle = fill; g.fill();
    };
    ridge(1, D[4]); if (w.line) { g.lineWidth = 1; g.strokeStyle = D[3]; g.stroke(); } ridge(.6, rgba(D[5], .75));
    { // the tail ends in a flame of water
      const e = DN - 2; for (let k = 0; k < 7; k++) { const sp = (k - 3) / 3, pts = [], l = 62 * o.grow * (1 - .32 * Math.abs(sp)); for (let j = 0; j <= 7; j++) { const m = j / 7, a = sp * 15 * Math.sin(m * 2.1) + Math.sin(m * 4 - o.swim * 2.4 + k) * 4.5 * m; pts.push(px(e, a, -l * m + 5), py(e, a, -l * m + 5)); } g.beginPath(); brush(pts, 2.6, .1, 1.5); g.fillStyle = rgba(k & 1 ? D[5] : D[4], .82); g.fill(); if (w.line) { g.lineWidth = .9; g.strokeStyle = D[3]; g.stroke(); } }
    }
    const strands = back => {
      if (!headOn) return;
      for (const m of MANE) {
        const sb = Math.sin(m.b), cb = Math.cos(m.b); if ((sb * bv[2] + cb * bc[2] < 0) !== back || sb < -.75) continue;
        const a0 = (sb * bc[2] - cb * bv[2]) * HL * .30, pts = [], l = HL * 1.35 * m.l;
        for (let j = 0; j <= 8; j++) { const k = j / 8, i = Math.min(DN - 1, Math.round(k * l / len * (DN - 1))), a = a0 * (1 + 1.5 * k - .9 * k * k) + bc[2] * HL * .16 * Math.sin(k * 2.4) + Math.sin(k * 5 - o.swim * 2.6 + m.ph) * HL * .085 * k; pts.push(px(i, a, HL * .06 * (1 - k)), py(i, a, HL * .06 * (1 - k))); }
        g.beginPath(); brush(pts, HL * .012, .1, HL * .062 * m.w); g.fillStyle = rgba(m.ph > 3 ? D[5] : D[4], back ? .8 : .92); g.fill(); g.lineWidth = w.line ? .9 : .5; g.strokeStyle = rgba(D[3], w.line ? .9 : .35); g.stroke();
      }
    };
    strands(true);
    g.beginPath(); tube(1); g.fillStyle = D[0]; g.fill(); g.save(); g.clip();
    for (const [k, q] of [[.90, .55], [.74, .6], [.52, .5]]) { g.beginPath(); tube(k); g.fillStyle = rgba(D[1], q); g.fill(); }
    // light from the upper right lies along it
    for (const [wd, q] of [[.42, .28], [.22, .42]]) { g.beginPath(); for (let i = first; i < DN; i++) { const a = (nx[i] * .45 - ny[i] * .85) * br[i] * .48 + br[i] * wd; i > first ? g.lineTo(px(i, a), py(i, a)) : g.moveTo(px(i, a), py(i, a)); } for (let i = DN - 1; i >= first; i--) { const a = (nx[i] * .45 - ny[i] * .85) * br[i] * .48 - br[i] * wd; g.lineTo(px(i, a), py(i, a)); } g.closePath(); g.fillStyle = rgba(D[2], q); g.fill(); }
    { // belly: broad plates, hidden where we look down on the back
      const B = -.42, sB = Math.sin(B), cB = Math.cos(B), sg = i => bc[i] >= 0 ? 1 : -1;
      const a = i => sB * bv[i] + cB * Math.abs(bc[i]) > 0 ? (sB * bc[i] - sg(i) * cB * bv[i]) * br[i] : -sg(i) * br[i];
      for (let i = first; i < DN - 2; i++) {
        if (sg(i) !== sg(i + 1)) continue; const a0 = a(i), a1 = a(i + 1), r0 = -sg(i) * br[i] * 1.05, r1 = -sg(i) * br[i + 1] * 1.05; if (Math.abs(a0 - r0) < br[i] * .1 && Math.abs(a1 - r1) < br[i] * .1) continue;
        g.beginPath(); g.moveTo(px(i, a0, .5), py(i, a0, .5)); g.lineTo(px(i + 1, a1, -.3), py(i + 1, a1, -.3)); g.lineTo(px(i + 1, r1, -.3), py(i + 1, r1, -.3)); g.lineTo(px(i, r0, .5), py(i, r0, .5)); g.closePath(); g.fillStyle = D[2]; g.fill();
        g.beginPath(); g.moveTo(px(i, a0), py(i, a0)); g.quadraticCurveTo(px(i, (a0 + r0) / 2, -2.4), py(i, (a0 + r0) / 2, -2.4), px(i, r0), py(i, r0)); g.moveTo(px(i, a0), py(i, a0)); g.lineTo(px(i + 1, a1), py(i + 1, a1)); g.lineWidth = .8; g.strokeStyle = rgba(D[0], .6); g.stroke();
      }
    }
    g.beginPath(); // scales, only where they face us
    for (let i = first + 1; i < DN - 9; i++) for (let k = 0; k < 8; k++) { const b = -.28 + (k + (i & 1 ? .5 : 0)) * .40, bb = bc[i] >= 0 ? b : Math.PI - b; if (Math.sin(bb) * bv[i] + Math.cos(bb) * bc[i] < .12 || br[i] < 4) continue; const a = (Math.sin(bb) * bc[i] - Math.cos(bb) * bv[i]) * br[i], h = br[i] * .20, f = -len / DN * 1.55; g.moveTo(px(i, a + h), py(i, a + h)); g.quadraticCurveTo(px(i, a, f), py(i, a, f), px(i, a - h), py(i, a - h)); }
    g.lineWidth = .75; g.strokeStyle = rgba(D[3], .52); g.stroke();
    // light that runs through the water it is made of
    for (let i = first; i < DN - 2; i++) { const q = Math.pow(Math.max(0, Math.sin(i * .17 + o.swim * 2.2)), 6) * .42; if (q < .03) continue; g.beginPath(); g.moveTo(px(i, br[i]), py(i, br[i])); g.lineTo(px(i + 1, br[i + 1]), py(i + 1, br[i + 1])); g.lineTo(px(i + 1, -br[i + 1]), py(i + 1, -br[i + 1])); g.lineTo(px(i, -br[i]), py(i, -br[i])); g.fillStyle = rgba(D[2], q); g.fill(); }
    g.restore();
    g.beginPath(); tube(1); g.lineWidth = w.line ? 1.7 : .9; g.strokeStyle = rgba(w.line || w.light ? D[3] : D[2], w.line ? 1 : .62); g.stroke();
    g.beginPath(); for (let i = Math.max(first, 4); i < DN - 5; i += 2) { if (bv[i] < .45) continue; const a = br[i] * bc[i], h = br[i] * .42 * bv[i]; g.moveTo(px(i, a + h), py(i, a + h)); g.quadraticCurveTo(px(i + 1, a), py(i + 1, a), px(i + 3, a * .95), py(i + 3, a * .95)); g.quadraticCurveTo(px(i + 1, a), py(i + 1, a), px(i, a - h), py(i, a - h)); g.closePath(); } g.fillStyle = rgba(D[5], .85); g.fill();
    leg(.215, 0, .75); leg(.60, 0, .30);
    if (headOn) head(HL, D, w, o, strands);
    if (o.hot > .01) { // still more light than dragon
      g.beginPath(); g.moveTo(px(first, 0, HL * .7), py(first, 0, HL * .7)); for (let i = first + 2; i < DN; i += 2) g.lineTo(bx[i], by[i]);
      for (const [lw, q, c] of [[96, .05, w.lit], [78, .07, w.lit], [60, .10, w.lit], [44, .16, w.lit], [30, .30, "#ffffff"], [18, .45, "#ffffff"]]) { g.lineWidth = lw; g.strokeStyle = rgba(c, q * o.hot); g.stroke(); }
    }
    g.restore();
  }
  function head(S, D, w, o, strands) {
    // Built in three dimensions (x forward, y up, z to the side) and turned with the neck, so it can look both ways.
    let dx = tx[1] + tx[4], dy = ty[1] + ty[4]; const d0 = Math.hypot(dx, dy) || 1; dx /= d0; dy /= d0;
    const bx0 = bx[0] + dx * S * .10, by0 = by[0] + dy * S * .10, X0 = dy, Y0 = -dx; let c = dx, v = Math.abs(dy) * .15; { const q = Math.hypot(c, v); c /= q; v /= q; }
    const Z = (y, z) => y * v + z * c, at2 = (x, a) => [bx0 + (dx * x + X0 * a) * S, by0 + (dy * x + Y0 * a) * S], Q = (x, y, z) => at2(x, y * c - z * v);
    const loft = (st, at, grow = 1) => { const hi = [], lo = []; for (const [x, U, Dn, W] of st) { const [cx, cy] = at(x), h = Math.hypot(W * v, (c >= 0 ? U : Dn) * c) * grow, l = Math.hypot(W * v, (c >= 0 ? Dn : U) * c) * grow, a = cy * c, p = at2(cx, a + h), q = at2(cx, a - l); hi.push(p[0], p[1]); lo.unshift(q[0], q[1]); } g.beginPath(); g.moveTo(hi[0], hi[1]); soft(hi, 2); soft(lo, 0); g.closePath(); };
    const ink = rgba(D[3], w.line ? 1 : .8);
    const line = (pts, w0, w1, fill, belly = 0, edge = 0) => { const q = []; for (const p of pts) { const s = Q(p[0], p[1], p[2]); q.push(s[0], s[1]); } g.beginPath(); brush(q, w0 * S, w1 * S, belly * S); g.fillStyle = fill; g.fill(); if (edge) { g.lineWidth = w.line ? 1 : edge; g.strokeStyle = ink; g.stroke(); } };
    const open = .30 + .05 * Math.sin(o.swim * .8), J = x => [.14 + x * Math.cos(open), -.20 - x * Math.sin(open)], s2 = o.swim;
    const horn = z => { line([[-.34, .69, .24 * z], [-.46, .88, .25 * z], [-.50, 1.06, .24 * z]], .038, .004, D[6], 0, .8); line([[.10, .30, .15 * z], [-.06, .50, .19 * z], [-.30, .68, .24 * z], [-.58, .76, .29 * z], [-.90, .92, .33 * z]], .040, .006, D[6], .026, .8); };
    const ear = z => line([[-.08, .24, .30 * z], [-.28, .34, .42 * z], [-.48, .34, .46 * z]], .012, .003, D[1], .062, .7);
    const whisk = z => { const p = []; for (let j = 0; j <= 14; j++) { const k = j / 14; p.push([.90 + .50 * Math.sin(k * 2.2) - 2.5 * k * k, .62 * Math.sin(k * 2.3) + .14 * Math.sin(k * 7 - s2 * 2 + z) * k - .25 * k * k, z * (.20 + .9 * k)]); } line(p, .030, .004, rgba(D[5], .95), 0, .5); };
    const near = c >= 0 ? 1 : -1; // the side of the head that is turned to us
    whisk(-near); horn(-near); ear(-near);
    for (let k = 0; k < 4; k++) { const [jx, jy] = J(.66 - k * .13); line([[jx, jy - .05, 0], [jx - .14, jy - .24, .03 * k], [jx - .34 - .05 * Math.sin(s2 * 2 + k), jy - .36 - .03 * k, 0], [jx - .58, jy - .40 + .06 * Math.sin(s2 * 2.2 + k), 0]], .030, .003, k & 1 ? D[5] : D[4], 0, .5); } // beard
    { const a = Q(.10, -.12, 0), b = Q(.92, -.04, 0), [jx, jy] = J(.74), e = Q(jx, jy + .05, 0); g.beginPath(); g.moveTo(a[0], a[1]); g.lineTo(b[0], b[1]); const i0 = Q(.50, -.22, 0); g.quadraticCurveTo(i0[0], i0[1], e[0], e[1]); g.closePath(); g.fillStyle = "#7a1418"; g.fill(); const t0 = J(.15), t1 = J(.50), t2 = J(.80); line([[t0[0], t0[1] + .09, 0], [t1[0], t1[1] + .12, 0], [t2[0] + .02, t2[1] + .20, 0]], .05, .008, "#ef6a5a"); }
    loft(jaw, J); g.fillStyle = D[0]; g.fill(); g.lineWidth = w.line ? 1.5 : .8; g.strokeStyle = ink; g.stroke(); loft(jaw, x => { const q = J(x); return [q[0] - .01, q[1] + .012]; }, .72); g.fillStyle = rgba(D[1], .85); g.fill(); { const q = []; for (let k = 0; k <= 6; k++) { const m = J(.06 + k * .12); q.push([m[0], m[1] + .015, .13 * near]); } line(q, .030, .026, rgba(D[2], .8)); }
    const tooth = (x, y, z, h, wd) => { const a = Q(x - wd, y, z), b = Q(x + wd, y, z), e = Q(x - wd * .5, y + h, z); g.beginPath(); g.moveTo(a[0], a[1]); g.lineTo(b[0], b[1]); g.lineTo(e[0], e[1]); g.closePath(); g.fillStyle = "#fffaf0"; g.fill(); g.lineWidth = .4; g.strokeStyle = ink; g.stroke(); };
    for (const z of [-near, near]) { tooth(.86, -.06, .14 * z, -.15, .030); for (let k = 0; k < 4; k++) tooth(.74 - k * .11, -.09, .15 * z, -.065, .026); const f = J(.66); tooth(f[0], f[1] + .03, .10 * z, .13, .026); }
    loft(skull, x => [x, 0]); g.fillStyle = D[0]; g.fill(); g.lineWidth = w.line ? 1.7 : 1; g.strokeStyle = ink; g.stroke();
    g.save(); g.clip(); for (const [k, q] of [[.88, .6], [.70, .65], [.45, .5]]) { loft(skull, x => [x, .02], k); g.fillStyle = rgba(D[1], q); g.fill(); }
    line([[-.2, .18, .16 * near], [.1, .28, .20 * near], [.32, .24, .16 * near], [.55, .10, .10 * near], [.85, .13, .10 * near]], .045, .03, rgba(D[2], .45));
    line([[-.05, -.16, .30 * near], [.25, -.11, .24 * near], [.55, -.085, .17 * near], [.9, -.04, .17 * near]], .022, .03, rgba(D[2], .85)); // lip
    g.restore();
    for (const z of [-near, near]) {
      if (Z(.2, .27 * z) < .04) continue;
      g.beginPath(); for (let k = 0; k < 3; k++) { const a = Q(.46 + k * .09, .13, .10 * z), b = Q(.49 + k * .09, .03, .17 * z), e = Q(.45 + k * .09, -.04, .18 * z); g.moveTo(a[0], a[1]); g.quadraticCurveTo(b[0], b[1], e[0], e[1]); } g.lineWidth = .8; g.strokeStyle = rgba(D[3], .55); g.stroke();
      line([[.97, .07, .13 * z], [.90, .12, .15 * z], [.85, .07, .16 * z]], .022, .010, D[3]); // nostril
      const e = Q(.315, .165, .27 * z), f = clamp(Z(.1, .27 * z) * 3.4, .35, 1), r = S * .098; g.save(); g.translate(e[0], e[1]); g.rotate(Math.atan2(dy, dx)); g.scale(1, (c * z * near >= 0 ? 1 : -1) * f);
      if (!w.light) { const q = g.createRadialGradient(0, 0, 0, 0, 0, r * 2.6); q.addColorStop(0, rgba(w.lit, .55)); q.addColorStop(1, rgba(w.lit, 0)); g.fillStyle = q; g.fillRect(-r * 3, -r * 3, r * 6, r * 6); }
      g.beginPath(); g.moveTo(-r * 1.25, r * -.10); g.quadraticCurveTo(-r * .1, -r * 1.15, r * 1.3, r * .30); g.quadraticCurveTo(r * .1, r * .95, -r * 1.25, r * -.10); g.fillStyle = "#fff3c4"; g.fill(); g.lineWidth = 1.1; g.strokeStyle = D[3]; g.stroke();
      g.fillStyle = "#f0a020"; g.beginPath(); g.arc(r * .12, -r * .04, r * .52, 0, TAU); g.fill(); g.fillStyle = "#120608"; g.beginPath(); g.ellipse(r * .14, -r * .04, r * .20, r * .46, 0, 0, TAU); g.fill(); g.fillStyle = "#fff"; g.beginPath(); g.arc(r * .3, -r * .26, r * .15, 0, TAU); g.fill(); g.restore();
      line([[.47, .20, .20 * z], [.34, .30, .26 * z], [.16, .36, .31 * z], [-.04, .47, .36 * z]], .030, .004, D[5], .022, .6); // brow like a flame
      for (let k = 0; k < 3; k++) line([[.10 - k * .10, -.12 + k * .06, .31 * z], [-.12 - k * .1, -.24 + k * .08, .38 * z], [-.38 - k * .12, -.28 + k * .12 + .03 * Math.sin(s2 * 2.4 + k), .40 * z]], .030, .003, k & 1 ? D[4] : D[5], .018, .5);
    }
    strands(false); ear(near); horn(near); whisk(near);
  }

  // ---------- the cliff and its waterfall ----------
  const FRAG = `precision highp float;uniform vec2 R;uniform float T,Flow,Lit,Fade,Line,Light,Glow,LK,Hide;uniform vec3 K0,K1,K2,F0,F1,M,LI;
float hash(vec2 p){p=fract(p*vec2(123.34,456.21));p+=dot(p,p+45.32);return fract(p.x*p.y);}
float noise(vec2 p){vec2 i=floor(p),f=fract(p);f=f*f*(3.-2.*f);return mix(mix(hash(i),hash(i+vec2(1,0)),f.x),mix(hash(i+vec2(0,1)),hash(i+vec2(1,1)),f.x),f.y);}
float fbm(vec2 p){float a=.5,s=0.;for(int i=0;i<4;i++){s+=a*noise(p);p=p*2.03+17.;a*=.5;}return s;}
float peak(float X){float l=X+72.,r=X-74.;
 float hl=292.-(l<0.?pow(-l,1.50)*mix(.36,.165,Hide):pow(l,2.)*.085),hr=258.-(r>0.?pow(r,1.42)*.46:pow(-r,2.)*.085);
 return max(hl,hr)+34.*(fbm(vec2(X*.045+3.,2.))-.47)+9.*(noise(vec2(X*.21,5.))-.5);}
void main(){vec2 q=gl_FragCoord.xy/R;float X=q.x*${VW}.+(${VX - CX}.),Y=(${WL - VY - VH}.)+q.y*${VH}.;
 float al=1.,Y0=Y,X1=X;
 if(Y<0.){float dep=-Y,z=1./(dep*.06+1.);X+=(fbm(vec2(X*.02*z+2.,dep*.30-T*.9))-.47)*(6.+dep*.16);Y=max(dep*1.02+(fbm(vec2(X*.02,dep*.22+T*.7))-.47)*10.,0.);al=(1.-Line)*(.60*exp(-dep/78.)+.36*exp(-dep/9.));al=mix(al,.97,Hide);}
 float gap0=33.+15.*(1.-Y/255.),nb=abs(X+5.*sin(Y*.020+.6))-gap0;float h=max(peak(X),266.+10.*noise(vec2(X*.13,9.))-pow(max(abs(X)-52.,0.)*.12,3.));
 // firs on the shoulders
 float tx=X/8.5,ti=floor(tx),tf=abs(fract(tx)-.5),th=(8.+15.*hash(vec2(ti,3.)))*step(.42,hash(vec2(ti,8.)))*smoothstep(38.,60.,abs(X));
 float ht=h+th*max(0.,1.-tf*2.7)-1.;
 vec2 w=vec2(fbm(vec2(X*.018,Y*.018)),fbm(vec2(X*.02+9.,Y*.014)));
 vec2 k=vec2(X*.040+w.x*2.2,Y*.013+w.y*1.6);float a=fbm(k),b=fbm(k+vec2(.34,.05));
 float face=clamp(.46+(b-a)*3.4,0.,1.),cut=smoothstep(.10,.0,abs(fbm(vec2(X*.075+w.y*3.,Y*.020))-.47));
 float tone=face*.85+.18*(a-.5)-.27*cut;tone+=.42*smoothstep(26.,0.,h-Y)*step(Y,h);
 tone*=mix(.55,1.,smoothstep(0.,260.,Y));
 if(Line>.5)tone=floor(tone*4.+.5)/4.;
 tone-=.30*smoothstep(16.,0.,nb)*step(-4.,nb);vec3 c=mix(K0,K1,smoothstep(.0,.55,tone));c=mix(c,K2,smoothstep(.50,1.05,tone)*.80);
 c=mix(c,K0,step(h+1.,Y)*.95);
 float ca=smoothstep(1.2,-1.2,Y-ht);
 // the two rocks stand before the wall the water comes from
 float gap=33.+15.*(1.-Y/255.)+7.*(fbm(vec2(Y*.035,4.))-.47)+3.*(noise(vec2(Y*.16,1.))-.5);
 float xx=X+5.*sin(Y*.020+.6),inside=gap-abs(xx),lip=253.-xx*xx*.006+3.*noise(vec2(X*.1,T*.8));
 ca=mix(ca,0.,smoothstep(0.,2.,inside)*smoothstep(-1.,1.,Y-lip));
 // mist that cuts the rock like in a painting
 float mi=smoothstep(.40,.72,fbm(vec2(X*.011-T*.035,Y*.034+3.)))*.62*smoothstep(230.,90.,Y)+smoothstep(62.,0.,Y)*.75;
 c=mix(c,M,clamp(mi,0.,1.)*mix(.75,.55,Line));
 ca*=1.-smoothstep(105.,10.,Y)*smoothstep(70.,165.,abs(X))*(1.-Line)*(1.-.8*Hide);
 if(Line>.5)c=mix(c,K0*.5,smoothstep(2.2,1.,abs(ht-Y)));
 // the water
 float s1=fbm(vec2(xx*.115+fbm(vec2(xx*.05,Y*.01+T*.7))*1.2,Y*.0105+T*1.55)),s2=fbm(vec2(xx*.36,Y*.016+T*2.3));
 float st=s1*.66+s2*.50,kf=smoothstep(.34,.74,st);if(Line>.5)kf=smoothstep(.49,.52,st)*.8+.15;
 vec3 fc=mix(F0,F1,kf);fc=mix(fc,F1,smoothstep(26.,0.,lip-Y)*.55);fc*=1.-.28*(1.-Line)*smoothstep(13.,0.,inside);
 float lit=smoothstep(Lit+16.,Lit-10.,Y)*step(.5,Lit);vec3 dim=fc*mix(1.,mix(.66,.90,Light),step(.5,Lit)*LK);fc=mix(dim,mix(fc,LI,.14+.56*kf),lit*LK);
 fc+=LI*Glow*exp(-abs(Y-250.)/40.)*.5;
 float thin=smoothstep(1.-Flow-.02,1.-Flow+.30,.30+.72*st*Flow+.35*Flow);
 float fm=smoothstep(0.,3.5,inside)*smoothstep(1.5,-1.5,Y-lip)*mix(1.,thin,step(Flow,.99))*smoothstep(0.,.06,Flow);
 c=mix(c,fc,fm*.97);ca=max(ca,fm);
 if(Line>.5)c=mix(c,K0*.5,smoothstep(1.6,.6,abs(inside-1.))*step(Y,lip));
 // foam and spray where it lands
 float pf=fbm(vec2(X*.045,Y*.055-T*.55)),pd=exp(-pow(abs(X)/66.,2.)-pow(Y/30.,2.)*(1.-.4*pf)),fo=smoothstep(.16,.62,pd*(.42+1.05*pf))*Flow;if(Line>.5)fo=smoothstep(.40,.43,pd*(.42+1.05*pf))*Flow;
 c=mix(c,mix(M,F1,.72),fo*.92);ca=max(ca,fo*.92);
 float e=al*ca*Fade*smoothstep(0.,.05,q.x)*smoothstep(1.,.95,q.x)*smoothstep(0.,mix(.1,.012,Hide),q.y);
 if(Line>.5){ // a printed bank of foam where the rock stands in the sea
  float en=1.-pow(abs(X1+2.)/176.,4.),up=(9.+9.*abs(sin(X1*.062+.4))+20.*fbm(vec2(X1*.035,T*.22)))*en,dn=(4.+6.*abs(sin(X1*.085+T*.15)))*en,sd=min(up-Y0,Y0+dn);
  float bk=smoothstep(0.,1.2,sd)*step(0.,en);vec3 bc=mix(K0*.5,mix(F1,F0,.55*smoothstep(.52,.54,fbm(vec2(X1*.03-T*.2,Y0*.16)))*step(4.,sd)),smoothstep(1.,2.4,sd));
  c=mix(c,bc,bk);e=mix(e,Fade,bk);}
 gl_FragColor=vec4(c*e,e);}`;
  let cv, gl, loc = null, waiting = false;
  async function cliff() {
    loc = null; if (!gl) return;
    const p = await A.Scene.build(gl, FRAG), l = {}; gl.useProgram(p);
    for (const k of ["R", "T", "Flow", "Lit", "Fade", "Line", "Light", "Glow", "LK", "Hide", "K0", "K1", "K2", "F0", "F1", "M", "LI"]) l[k] = gl.getUniformLocation(p, k);
    gl.viewport(0, 0, cv.width, cv.height); loc = l; paintCliff();
  }
  function rise() {
    cv = document.createElement("canvas"); cv.id = "cliff"; const q = Math.min(1.5, A.dpr); cv.width = VW * q; cv.height = VH * q;
    cv.style.cssText = `left:${VX}px;top:${VY}px;width:${VW}px;height:${VH}px`; A.win.append(cv);
    gl = cv.getContext("webgl", { alpha: true, premultipliedAlpha: true, antialias: false, preserveDrawingBuffer: true, powerPreference: "low-power" });
    const go = () => cliff().catch(e => console.error(e));
    cv.addEventListener("webglcontextlost", e => { e.preventDefault(); loc = null; }); cv.addEventListener("webglcontextrestored", go);
    return go();
  }
  function paintCliff() {
    waiting = false; if (!loc) return; const f = (k, v) => gl.uniform1f(loc[k], v), c = (k, h) => { const n = parseInt(h.slice(1), 16); gl.uniform3f(loc[k], (n >> 16) / 255, (n >> 8 & 255) / 255, (n & 255) / 255); };
    gl.uniform2f(loc.R, cv.width, cv.height); f("T", t); f("Flow", flow); f("Lit", fallH); f("Fade", rock); f("Line", wear.line ? 1 : 0); f("Light", wear.light ? 1 : 0); f("Glow", flash); f("LK", litK); f("Hide", wear.hide || 0);
    c("K0", wear.rock[0]); c("K1", wear.rock[1]); c("K2", wear.rock[2]); c("F0", wear.fall[0]); c("F1", wear.fall[1]); c("M", wear.mist); c("LI", wear.lit);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
  }

  // ---------- the story ----------
  const LEAPS = [.34, .58, .82], DIVE = [612, 396]; let uBase = 0, pBase = .13, uTop = 0, u0 = 0, uDive = 0, uStart = 0, dived = false, leap = -1, ringWait = 0;
  const jump = p => { let j = 0; for (const c of LEAPS) { const d = (p - c) / .055; if (Math.abs(d) < 1) j = Math.max(j, Math.pow(Math.cos(d * Math.PI / 2), 1.3)); } return j; };
  const climbAt = p => { let q = p; for (const c of LEAPS) q += .016 * Math.sin(clamp((p - c) / .10, -1, 1) * Math.PI); return q; };
  const burst = (n, x, y, wide, v0, v1, s1, grav) => { for (let i = 0; i < n; i++) { const an = -Math.PI / 2 + rnd(-wide, wide), v = rnd(v0, v1); spray(x + rnd(-20, 20), y + rnd(-6, 8), Math.cos(an) * v, Math.sin(an) * v, rnd(.8, s1), rnd(.6, 1.5), i % 3 ? 0 : 1, grav); } };
  function pondScene() { const p = koi.path = new Path(); p.add(POND.x + POND.rx * Math.cos(1.2), POND.y + POND.ry * Math.sin(1.2)); pond(p, 1.2); koi.u = 470; koi.al = koi.size = 1; koi.shine = koi.lift = 0; koi.climb = false; }
  function skyScene() { const p = dra.path = new Path(); p.add(SKY.x + SKY.rx, SKY.y); sky(p, 0); dra.u = 960; dra.al = dra.grow = 1; dra.hot = 0; dra.v = 62; dra.enter = 1e9; }
  function clean() { rock = rockTo = flow = 1; litK = 1; fallH = flash = koi.al = dra.al = 0; rings.length = 0; for (const d of dr) d.t = 9; }
  let standing, wanted, shown = false;
  /** The other waters are built while somebody looks, so that choosing one doesn't take long. */
  async function others() {
    const choice = A.win.querySelector("#waters0");
    for (const w of A.WATERS) { if (mode !== "welcome" || choice.hidden) return; await A.Scene.prepare(w).catch(() => {}); }
  }
  return {
    secs: { work: 8, removing: 6 },
    lines: { work: [T("Finding the waterfall…"), T("Swimming up against the current…"), T("One more leap…"), T("Over the edge…")], removing: [T("Coming down from the sky…"), T("Back into the water…"), T("Letting the river rest…")] },
    start(api) { A = api; g = api.ctx; calm = api.calm; standing = rise(); },
    /** `then`: gives the page the new colours, in the moment the river has them too. */
    async water(w, then) {
      wanted = w; await Promise.all([A.Scene.wear(w), standing]); if (wanted !== w) return;
      wear = WEAR[w.id] || WEAR.keiryu; paintCliff(); then();
      if (shown) return;
      shown = true; A.win.offsetWidth; // counted as invisible first, or it wouldn't fade in
      A.win.classList.add("there"); others();
    },
    state(s) {
      mode = s; since = 0; P = 0; A.Scene.still(s === "gone"); A.Scene.flow(s === "work" ? .75 : s === "done" ? .45 : .25);
      if (s === "welcome") { clean(); pondScene(); }
      if (s === "ask") { clean(); skyScene(); }
      if (calm) { if (s === "done") skyScene(); if (s === "removing") { pondScene(); koi.al = 0; } if (s === "gone") { rockTo = 0; ring(612, 420, 200, 9, 2); } return; }
      if (s === "work") {
        const p = koi.path; const turn = p.onward(koi.u, dx => dx < -.15), more = turn - koi.u, e = p.cut(turn, 260 + more); koi.u = u0 = e - more; p.curve(CX + 6, 64, 0, -1, 130, 150); uBase = p.end + 64; pBase = clamp((uBase - u0) / 2900, .12, .22);
        for (let i = 1; i <= 90; i++) { const k = i / 90; p.add(CX + 6 - 6 * k + 17 * Math.sin(k * 8.4) * Math.min(1, k * 4) * (1 - ease(.82, 1, k)), 64 - k * (64 + WL - LIP + 14)); }
        uTop = p.end; leap = -1;
      }
      if (s === "done") {
        fallH = 270; flash = 1; const p = dra.path = new Path(); dra.enter = 1e9; dra.swim = 0;
        for (let y = WL + 260; y > LIP + 2; y -= 4) p.add(CX + Math.sin(y * .05) * 4 * clamp((y - LIP) / 60), y);
        dra.u = p.end;
        p.through([[464, 66], [424, 46], [330, 62], [236, 92], [142, 112], [78, 168], [118, 236], [222, 232], [330, 182], [440, 168], [560, 214], [676, 246], [SKY.x + SKY.rx * .83, SKY.y + SKY.ry * .56 + 4], [SKY.x + SKY.rx, SKY.y], [SKY.x + SKY.rx * .825, SKY.y - SKY.ry * .565], [SKY.x + SKY.rx * .6, SKY.y - SKY.ry * .8]]);
        sky(p, -.6); burst(120, CX, LIP, 1.5, 60, 340, 2.8, 300);
      }
      if (s === "removing") { const p = dra.path; const left = (dx, dy, x) => dy > .35 && x < 610, turn = p.onward(dra.u, (dx, dy, x) => dx < -.35 || left(dx, dy, x)), more = turn - dra.u, e = p.cut(turn, 700 + more), n = p.x.length - 1;
        dra.u = uStart = e - more; if (left(0, p.y[n] - p.y[Math.max(0, n - 3)], p.x[n])) p.curve(DIVE[0], DIVE[1], .12, 1, 95, 150); else p.curve(DIVE[0], DIVE[1], -.16, 1, 190, 250); uDive = p.end; dra.enter = uDive; dra.hot = 0; p.next = q => q.add(q.x[q.x.length - 1], q.y[q.y.length - 1] + 6); dived = false; }
      if (s === "gone") { if (!dived) pondScene(); dra.al = 0; rockTo = 0; ringWait = 0; const p = koi.path; dived ? ring(clamp(X(.4, 0), 560, 660), Y(.4, 0), 185, 9, 2.6) : ring(612, 420, 185, 9, 2.6); u0 = koi.u = p.cut(koi.u, 260); p.curve(716, 9, .12, -1, 120, 90); uTop = p.end; }
    },
    progress(p) { P = p; },
    frame(T, dt) {
      since += dt; if (!calm) t += dt; rock += (rockTo - rock) * Math.min(1, dt * .9); if (!rockTo && rock < .01) rock = 0; flash = Math.max(0, flash - dt * .62);
      if (calm) { // no sweeping movement: the light rises in the fall, the creatures fade
        if (mode === "work") { fallH = P * 254; koi.al = 1 - ease(.75, 1, P); } if (mode === "done") { koi.al = 0; dra.al = ease(0, 1.4, since); }
        if (mode === "removing") { dra.al = 1 - ease(0, .5, P); koi.al = ease(.5, 1, P); flow = 1 - P; } if (mode === "gone") { flow = 0; koi.al = 1 - ease(.4, 2.4, since); dra.al = 0; }
      } else if (mode === "welcome") { koi.v = 46 + 8 * Math.sin(t * .7); koi.u += koi.v * dt; if ((ringWait -= dt) < 0) { ringWait = 2.8; if (t > .2) ring(X(.05, 0), Y(.05, 0), 34, 2.6, 1); } }
      else if (mode === "work") {
        const q = P < pBase ? mix(u0, uBase, Math.pow(P / pBase, 1.15)) : mix(uBase, uTop, (climbAt(P) - climbAt(pBase)) / (climbAt(1) - climbAt(pBase)));
        koi.u = Math.max(koi.u, q); koi.v = mix(koi.v, 150, .05); koi.climb = koi.u > uBase; koi.lift = jump(P); koi.size = mix(1.05, .86, ease(.04, .2, P)) * .95 * (1 + .13 * koi.lift); koi.shine = ease(.62, 1, P); koi.al = 1;
        fallH = Math.max(0, koi.u - uBase);
        if (koi.climb) { // the current breaks on it
          for (let i = koi.lift > .5 ? 2 : -2; i < 3; i++) { const sd = rnd() < .5 ? -1 : 1, s = rnd(.02, .2); spray(X(s, sd * .115), Y(s, sd * .115), sd * rnd(35, 120), rnd(-110, 20), rnd(.7, 2.5), rnd(.35, .8), koi.shine > .4 && i === 2 ? 1 : 0, 460); }
          const l = LEAPS.findIndex(c => Math.abs(P - c) < .055); if (l !== leap) { leap = l; const at = l >= 0 ? .9 : .1; burst(60, X(at, 0), Y(at, 0), 1.35, 60, 230, 2.4, 460); }
        }
      } else if (mode === "done") {
        litK = 1 - .8 * ease(1, 5, since); koi.al = 1 - ease(0, .28, since); if (since < .3) koi.u += 190 * dt;
        dra.hot = 1 - ease(.15, 1.7, since); dra.al = ease(.0, .25, since); dra.grow = mix(.30, 1, ease(0, 2.3, since)); dra.v = mix(340, 62, ease(3.2, 7.5, since)) * mix(.75, 1, ease(0, .8, since)); dra.u += dra.v * dt;
        if (since < 6 || rnd() < .12) { const i = (rnd() * DN * .9) | 0; spray(bx[i] + rnd(-8, 8), by[i] + rnd(-8, 8), rnd(-12, 12), rnd(0, 22), rnd(.6, 1.7), rnd(.8, 1.8), 1, 34); }
      } else if (mode === "ask") { dra.u += dra.v * dt; if (rnd() < .12 && since > .1) { const i = (rnd() * DN * .9) | 0; spray(bx[i], by[i], rnd(-12, 12), rnd(0, 22), rnd(.6, 1.6), rnd(.8, 1.8), 1, 34); } }
      else if (mode === "removing") {
        const q = ease(0, 1, P / .62) * .55 + clamp(P / .62) * .45; dra.grow = mix(1, .5, ease(.30, .60, P)); dra.v = mix(62, 260, ease(0, .25, P)); dra.u = Math.max(dra.u, Math.min(dra.u + 62 * dt, uDive - 40), mix(uStart, uDive + dra.len * .52, q)); // it keeps flying while the work waits dra.al = 1 - ease(.585, .62, P);
        const wet = dra.u >= uDive;
        if (wet && !dived) {
          dived = true; burst(110, DIVE[0], DIVE[1], .95, 80, 260, 3.6, 560); burst(110, DIVE[0], DIVE[1], .38, 200, 460, 3.8, 620); ring(DIVE[0], DIVE[1], 190, 3.4, 2.4); ring(DIVE[0], DIVE[1], 120, 2.8, 1.8);
          const p = koi.path = new Path(); for (let i = 0; i < 60; i++) p.add(mix(380, DIVE[0], i / 59), mix(40, 86, i / 59)); koi.u = p.end; p.curve(POND.x + POND.rx, POND.y, 0, 1, 60, 50); pond(p, 0); koi.climb = false; koi.lift = 0; koi.size = 1; koi.al = 0;
        }
        if (wet && P < .6) { for (let i = 0; i < 6; i++) spray(DIVE[0] + rnd(-16, 16), DIVE[1], rnd(-110, 110), rnd(-270, -60), rnd(.8, 2.9), rnd(.4, .9), 0, 560); if ((ringWait -= dt) < 0) { ringWait = .35; ring(DIVE[0], DIVE[1], 120, 2.6, 1.4); } }
        if (dived) { koi.u += 66 * dt * ease(.48, .60, P); koi.v = 60; koi.al = ease(.54, .68, P); koi.shine = .9 * (1 - ease(.62, .9, P)); }
        flow = 1 - .97 * ease(.5, 1, P);
      } else if (mode === "gone") {
        flow = 0; const k = since / 6.5; koi.u = mix(u0, uTop, clamp(k * (1.35 - .35 * k))); koi.v = 46; koi.size = mix(1, .13, Math.pow(clamp(k), .85)); koi.al = 1 - ease(.78, 1, k); koi.shine = 0;
        if (since > 7 && (ringWait -= dt) < 0) { ringWait = 11; ring(640, 428, 185, 10, 2.4); }
      }
      if (!waiting) { waiting = true; requestAnimationFrame(paintCliff); }
      ripples(dt); if (koi.path) fish(dt); if (dra.path) dragon(dt); drops(dt);
      if (flash > .01) { const r = 150 + 480 * (1 - flash), q = g.createRadialGradient(CX, LIP, 0, CX, LIP, r), f = Math.pow(flash, 1.5); q.addColorStop(0, rgba("#ffffff", .95 * f)); q.addColorStop(.25, rgba(wear.lit, .6 * f)); q.addColorStop(1, rgba(wear.lit, 0)); g.fillStyle = q; g.fillRect(CX - r, LIP - r, r * 2, r * 2); }
    },
  };
})();
