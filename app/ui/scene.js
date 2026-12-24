// SPDX-License-Identifier: GPL-3.0-or-later
// The river at the top. It flows as fast as the downloads, and stands still
// like a mirror while there's no VPN.
"use strict";

const Scene = (() => {
  const VERT = "attribute vec2 p;void main(){gl_Position=vec4(p,0.,1.);}";
  /** The picture of one water, see waters.js. */
  const frag = w => `
precision highp float;
uniform vec2 R; uniform float T, P, S, F;
const float H = .37;
float hash(vec2 p){p=fract(p*vec2(123.34,456.21));p+=dot(p,p+45.32);return fract(p.x*p.y);}
float noise(vec2 p){vec2 i=floor(p),f=fract(p);f=f*f*(3.-2.*f);
  return mix(mix(hash(i),hash(i+vec2(1,0)),f.x),mix(hash(i+vec2(0,1)),hash(i+vec2(1,1)),f.x),f.y);}
// The same as noise(vec2(x,o)) for a whole o, at half the work.
float line(float x,float o){float i=floor(x),f=x-i;return mix(hash(vec2(i,o)),hash(vec2(i+1.,o)),f*f*(3.-2.*f));}
float fbm(vec2 p){float a=.5,s=0.;for(int i=0;i<4;i++){s+=a*noise(p);p=p*2.03+17.;a*=.5;}return s;}
float ridge(float x,float k,float o){return fbm(vec2(x*k+o,o));}
float stars(vec2 u){
  vec2 g=u*46.;vec2 id=floor(g);float h=hash(id);
  vec2 off=vec2(hash(id+3.1),hash(id+7.7))-.5;
  return smoothstep(.10,.0,length(fract(g)-.5-off*.7))*step(.9,h)*(.45+.55*sin(T*(1.+h*2.)+h*40.));
}
// mountains side by side: how high at x, 0..1, and how far from the summit. One fir: q.x from its trunk, q.y 0 at its foot and 1 at its tip, e how soft its edge is
vec2 alps(float x,float o){
  vec2 r=vec2(-2.,0.);float n=floor(x);
  for(int i=-1;i<2;i++){float c=n+float(i),h=hash(vec2(c,o)),d=x-c-.5-.6*(hash(vec2(o,c))-.5),t=.45+.55*h-abs(d)*(.62+.30*h);if(t>r.x)r=vec2(t,d);}
  return r;
}
// Round tree crowns in three rows on a bank, side: how high it is there. Says how much light, which tree, which row (-1 none).
vec3 crowns(vec2 p,float side,float low){
  vec3 r=vec3(0.,0.,-1.);
  for(int i=0;i<3;i++){
    float k=float(i),x=p.x*(5.8+1.5*k)+k*2.7,h=hash(vec2(floor(x),3.+k)),m=fract(x)-.5+.24*(h-.5);
    float d=H+low*(1.-.25*k)+side*(.255-.08*k)*(.70+.42*h)*sqrt(max(0.,1.-3.2*m*m))-p.y;
    if(d>0.)r=vec3(smoothstep(.42,-.02,d/(.05+.21*side))*.80+.45*m,h,k);
  }
  return r;
}
// One dab of paint in a grid of n: where its middle is, and how much of it is here.
vec3 dab(vec2 u,float n,float o){
  vec2 q=u*n+o,id=floor(q),j=vec2(hash(id),hash(id+5.3))-.5,v=q-id-.5-.55*j;
  float s=sin(j.x*5.),c=cos(j.x*5.);
  return vec3((id+.5+.55*j-o)/n,smoothstep(.50,.36,length(vec2(v.x*c+v.y*s,(v.y*c-v.x*s)*1.6))));
}
float fir(vec2 q,float e){float x=abs(q.x);return smoothstep(e,-e,x-(1.-q.y)*.40*(1.-.52*fract(q.y*6.+x*1.8))-.012)*step(0.,q.y)*step(q.y,1.);}
${w.world}
${w.water}
void main(){
  float a=R.x/R.y;vec2 u=gl_FragCoord.xy/R.y;
  ${w.own ? "vec3 c=picture(u,a);" : "vec3 c;if(u.y>H)c=world(u,a);else c=water(u,a);"}
  // without a VPN the colour goes out of it
  float l=dot(c,vec3(.3,.55,.15));
  c=mix(c,vec3(l)*vec3(${w.grey}),S*.55);
  c*=1.-${w.light ? ".07" : ".28"}*pow(abs(u.x/a-.5)*2.,3.);
  gl_FragColor=vec4(c,1.);
}`;

  let gl, back, front, ctx, box;
  let t = 40, phase = 3, flow = .12, flowTo = .12, still = 1, stillTo = 1;
  let last = 0, raf = 0, calm = false;
  const lanterns = [], leaves = [], drops = [];
  let water = waterNow(), wanted = water;
  /** What draws each water on this canvas, as far as it was asked for, and the one that's on it. */
  let made = new Map(), worn = null;

  /** Builds the program that draws one picture. The first time, that takes a graphics
   *  card some seconds, and the window would stand still. So it's built beside it. */
  async function build(gl, src) {
    const beside = gl.getExtension("KHR_parallel_shader_compile"), p = gl.createProgram();
    const parts = [[gl.VERTEX_SHADER, VERT], [gl.FRAGMENT_SHADER, src]].map(([kind, text]) => {
      const s = gl.createShader(kind);
      gl.shaderSource(s, text);
      gl.compileShader(s);
      gl.attachShader(p, s);
      return s;
    });
    gl.bindAttribLocation(p, 0, "p");
    gl.linkProgram(p);
    while (beside && !gl.isContextLost() && !gl.getProgramParameter(p, beside.COMPLETION_STATUS_KHR)) await new Promise(ok => setTimeout(ok, 15));
    if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw new Error(parts.map(s => gl.getShaderInfoLog(s)).join("") || gl.getProgramInfoLog(p) || "link");
    parts.forEach(s => gl.deleteShader(s));
    if (!gl.getParameter(gl.ARRAY_BUFFER_BINDING)) {
      gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
      gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
      gl.enableVertexAttribArray(0);
      gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
    }
    return p;
  }

  async function ready(w) {
    const g = gl, p = await build(g, frag(w)), loc = {};
    for (const k of ["R", "T", "P", "S", "F"]) loc[k] = g.getUniformLocation(p, k);
    return { p, loc };
  }
  const prepare = async w => {
    if (gl && !made.has(w)) made.set(w, ready(w));
    return made.get(w);
  };

  /** Another water, as soon as it can be drawn. Until then the old one stays, also if the graphics card can't. */
  async function wear(w) {
    const all = made;
    let next;
    wanted = w;
    try { next = await prepare(w); } catch (e) { if (gl) pageError(e); } // without it, the graphics card went away meanwhile
    if (w !== wanted || all !== made) return;
    if (gl && !next) {
      if (worn) { wanted = water; return; }
      gl = null;
    }
    if (next && gl) {
      worn = next;
      gl.useProgram(worn.p);
      back.hidden = false;
    }
    if (w !== water) { water = w; fill(); }
    draw(0);
  }

  function size() {
    const dpr = Math.min(devicePixelRatio || 1, 2), w = box.clientWidth, h = box.clientHeight;
    // The water is soft anyway: a little less than full sharpness saves the graphics card a lot.
    const q = Math.min(1, dpr * .8);
    back.width = Math.max(2, w * q | 0);
    back.height = Math.max(2, h * q | 0);
    front.width = w * dpr | 0;
    front.height = h * dpr | 0;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    if (gl) gl.viewport(0, 0, back.width, back.height);
    draw(0); // a resized canvas is empty until somebody paints
  }

  // ---------- what's in the air ----------

  const rnd = (a, b) => a + Math.random() * (b - a);
  const round = (x, y, r) => { ctx.beginPath(); ctx.arc(x, y, r, 0, 7); };
  const glow = (x, y, r, colour, strength) => {
    const g = ctx.createRadialGradient(x, y, 0, x, y, r);
    g.addColorStop(0, `rgba(${colour},${strength})`);
    g.addColorStop(1, `rgba(${colour},0)`);
    ctx.fillStyle = g;
    ctx.fillRect(x - r, y - r, r * 2, r * 2);
  };
  /** Falls, turns, lands on the water and goes with it. `paint` draws one at 0, 0. */
  const drifting = paint => ({
    make: (w, h, anywhere) => ({ x: anywhere ? rnd(0, w) : -20, y: rnd(0, h * .5), s: rnd(3, 6.5), v: rnd(9, 23), r: rnd(0, 6), w: rnd(0, 6), hue: Math.random() }),
    step(l, dt, w, h, move) {
      l.w += dt * 1.6;
      l.r += dt * .9 * move;
      if (l.y < h * .63 + l.s * 5) {
        l.x += (l.v + Math.sin(l.w) * 12) * dt * (.15 + .85 * move);
        l.y += (6 + Math.cos(l.w * 1.3) * 5) * dt * (.15 + .85 * move);
      } else l.x += (16 + flow * 130) * dt * move;
      return l.x < w + 20;
    },
    draw(l) {
      ctx.save();
      ctx.translate(l.x, l.y);
      ctx.rotate(l.r + Math.sin(l.w) * .5);
      ctx.scale(1, .55 + .45 * Math.abs(Math.sin(l.w * .8)));
      paint(l);
      ctx.restore();
    },
  });
  const MAPLE = new Path2D("M0-1.05 .17-.55 .42-.62 .36-.28 .98-.42 .72-.08 .86 .1 .36 .22 .44 .5 .06 .4 .1 .98-.02 .98-.06 .4-.44 .5-.36 .22-.86 .1-.72-.08-.98-.42-.36-.28-.42-.62-.17-.55Z");
  const VEINS = new Path2D("M0 .4V-.8M0 .3 .7-.25M0 .3-.7-.25");
  /** make: a new one, step: false when it's gone, draw. */
  const AIR = {
    maple: drifting(l => {
      // Five pointed lobes and a stalk, with a lighter vein down the middle.
      ctx.fillStyle = `hsla(${8 + l.hue * 24},${70 + l.hue * 12}%,${46 + l.hue * 10}%,.88)`;
      ctx.scale(l.s * 1.3, l.s * 1.3);
      ctx.fill(MAPLE);
      ctx.strokeStyle = "rgba(255,206,140,.35)";
      ctx.lineWidth = .09;
      ctx.stroke(VEINS);
    }),
    petal: drifting(l => {
      const s = l.s * 1.15;
      ctx.fillStyle = `hsla(${338 + l.hue * 14},${70 + l.hue * 20}%,${84 + l.hue * 8}%,.95)`;
      ctx.beginPath();
      ctx.moveTo(-s, 0);
      ctx.bezierCurveTo(-s * .4, -s * .9, s * .7, -s * .7, s * .8, -s * .12);
      ctx.lineTo(s * .52, 0);
      ctx.lineTo(s * .8, s * .12);
      ctx.bezierCurveTo(s * .7, s * .7, -s * .4, s * .9, -s, 0);
      ctx.fill();
    }),
    snow: {
      make: (w, h, anywhere) => ({ x: rnd(-40, w), y: anywhere ? rnd(0, h * .68) : -6, s: rnd(.7, 2.3), w: rnd(0, 6) }),
      step(l, dt, w, h, move) {
        l.w += dt;
        l.x += (7 + Math.sin(l.w) * 9 + l.s * 4) * dt * (.3 + .7 * move);
        l.y += (9 + l.s * 11) * dt * (.3 + .7 * move);
        return l.y < h * (.66 + l.s * .09);
      },
      draw(l) { ctx.fillStyle = `rgba(238,246,255,${.35 + l.s * .24})`; round(l.x, l.y, l.s); ctx.fill(); },
    },
    // Drops that fly off the waves, flat like the rest of the print.
    spray: {
      make: (w, h) => ({ x: rnd(0, w), y: h * rnd(.58, .8), vx: rnd(8, 60), vy: rnd(-95, -30), s: rnd(1.1, 2.9), t: 0, wait: rnd(0, 5) }),
      step(l, dt, w, h, move) {
        if ((l.wait -= dt * (.2 + flow) * move) > 0) return true;
        l.t += dt;
        l.vy += 85 * dt;
        l.x += l.vx * dt;
        l.y += l.vy * dt;
        return l.t < 1.7;
      },
      draw(l) {
        if (l.wait > 0) return;
        ctx.fillStyle = `rgba(252,246,230,${Math.max(0, Math.min(1, (1.7 - l.t) * 2))})`;
        ctx.strokeStyle = "rgba(18,32,60,.75)";
        ctx.lineWidth = .8;
        round(l.x, l.y, l.s);
        ctx.fill();
        ctx.stroke();
      },
    },
    firefly: {
      make: (w, h) => ({ x: rnd(0, w), y: h * rnd(.22, .78), s: rnd(.8, 1.7), w: rnd(0, 60), k: rnd(.5, 1.3) }),
      step(l, dt, w, h, move) {
        l.w += dt;
        l.x += (Math.sin(l.w * .7 * l.k) * 15 + Math.sin(l.w * 1.9) * 6 + flow * 9) * dt * (.35 + .65 * move);
        l.y += Math.cos(l.w * .9 * l.k) * 10 * dt * (.35 + .65 * move);
        return l.x > -30 && l.x < w + 30;
      },
      draw(l) {
        const on = Math.max(0, Math.sin(l.w * 1.1 * l.k)) ** 2;
        if (on < .02) return;
        glow(l.x, l.y, 15 * l.s, "206,255,110", .42 * on);
        ctx.fillStyle = `rgba(244,255,196,${on})`;
        round(l.x, l.y, l.s);
        ctx.fill();
      },
    },
    rain: {
      make: (w, h, anywhere) => ({ x: rnd(0, w + 60), y: anywhere ? rnd(-h, h) : rnd(-60, -10), v: rnd(430, 720), end: h * rnd(.64, 1), s: rnd(8, 17), t: 0 }),
      step(l, dt, w, h, move) {
        const v = l.v * dt * (.12 + .88 * move);
        if (l.y < l.end) { l.y += v; l.x -= v * .09; return true; }
        l.t += dt * 2.6;
        return l.t < 1;
      },
      draw(l) {
        ctx.beginPath();
        if (l.y < l.end) { ctx.strokeStyle = "rgba(196,206,255,.30)"; ctx.lineWidth = 1; ctx.moveTo(l.x, l.y); ctx.lineTo(l.x + l.s * .09, l.y - l.s); }
        else { ctx.strokeStyle = `rgba(226,206,255,${.42 * Math.max(0, 1 - l.t)})`; ctx.lineWidth = .9; ctx.ellipse(l.x, l.end, 1 + l.t * 9, .4 + l.t * 2.6, 0, 0, 7); }
        ctx.stroke();
      },
    },
    ember: {
      make: (w, h, anywhere) => ({ x: rnd(0, w), y: anywhere ? rnd(h * .1, h) : h * rnd(.7, 1.02), s: rnd(.6, 1.9), v: rnd(14, 48), w: rnd(0, 6), t: anywhere ? rnd(0, 2.5) : 0, life: rnd(2.5, 6.5) }),
      step(l, dt, w, h, move) {
        l.w += dt * 2.2;
        l.t += dt * (.25 + .75 * move);
        l.x += (Math.sin(l.w) * 13 + 7) * dt * move;
        l.y -= l.v * dt * (.6 + flow) * move;
        return l.t < l.life;
      },
      draw(l) {
        const on = Math.max(0, Math.min(1, l.t * 2, (l.life - l.t) * .8)) * (.7 + .3 * Math.sin(l.w * 4)) * (1 - still * .75);
        glow(l.x, l.y, 8 * l.s, "255,120,30", .34 * on);
        ctx.fillStyle = `rgba(255,${170 + l.s * 30 | 0},90,${on})`;
        round(l.x, l.y, l.s * .8);
        ctx.fill();
      },
    },
  };
  const fill = () => { leaves.length = 0; for (let i = 0; i < water.many; i++) leaves.push(AIR[water.air].make(box.clientWidth, box.clientHeight, true)); };

  function overlay(dt) {
    const w = box.clientWidth, h = box.clientHeight, air = AIR[water.air];
    ctx.clearRect(0, 0, w, h);
    const move = 1 - still;
    for (let i = 0; i < leaves.length; i++) {
      if (!air.step(leaves[i], dt, w, h, move)) leaves[i] = air.make(w, h, false);
      air.draw(leaves[i]);
    }
    for (let i = drops.length - 1; i >= 0; i--) {
      const d = drops[i];
      d.t += dt;
      if (d.t > 1.8) { drops.splice(i, 1); continue; }
      for (let k = 0; k < 3; k++) {
        const q = d.t - k * .22;
        if (q <= 0) continue;
        ctx.strokeStyle = `rgba(${water.drop},${Math.max(0, .55 - q * .36)})`;
        ctx.lineWidth = 1.4;
        ctx.beginPath();
        ctx.ellipse(d.x, d.y, q * 62, q * 15, 0, 0, 7);
        ctx.stroke();
      }
    }
    for (let i = lanterns.length - 1; i >= 0; i--) {
      const l = lanterns[i];
      l.t += dt;
      l.x += (34 + flow * 120) * dt * (.1 + .9 * move);
      if (l.x > w + 60) { lanterns.splice(i, 1); continue; }
      const y = l.y + Math.sin(l.t * 1.7) * 2.2, f = Math.min(1, l.t * 1.4), b = .86 + .14 * Math.sin(l.t * 7 + l.x * .05);
      const glow = ctx.createRadialGradient(l.x, y, 2, l.x, y, 66);
      glow.addColorStop(0, `rgba(255,190,98,${.55 * f * b})`);
      glow.addColorStop(1, "rgba(255,150,60,0)");
      ctx.fillStyle = glow;
      ctx.fillRect(l.x - 66, y - 66, 132, 132);
      const refl = ctx.createLinearGradient(0, y + 10, 0, y + 46);
      refl.addColorStop(0, `rgba(255,186,96,${.50 * f * b})`);
      refl.addColorStop(1, "rgba(255,160,70,0)");
      ctx.fillStyle = refl;
      for (let k = 0; k < 6; k++) ctx.fillRect(l.x - 6 + Math.sin(l.t * 3 + k) * 2.5, y + 11 + k * 6, 12, 3.4);
      ctx.globalAlpha = f;
      ctx.fillStyle = "#4a2415";
      ctx.fillRect(l.x - 10, y + 8, 20, 3);
      const paper = ctx.createLinearGradient(0, y - 14, 0, y + 8);
      paper.addColorStop(0, "#ffd594");
      paper.addColorStop(.6, "#ffb765");
      paper.addColorStop(1, "#f08a3f");
      ctx.fillStyle = paper;
      ctx.fillRect(l.x - 8, y - 14, 16, 22);
      ctx.fillStyle = "rgba(110,48,20,.55)";
      ctx.fillRect(l.x - .7, y - 14, 1.4, 22);
      ctx.fillRect(l.x - 8, y - 4, 16, 1.2);
      ctx.globalAlpha = 1;
    }
  }

  function draw(dt) {
    if (gl && worn) {
      const { loc } = worn;
      gl.uniform2f(loc.R, back.width, back.height);
      gl.uniform1f(loc.T, t);
      gl.uniform1f(loc.P, phase);
      gl.uniform1f(loc.S, still);
      gl.uniform1f(loc.F, flow);
      gl.drawArrays(gl.TRIANGLES, 0, 3);
    }
    overlay(dt);
  }

  /** Everything on the page that moves without end keeps the river's pace. By
   *  itself it would run as fast as the screen, 240 times a second on some. */
  function pace(dt) {
    const waits = document.body.classList.contains("waits");
    for (const a of document.getAnimations()) {
      if (a.effect?.getTiming().iterations !== Infinity) continue;
      if (a.playState === "running") a.pause();
      const row = a.effect.target?.closest?.(".row, .line");
      if (!(waits && row)) a.currentTime = (a.currentTime || 0) + dt * 1000;
    }
  }

  function frame(now) {
    raf = requestAnimationFrame(frame);
    // 60 a second are plenty for water, also on a faster screen, and 20 while
    // another window is in use.
    if (now - last < (document.hasFocus() ? 14 : 46)) return;
    const dt = Math.min(.1, (now - last) / 1000);
    last = now;
    t += dt * (1 - still * .8);
    flow += (flowTo - flow) * Math.min(1, dt * 1.1);
    still += (stillTo - still) * Math.min(1, dt * .9);
    phase += dt * (.22 + flow * 1.9) * (1 - still);
    draw(dt);
    pace(dt);
  }

  function run() {
    cancelAnimationFrame(raf);
    if (calm) { still = stillTo; flow = flowTo; draw(0); return; }
    if (!document.hidden) { last = performance.now(); draw(0); raf = requestAnimationFrame(frame); }
  }

  return {
    start(where) {
      box = where;
      back = box.querySelector(".back");
      front = box.querySelector(".front");
      ctx = front.getContext("2d");
      const connect = () => {
        gl = back.getContext("webgl", { alpha: false, antialias: false, powerPreference: "low-power" });
        made = new Map();
        worn = null;
        back.hidden = true; // black until it's painted
        wear(wanted);
      };
      back.addEventListener("webglcontextlost", e => { e.preventDefault(); gl = null; });
      back.addEventListener("webglcontextrestored", () => { connect(); size(); });
      const m = matchMedia("(prefers-reduced-motion: reduce)");
      calm = m.matches;
      m.addEventListener("change", () => { calm = m.matches; run(); });
      fill();
      connect();
      new ResizeObserver(size).observe(box);
      size();
      document.addEventListener("visibilitychange", () => {
        // After days, these get too big for the graphics card and the river stutters. Nobody sees it start over now.
        if (document.hidden && t > 3600) { t = 40; phase = 3; }
        run();
      });
      run();
    },
    wear, prepare, build, source: frag,
    /** A still picture of each water, one after the other so that nothing stutters.
     *  `on`: whether somebody is still looking. */
    async pictures(all, on) {
      const c = document.createElement("canvas"), g = c.getContext("webgl", { alpha: false, antialias: false, preserveDrawingBuffer: true, powerPreference: "low-power" });
      if (!g) return;
      for (const [w, to] of all) {
        await new Promise(ok => setTimeout(ok, 30));
        if (!on()) break;
        c.width = to.width = 480;
        c.height = to.height = 240;
        try {
          const p = await build(g, frag(w));
          if (!on()) break;
          g.useProgram(p);
          g.viewport(0, 0, c.width, c.height);
          for (const [k, v] of [["T", 40], ["P", 3], ["S", 0], ["F", .45]]) g.uniform1f(g.getUniformLocation(p, k), v);
          g.uniform2f(g.getUniformLocation(p, "R"), c.width, c.height);
          g.drawArrays(g.TRIANGLES, 0, 3);
          to.getContext("2d").drawImage(c, 0, 0);
          to.classList.add("there");
          g.deleteProgram(p);
        } catch (e) { pageError(e); }
      }
      g.getExtension("WEBGL_lose_context")?.loseContext();
    },
    /** 0..1: how fast it flows. */
    flow(f) { flowTo = .12 + .88 * f; if (calm) run(); },
    still(on) { const n = on ? 1 : 0; if (n !== stillTo) { stillTo = n; if (calm) run(); } },
    /** Something finished: a paper lantern goes down the river. */
    lantern() {
      if (!box || calm || lanterns.length > 12) return;
      const back = lanterns.reduce((a, l) => Math.min(a, l.x), 60);
      lanterns.push({ x: Math.min(-20, back - 70), y: box.clientHeight * (.69 + Math.random() * .05), t: 0 });
    },
    /** Something new: a drop falls in. */
    drop() { if (box && !calm) drops.push({ x: box.clientWidth * (.2 + Math.random() * .6), y: box.clientHeight * .8, t: 0 }); },
  };
})();
