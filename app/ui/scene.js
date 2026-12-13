// SPDX-License-Identifier: GPL-3.0-or-later
// The river at the top. It flows as fast as the downloads, and stands still
// like a mirror while there's no VPN.
"use strict";

const Scene = (() => {
  const VERT = "attribute vec2 p;void main(){gl_Position=vec4(p,0.,1.);}";
  const FRAG = `
precision highp float;
uniform vec2 R; uniform float T, P, S, F;
const float H = .37;
float hash(vec2 p){p=fract(p*vec2(123.34,456.21));p+=dot(p,p+45.32);return fract(p.x*p.y);}
float noise(vec2 p){vec2 i=floor(p),f=fract(p);f=f*f*(3.-2.*f);
  return mix(mix(hash(i),hash(i+vec2(1,0)),f.x),mix(hash(i+vec2(0,1)),hash(i+vec2(1,1)),f.x),f.y);}
float fbm(vec2 p){float a=.5,s=0.;for(int i=0;i<4;i++){s+=a*noise(p);p=p*2.03+17.;a*=.5;}return s;}
float ridge(float x,float k,float o){return fbm(vec2(x*k+o,o));}
vec3 world(vec2 u,float a){
  float y=u.y;
  vec3 c=mix(vec3(.055,.205,.262),vec3(.012,.048,.075),smoothstep(H,1.05,y));
  // stars
  vec2 g=u*46.;vec2 id=floor(g);float h=hash(id);
  vec2 off=vec2(hash(id+3.1),hash(id+7.7))-.5;
  float st=smoothstep(.10,.0,length(fract(g)-.5-off*.7))*step(.9,h)*(.45+.55*sin(T*(1.+h*2.)+h*40.));
  c+=st*vec3(.55,.75,.8)*smoothstep(.5,.85,y);
  // moon
  vec2 m=u-vec2(a*.79,.74);float d=length(m);
  c+=vec3(.36,.52,.50)*exp(-d*5.5)*.55;
  c=mix(c,vec3(.93,.95,.86)-.10*fbm(m*16.+4.),smoothstep(.118,.111,d));
  // drifting cloud in front of it
  float cl=fbm(vec2(u.x*1.4-T*.018,y*6.));
  c=mix(c,vec3(.07,.19,.235),smoothstep(.52,.82,cl)*.5*smoothstep(.45,.7,y));
  // far, middle and near mountains, mist between them
  float r1=.50+.34*ridge(u.x,.85,3.);
  c=mix(c,mix(vec3(.075,.215,.265),vec3(.045,.135,.175),smoothstep(H,r1,y)),smoothstep(.006,-.006,y-r1));
  float x0=a*.52;
  float r2=.40+.34*ridge(u.x,1.35,11.)+.13*exp(-pow((u.x-x0)*1.7,2.));
  vec3 rock=mix(vec3(.052,.16,.195),vec3(.020,.072,.098),smoothstep(H,r2,y));
  c=mix(c,rock,smoothstep(.005,-.005,y-r2));
  // the waterfall
  float w=.062+.020*(r2-y)+.006*noise(vec2(y*9.,2.));
  float in1=smoothstep(w,w-.014,abs(u.x-x0+.012*sin(y*7.)))*smoothstep(.0,-.03,y-r2+.05)*smoothstep(H-.01,H,y);
  float fall=fbm(vec2((u.x-x0)*70.,y*5.+P*2.2));
  vec3 fc=mix(vec3(.16,.40,.46),vec3(.86,.97,.98),smoothstep(.30,.72,fall));
  c=mix(c,mix(fc,vec3(.30,.45,.50),S*.75),in1*(.93-.35*S));
  // spray where it lands
  float sp=exp(-pow((u.x-x0)*4.2,2.)-pow((y-H)*13.,2.))*(.35+.65*fbm(vec2(u.x*7.,y*9.-T*.35)));
  c+=vec3(.42,.60,.62)*sp*(.35+.55*F)*(1.-S);
  // trees along the bank
  float r3=H+.022+.075*ridge(u.x,3.3,23.)+.032*noise(vec2(u.x*42.,1.));
  r3-=.10*exp(-pow((u.x-x0)*3.2,2.));
  c=mix(c,vec3(.012,.046,.062),smoothstep(.004,-.004,y-r3));
  float mist=fbm(vec2(u.x*1.1-T*.03,y*4.+2.));
  c+=vec3(.12,.23,.25)*smoothstep(.16,.0,abs(y-H-.05))*mist*.55;
  return c;
}
void main(){
  float a=R.x/R.y;vec2 u=gl_FragCoord.xy/R.y;vec3 c;
  if(u.y>H){c=world(u,a);}
  else{
    float dep=(H-u.y)/H;float z=.10/(H-u.y+.018);
    vec2 q=vec2((u.x-a*.52)*z*1.15,z*2.4);
    float live=1.-S;
    float n=fbm(vec2(q.x*2.2-P*1.15,q.y*3.1));
    float n2=fbm(vec2(q.x*5.-P*1.9,q.y*7.+4.));
    float bend=((n-.47)*.23+(n2-.47)*.07)*(.18+dep)*mix(.10,1.,live)*(.55+.65*F);
    vec2 m=vec2(u.x+bend*.55,2.*H-u.y+abs(bend)*.5+bend*.35);
    c=world(vec2(m.x,max(m.y,H+.002)),a);
    c=mix(c,vec3(.020,.105,.135),.30+.25*dep);
    // crests catch the light, most of all under the moon
    float crest=smoothstep(.60,.83,n*.6+n2*.5);
    float moon=exp(-pow((u.x-a*.79)*1.25,2.));
    c+=vec3(.42,.76,.80)*crest*live*(.13+.36*F+.30*moon);
    c+=vec3(.90,.92,.78)*smoothstep(.58,.74,n2)*moon*.30*(.35+.65*live)*(1.-dep*.45);
    // foam below the waterfall
    float fo=exp(-pow((u.x-a*.52)*2.6,2.))*smoothstep(.55,.0,dep);
    c+=vec3(.62,.80,.82)*fo*smoothstep(.40,.70,n2)*live*(.35+.45*F);
  }
  // without a VPN the colour goes out of it
  float l=dot(c,vec3(.3,.55,.15));
  c=mix(c,vec3(l)*vec3(.80,1.,1.12),S*.55);
  c*=1.-.28*pow(abs(u.x/a-.5)*2.,3.);
  gl_FragColor=vec4(c,1.);
}`;

  let gl, prog, loc = {}, back, front, ctx, box;
  let t = 40, phase = 3, flow = .12, flowTo = .12, still = 1, stillTo = 1;
  let last = 0, raf = 0, calm = false;
  const lanterns = [], leaves = [], drops = [];

  function program() {
    const make = (kind, src) => {
      const s = gl.createShader(kind);
      gl.shaderSource(s, src);
      gl.compileShader(s);
      if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(s) || "shader");
      return s;
    };
    prog = gl.createProgram();
    gl.attachShader(prog, make(gl.VERTEX_SHADER, VERT));
    gl.attachShader(prog, make(gl.FRAGMENT_SHADER, FRAG));
    gl.linkProgram(prog);
    if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) throw new Error("link");
    gl.useProgram(prog);
    gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
    const p = gl.getAttribLocation(prog, "p");
    gl.enableVertexAttribArray(p);
    gl.vertexAttribPointer(p, 2, gl.FLOAT, false, 0, 0);
    for (const k of ["R", "T", "P", "S", "F"]) loc[k] = gl.getUniformLocation(prog, k);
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

  function leaf(anywhere) {
    const w = box.clientWidth, h = box.clientHeight;
    return { x: anywhere ? Math.random() * w : -20, y: Math.random() * h * .5, s: 3 + Math.random() * 3.5, v: 9 + Math.random() * 14, r: Math.random() * 6, w: Math.random() * 6, hue: 8 + Math.random() * 18 };
  }

  function overlay(dt) {
    const w = box.clientWidth, h = box.clientHeight, water = h * .63;
    ctx.clearRect(0, 0, w, h);
    const move = 1 - still;
    for (const l of leaves) {
      l.w += dt * 1.6;
      l.r += dt * .9 * move;
      if (l.y < water + l.s * 5) {
        l.x += (l.v + Math.sin(l.w) * 12) * dt * (.15 + .85 * move);
        l.y += (6 + Math.cos(l.w * 1.3) * 5) * dt * (.15 + .85 * move);
      } else l.x += (16 + flow * 130) * dt * move;
      if (l.x > w + 20) Object.assign(l, leaf(false));
      ctx.save();
      ctx.translate(l.x, l.y);
      ctx.rotate(l.r + Math.sin(l.w) * .5);
      ctx.scale(1, .55 + .45 * Math.abs(Math.sin(l.w * .8)));
      ctx.fillStyle = `hsla(${l.hue},72%,52%,.78)`;
      ctx.beginPath();
      for (let i = 0; i < 10; i++) {
        const a = i * Math.PI / 5, d = i % 2 ? l.s * .42 : l.s;
        ctx.lineTo(Math.cos(a) * d, Math.sin(a) * d);
      }
      ctx.fill();
      ctx.restore();
    }
    for (let i = drops.length - 1; i >= 0; i--) {
      const d = drops[i];
      d.t += dt;
      if (d.t > 1.8) { drops.splice(i, 1); continue; }
      for (let k = 0; k < 3; k++) {
        const q = d.t - k * .22;
        if (q <= 0) continue;
        ctx.strokeStyle = `rgba(190,240,245,${Math.max(0, .55 - q * .36)})`;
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
    if (gl) {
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
    if (!document.hidden) { last = performance.now(); raf = requestAnimationFrame(frame); }
  }

  return {
    start(where) {
      box = where;
      back = box.querySelector(".back");
      front = box.querySelector(".front");
      ctx = front.getContext("2d");
      const connect = () => {
        gl = back.getContext("webgl", { alpha: false, antialias: false, powerPreference: "low-power" });
        if (!gl) return;
        try { program(); } catch (e) { pageError(e); gl = null; back.hidden = true; }
      };
      connect();
      back.addEventListener("webglcontextlost", e => { e.preventDefault(); gl = null; });
      back.addEventListener("webglcontextrestored", () => { connect(); size(); });
      const m = matchMedia("(prefers-reduced-motion: reduce)");
      calm = m.matches;
      m.addEventListener("change", () => { calm = m.matches; run(); });
      for (let i = 0; i < 9; i++) leaves.push(leaf(true));
      new ResizeObserver(size).observe(box);
      size();
      document.addEventListener("visibilitychange", run);
      run();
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
