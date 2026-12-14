// Idea A: "The river wakes" 川が目覚める
// The bed lies dry like a raked garden. The water comes back, rises inside the window and gives
// everything its colour again. The world is the app's own river (waters.js), drawn here into a
// picture that is then looked at through the water.
window.IDEA = (() => {
"use strict";
const VERT = "attribute vec2 p;void main(){gl_Position=vec4(p,0.,1.);}";
const NOISE = `
float hash(vec2 p){p=fract(p*vec2(123.34,456.21));p+=dot(p,p+45.32);return fract(p.x*p.y);}
float noise(vec2 p){vec2 i=floor(p),f=fract(p);f=f*f*(3.-2.*f);
  return mix(mix(hash(i),hash(i+vec2(1,0)),f.x),mix(hash(i+vec2(0,1)),hash(i+vec2(1,1)),f.x),f.y);}
float fbm(vec2 p){float a=.5,s=0.;for(int i=0;i<4;i++){s+=a*noise(p);p=p*2.03+17.;a*=.5;}return s;}`;
// sh: water near its surface, dp: deep down, li: the light in it, lx: where the light stands,
// s0, s1: the dry bed in shadow and in light
const LOOK = {
  keiryu: { sh: [.10, .43, .50], dp: [.012, .105, .155], li: [.74, .97, .94], lx: .79, s0: [.07, .13, .16], s1: [.36, .50, .53] },
  koyo: { sh: [.66, .27, .13], dp: [.17, .050, .065], li: [1, .76, .44], lx: .79, s0: [.20, .09, .08], s1: [.70, .42, .29] },
  hana: { sh: [.74, .89, .94], dp: [.60, .80, .89], li: [1, .99, .98], lx: .79, s0: [.74, .66, .71], s1: [.99, .95, .94] },
  yuki: { sh: [.20, .45, .73], dp: [.03, .09, .23], li: [.78, 1, .95], lx: .5, s0: [.16, .25, .40], s1: [.70, .81, .93] },
  nami: { sh: [.66, .79, .80], dp: [.47, .65, .72], li: [.99, .96, .88], lx: .79, s0: [.76, .67, .51], s1: [.96, .91, .79] },
  hotaru: { sh: [.18, .43, .21], dp: [.02, .10, .06], li: [.86, 1, .62], lx: .6, s0: [.05, .10, .07], s1: [.30, .42, .26] },
  unga: { sh: [.44, .13, .52], dp: [.07, .03, .15], li: [.56, .92, 1], lx: .5, s0: [.08, .05, .13], s1: [.42, .28, .50] },
  yogan: { sh: [.98, .36, .07], dp: [.32, .035, .012], li: [1, .86, .42], lx: .5, s0: [.09, .04, .035], s1: [.40, .20, .14] },
};

/** The world with its river, or with the dry bed. D: how far the water has come, W: the waterfall. */
const worldFrag = (w, k) => {
  let world = w.world, water = w.water;
  // the fall breaks open from its edge, and closes from there too
  world = world.replace("float fall=fbm(", "in1*=mix(smoothstep(-.012,.02,y-mix(r2+.02,H-.04,min(W,1.)))*smoothstep(.02,-.012,y-mix(r2+.02,H-.04,max(W-1.,0.))),clamp(min(W,2.-W),0.,1.),C);float fall=fbm(")
    .replace("vec3(.42,.60,.62)*sp*", "vec3(.42,.60,.62)*sp*smoothstep(.75,1.,W)*smoothstep(2.,1.7,W)*");
  if (w.own) water = water.replace("vec3 c=world(u,a);", "vec3 c=u.y>H?world(u,a):bed(u,a);").replace("-.078*k;", "-.078*k-(1.-D)*(.62-.05*k);");
  const v = c => `vec3(${c.map(x => x.toFixed(3))})`;
  return `precision highp float;
uniform vec2 R;uniform float T,P,S,F,D,W,C;
const float H=.37;
${NOISE}
float ridge(float x,float k,float o){return fbm(vec2(x*k+o,o));}
float stars(vec2 u){vec2 g=u*46.;vec2 id=floor(g);float h=hash(id);vec2 off=vec2(hash(id+3.1),hash(id+7.7))-.5;
  return smoothstep(.10,.0,length(fract(g)-.5-off*.7))*step(.9,h)*(.45+.55*sin(T*(1.+h*2.)+h*40.));}
${world}
// Raked sand with a few rocks: a river of stone that waits for the real one.
const vec3 S0=${v(k.s0)},S1=${v(k.s1)};
vec3 bed(vec2 u,float a){
  float x0=a*.52,dep=H-u.y,z=.10/(dep+.018);
  vec2 g=vec2((u.x-x0)*z,z);
  vec2 st[4];st[0]=vec2(.020,.36);st[1]=vec2(.245,.62);st[2]=vec2(.500,.80);st[3]=vec2(.040,.92);
  float sz[4];sz[0]=.034;sz[1]=.050;sz[2]=.062;sz[3]=.040;
  float line=g.y+.016*sin(g.x*13.+1.)+.007*sin(g.x*31.),ring=0.;
  float shade=0.;
  for(int i=0;i<4;i++){
    vec2 q=g-st[i];float d=length(q*vec2(1.,.8)),r=sz[i]*2.45;
    float in1=smoothstep(r+.0015,r-.0015,d);
    line=mix(line,d*1.02,in1);ring=max(ring,smoothstep(.006,.0,abs(d-r)));
    shade=max(shade,smoothstep(1.25,.45,length((q-vec2(-.7,-.12)*sz[i])/vec2(sz[i]*1.5,sz[i]*.85))));
  }
  float fine=smoothstep(.72,.32,z);
  float wave=sin(line*6.2831/.0165);
  float light=.50+.22*wave*fine*(1.-ring*.9)+.10*(fbm(g*vec2(9.,16.))-.5)+.05*(noise(u*R.y*.6)-.5)*fine;
  float li=exp(-pow((u.x-a*${k.lx.toFixed(2)})*1.1,2.));
  light+=.34*li*(1.-dep)+.10*smoothstep(.25,0.,dep)-.16*ring*fine;
  light*=1.-.55*shade;
  vec3 c=mix(S0,S1,clamp(light,0.,1.));
  // the rocks stand up from the sand
  for(int i=0;i<4;i++){
    float zz=st[i].y,fy=H-(.10/zz-.018),fx=x0+st[i].x/zz,s=sz[i]/zz;
    vec2 q=(u-vec2(fx,fy))/s;
    float fi=float(i),an=atan(q.y+.12,q.x);
    float edge=.80+.30*noise(vec2(an*1.5+fi*5.,fi))+.10*noise(vec2(an*5.,fi*3.));
    float hgt=.80+.22*sin(fi*2.4+1.);
    vec2 e=vec2(q.x,q.y>-.12?(q.y+.12)/hgt:(q.y+.12)*2.6);
    float r=length(e)/edge;
    if(r<1.02){
      vec3 n=normalize(vec3(e*1.05+(vec2(fbm(q*2.6+fi*9.),fbm(q*2.6+fi*9.+4.))-.47)*1.5,sqrt(max(0.,1.-r*r))+.18));
      float l=max(0.,dot(n,normalize(vec3(.50,.72,.38))));
      vec3 rk=mix(S0*.42,S1*.80,pow(l,1.5))*(.78+.40*fbm(q*7.+fi));
      rk=mix(rk,S0*.45,smoothstep(.05,-.22,q.y)*.6);
      c=mix(c,rk,smoothstep(1.02,.97,r));
    }
  }
  float mist=fbm(vec2(u.x*1.3-T*.03,u.y*5.));
  return mix(c,mix(S0,S1,.16+.26*mist),smoothstep(.16,.0,dep)*(.55+.3*mist));
}
${water}
void main(){
  float a=R.x/R.y;vec2 u=gl_FragCoord.xy/R.y;vec3 c;
  ${w.own ? "c=picture(u,a);" : `
  if(u.y>H)c=world(u,a);
  else{
    float dep=(H-u.y)/H;
    if(D<=0.)c=bed(u,a);
    else if(D>=1.)c=water(u,a);
    else{
      // the first wave runs down the bed towards us
      float n=fbm(vec2(u.x*7.,dep*5.-T*.8)),f=D*1.75-dep-.20*abs(u.x-a*.52)-.22*(n-.5)-.02;
      float m=mix(smoothstep(-.012,.012,f),D,C);
      c=mix(bed(u,a)*(1.-.45*smoothstep(-.10,0.,f)*(1.-C)),water(u,a),m);
      float fo=smoothstep(.13,.0,f-.015)*smoothstep(-.006,.010,f)*smoothstep(.30,.66,fbm(vec2(u.x*34.,dep*46.-T*2.))+.42*smoothstep(.05,.0,f));
      c=mix(c,${v(k.li)},fo*.9*(1.-C));
    }
  }`}
  c=mix(c,mix(S0,S1,${w.light ? ".75" : ".34"}),exp(-abs(u.y-H-.006)*17.)*min(1.,.66+.60*fbm(vec2(u.x*2.2-T*.04,u.y*7.)))*(1.-D));
  c*=1.-${w.light ? ".07" : ".28"}*pow(abs(u.x/a-.5)*2.,3.);
  gl_FragColor=vec4(c,1.);
}`;
};

/** What we see: the world, the characters, and the water in front of it. */
const GLASS = `precision highp float;
uniform vec2 R;uniform sampler2D X,Y,O,K;
uniform float T,L,A,B,Bo,G,Wp,Kv,Kd,Kc,Ke,Film,Fl,Li,Pr,Lx,Hot,M;
uniform vec3 Sh,Dp,Lc,Gr,Kt,Ha;uniform vec4 Ri,Ro;uniform vec2 Wc;
const float H=.37;
${NOISE}
float wave(float x){float a=R.x/R.y,m=x/a-.6;return L+A*(.50*sin(x*4.1+T*1.9)+.32*sin(x*8.3-T*2.7+1.3)+.18*sin(x*15.7+T*3.9+.7))+B*(x/a-.5)+Bo*(m*m*4.-.35);}
float caus(vec2 p,float t){
  p=mod(p*6.2831,6.2831)-250.;vec2 i=p;float c=1.;
  for(int n=0;n<4;n++){float q=t*(1.-3.5/float(n+1));
    i=p+vec2(cos(q-i.x)+sin(q+i.y),sin(q-i.y)+cos(q+i.x));
    c+=1./length(vec2(p.x/(sin(i.x+q)/.005),p.y/(cos(i.y+q)/.005)));}
  c=1.17-pow(c/4.,1.4);return min(1.5,pow(abs(c),8.));}
// distance to the two nearest points: bubbles in the foam
vec2 cell(vec2 p){vec2 b=floor(p),f=p-b;vec2 d=vec2(9.);
  for(int j=-1;j<2;j++)for(int i=-1;i<2;i++){vec2 g=vec2(float(i),float(j)),o=b+g;
    float r=length(g+vec2(hash(o),hash(o+5.3))*.8+.1-f);
    if(r<d.x)d=vec2(r,d.x);else if(r<d.y)d.y=r;}
  return d;}
vec3 drained(vec3 c,float g){float l=dot(c,vec3(.3,.55,.15));return mix(c,l*Gr*1.02,g*.64);}
vec3 scene(vec2 u,float g){
  float a=R.x/R.y;vec2 q=vec2(u.x/a,u.y);q=1.-abs(1.-abs(q));
  vec3 c=texture2D(X,q).rgb;
  if(Wp<1.){float r=length(u-Wc)-Wp*2.1,e=.03*(noise(u*9.)-.5);c=mix(c,texture2D(Y,q).rgb,smoothstep(-.02,.02,r+e));c+=Lc*smoothstep(.035,.0,abs(r+e))*.5*(1.-Wp);}
  c=drained(c,g)*mix(1.,mix(.90,.98,Li),g);
  vec4 o=texture2D(O,q);
  return c*(1.-o.a)+o.rgb;
}
// characters of water: they bend what is behind them and carry light at their edge
vec3 signs(vec3 c,vec2 u,float line,float g){
  vec2 q=(u-vec2(.800,.295))/vec2(.31,.62);
  if(Kv<=0.||q.x<-.1||q.x>1.1||q.y<-.05||q.y>1.05)return c;
  vec2 w=vec2(noise(u*15.+T*.30),noise(u*15.+9.-T*.26))-.5;
  q+=w*(.020+Kd*.22)+vec2(sin(u.y*38.+T*2.),0.)*(.0035+Kd*.05);
  q=clamp(q,0.,1.);
  vec4 t=texture2D(K,q);
  float rev=mix(smoothstep(t.g-.02,t.g+.05,Kv*1.10),Kv,Ke),cut=mix(1.,smoothstep(.012,-.03,u.y-line),Kc);
  rev*=cut*(1.-smoothstep(.55,1.,Kd));
  float hair=clamp((t.a*255.-40.)/200.,0.,1.);
  float ink=smoothstep(.40,.60,t.r+(hair-.6)*.16)*rev*smoothstep(.05,.42,hair);
  vec2 e=vec2(.018,.009);
  vec2 n=vec2(texture2D(K,q+vec2(e.x,0.)).b-texture2D(K,q-vec2(e.x,0.)).b,texture2D(K,q+vec2(0.,e.y)).b-texture2D(K,q-vec2(0.,e.y)).b);
  c=mix(c,mix(c,Ha,.62),smoothstep(.02,.55,t.b)*rev*.80);
  float ca=caus(u*1.3+w*.06,T*.45);
  vec3 body=scene(u-n*.10,g);
  body=mix(body,Kt,mix(.60,.84,Li)+.14*hair)*(mix(.74,.92,Li)+mix(.36,.10,Li)*hair);
  body+=mix(Lc*.34*ca,Lc*.16*ca,Li)+Lc*.05*sin(u.y*9.-u.x*5.-T*1.3);
  // a fine wet edge instead of a thick one
  float rim=smoothstep(.45,.62,t.r)*smoothstep(1.,.70,t.r);
  body+=Lc*rim*mix(.34,.10,Li)*(.5+.5*smoothstep(-.1,.2,dot(n,vec2(-.62,-.78))));
  float wet=smoothstep(.12,.0,abs(t.g-Kv*1.10))*step(Kv,.999)*(1.-Ke);
  body+=Lc*wet*.45;
  return mix(c,body,ink*.96);
}
void main(){
  float a=R.x/R.y;vec2 u=gl_FragCoord.xy/R.y,u0=u;vec3 glow=vec3(0.);
  // the wave that runs outward when the surface bursts
  if(Ri.w>0.){vec2 d=u-Ri.xy;float r=length(d)+.05*(fbm(d*4.+2.)-.47),k=(r-Ri.z)*11.,w=exp(-k*k)*Ri.w*smoothstep(.06,.35,Ri.z);u-=d/max(r,.001)*w*.11*sin(k*2.2+1.);glow+=Lc*Ri.w*smoothstep(.06,.35,Ri.z)*(exp(-pow((k-.55)*5.,2.))*.42+exp(-pow((k+.35)*7.,2.))*.16)*smoothstep(.15,.75,fbm(d*3.+5.));}
  // the last ripple lies flat on the water
  if(Ro.w>0.&&u.y<H){vec2 d=(u-Ro.xy)*vec2(1.,3.7);float r=length(d),s=0.;
    for(int i=0;i<3;i++){float k=(r-Ro.z+float(i)*.075)*44.;s+=(1.-.28*float(i))*exp(-k*k)*sin(k*1.6+.5);}
    s*=Ro.w*smoothstep(0.,.05,H-u.y);u.y+=s*mix(.050,.020,Pr);u.x+=s*mix(.02,.006,Pr);glow+=Lc*max(s,0.)*mix(.26,.26,Li)-vec3(.07)*max(-s,0.)*mix(.6,1.,Li);}
  if(M>0.&&u.y<H){float dx=(u0.x-a*Lx+(noise(vec2(u.y*60.,T*.2))-.5)*.10),dp=(H-u.y)/H;
    glow+=Lc*M*mix(.34,.16,Li)*exp(-dx*dx*mix(150.,30.,dp))*smoothstep(.42,.66,fbm(vec2(u.x*5.,50.*pow(dp,.7)+T*.12)))*smoothstep(0.,.06,dp);}
  // what still runs down the glass
  if(Film>0.){float f=fbm(vec2(u.x*17.,u.y*2.2+T*1.5)),f2=fbm(vec2(u.x*26.+3.,u.y*4.+T*2.6));u.x+=(f-.47)*.085*Film;u.y+=(f2-.47)*.05*Film;glow+=Lc*smoothstep(.62,.78,f2*.6+f*.45)*Film*.22;}
  float s=wave(u0.x),d=s-u0.y,px=1./R.y;
  // how much of the surface itself we see: from above while it's low, from below later on
  float th=clamp((.50-L)*.15,-.060,.062);
  float back=s+th+A*.22*sin(u0.x*11.+T*2.3)+A*.10*sin(u0.x*23.-T*3.1);
  float under=smoothstep(-px,px,d);
  vec2 v=u;float ca=0.;
  if(d>-px){
    vec2 w=vec2(fbm(u0*vec2(5.,7.)+vec2(T*.35,T*.22)),fbm(u0*vec2(5.,7.)+vec2(7.-T*.28,T*.31)))-.47;
    float near=exp(-d*16.);
    v=vec2(a*.5,.45)+(u-vec2(a*.5,.45))*.95+w*(.050+.10*near)+vec2(0.,.085*near);
  }
  float g=G*(1.-under)*smoothstep(-.02,.42,-d);  // colour comes back just above the surface too
  g=mix(G,g,smoothstep(-.14,.04,L));
  vec3 c=signs(scene(v,g),v,s,g);
  if(d>-px){
    float deep=1.-exp(-max(d,0.)*1.9);
    vec3 tint=mix(Sh,Dp,smoothstep(0.,.95,d));
    vec3 q=mix(c*mix(mix(vec3(1.),Sh*1.9,.55),vec3(1.),Li),tint,mix(.34,.40,Li)+mix(.40,.34,Li)*deep);
    // flames keep their warmth under water
    vec4 fl=texture2D(O,clamp(vec2(v.x/a,v.y),0.,1.));q=mix(q,fl.rgb,clamp((fl.r-fl.b)*1.1,0.,.62)*fl.a);
    // light: a net on everything, and shafts from where the moon stands
    vec2 cp=u0*vec2(1.,1.35)+(v-u)*1.6;
    ca=caus(cp*.95+vec2(T*.012,0.),T*.42+4.)*.75+caus(cp*1.9+.3,T*.55)*.35;
    vec2 m=u0-vec2(a*Lx,s+.42);float an=atan(m.x,-m.y);
    float ray=smoothstep(.40,.74,fbm(vec2(an*7.5+T*.05,T*.16)))*.75+smoothstep(.45,.75,fbm(vec2(an*19.-T*.07,T*.2+5.)))*.35;
    ray*=exp(-max(d,0.)*1.7)*smoothstep(1.5,.2,abs(an))*smoothstep(0.,.05,d);
    vec3 lit=Lc*(ca*(.10+.48*exp(-d*3.1))+ray*.42);
    if(Pr>.5)lit=Lc*(smoothstep(.16,.20,ca)*.16*exp(-d*1.2)+smoothstep(.30,.34,ray)*.10);
    q+=lit*mix(1.,.42,Li)*(1.+Hot*.8);
    q+=Lc*exp(-max(d,0.)*24.)*mix(.30,.22,Li);
    // motes drift in the light
    vec2 mp=u0*vec2(17.,17.)+vec2(T*.25,-T*.12)+vec2(0.,sin(u0.x*5.+T*.4)*.4),mi=floor(mp);float mh=hash(mi);
    q+=Lc*smoothstep(.055,.0,length(fract(mp)-.5-(vec2(hash(mi+2.),hash(mi+4.))-.5)*.7))*step(.62,mh)*(.35+.35*sin(T*1.3+mh*30.))*mix(.8,.7,Li);
    c=mix(c,q,under);
  }
  // the surface itself
  float lo=min(s,back),hi=max(s,back);
  if(s>-.12&&u0.y>lo-.02&&u0.y<hi+.05){
    float in1=smoothstep(lo-px,lo+px,u0.y)*smoothstep(hi+px,hi-px,u0.y);
    float k=clamp((u0.y-s)/(abs(back-s)+.0005)*sign(back-s),0.,1.);   // 0 at the glass, 1 far away
    float per=1./(1.25-k),rip=fbm(vec2(u0.x*8.*(1.+k*1.7)+T*.5,k*5.*per+T*.7)),r2=fbm(vec2(u0.x*21.*(1.+k)-T*.8,k*11.*per));
    vec3 sky=scene(vec2(u0.x+(rip-.47)*.14,th>0.?s+.13+.32*(1.-k)+(rip-.47)*.2:s-.10-.2*(1.-k)+(rip-.47)*.2),G*.4);
    vec3 top=th>0.?mix(Sh*mix(.75,1.,Li),sky,.30+.40*k):mix(mix(Sh,Lc,.30),sky,.38);
    top+=Lc*smoothstep(.50,.68,rip*.55+r2*.5)*mix(.60,.40,Li)*(Pr>.5?.4:1.);
    top*=1.-.22*smoothstep(.35,.0,k)*(1.-Li);
    c=mix(c,top,in1*.90);
    if(Pr<.5)c+=Lc*smoothstep(1.6*px,0.,abs(u0.y-back))*.28;
  }
  // foam line where it touches the glass
  if(s>-.12&&abs(d)<.12){
    float rough=.35+14.*A,pat=fbm(vec2(u0.x*6.-T*.35,T*.25));
    float wide=(.004+.030*smoothstep(.36,.70,pat)*rough);
    vec2 fp=vec2(u0.x-T*.018,d);
    if(Pr>.5){
      float fi=wide*.9+.010+.010*abs(sin(u0.x*52.+sin(u0.x*19.)*2.))*(.5+pat);
      c=mix(c,vec3(.985,.96,.89),smoothstep(fi+px,fi-px,d)*smoothstep(-px,px,d));
      c=mix(c,vec3(.07,.13,.26),clamp(smoothstep(1.9*px,.7*px,abs(d))+smoothstep(1.5*px,.4*px,abs(d-fi))*.85,0.,1.));
    }else{
      vec2 c1=cell(fp*vec2(64.,74.)),c2=cell(fp*vec2(150.,170.)+7.);
      float fa=smoothstep(wide*1.15,wide*.25,abs(d-wide*.28));
      float bub=smoothstep(.02,.20,c1.y-c1.x)*.45+smoothstep(.50,.12,c2.x)*.35+smoothstep(.16,.0,c1.y-c1.x)*.55;
      c=mix(c,mix(Lc,vec3(1.),.35),fa*clamp(bub,0.,1.)*mix(.74,.85,Li));
      c+=Lc*(smoothstep(2.2*px,.2*px,abs(d))*.85+exp(-abs(d)*130.)*.22)*mix(1.,.6,Li);
      c=mix(c,Dp,smoothstep(.0,.004,d)*smoothstep(.013,.004,d)*(1.-fa)*mix(.42,.12,Li));
    }
  }
  c+=glow+Lc*Fl*(.25+.75*exp(-length((u0-vec2(1.04,.60))*vec2(1.,1.3))*2.4));
  // ground for the words
  vec2 tq=(u0-vec2(.36,.17))/vec2(.62,.36);
  c=mix(c,Ha,mix(.50,.46+.26*Pr,Li)*exp(-dot(tq,tq)*1.5));
  gl_FragColor=vec4(c,1.);
}`;

let api, gl, glass, gu, look = LOOK.keiryu, calm = false, dark = true;
let world, worlds = {}, pic = [], front, ox, oc, OS = 1, kTex, oTex, K = { foam: [1, 1, 1], halo: [0, 0, 0] };
const a = 860 / 560, H = 353, lerp = (x, y, k) => x + (y - x) * k, cl = (x, l = 0, h = 1) => Math.min(h, Math.max(l, x));
const ease = (x, e0 = 0, e1 = 1) => { x = cl((x - e0) / (e1 - e0)); return x * x * (3 - 2 * x); };
let st = "welcome", ts = 0, p = 0, time = 0, due = false, hover = 0, over = false;
// everything that moves, in one place
const V = { T: 40, P: 3, S: 1, F: 0, D: 0, W: 0, G: 1, L: -.2, A: 0, B: 0, Bo: 0, Kv: 0, Kd: 0, Kc: 0, Film: 0, Fl: 0, Wp: 1, lan: 0, M: 0 };
const ring = [1.03, .6, 0, 0], last = [1.07, .13, 0, 0];
let wc = [1, 0];

// The app's own river isn't needed under ours. With another kind of canvas there it isn't even begun.
document.querySelector("#scene .back")?.getContext("2d");

// A picture's program takes a fast graphics card 3 to 7 seconds to build, and asking about it makes
// the whole window wait. So it's begun, asked about only once it's ready, and a still shows until then.
let side, wanted = null;
const ready = x => !side || gl.getProgramParameter(x.pr, side.COMPLETION_STATUS_KHR);
const begin = src => {
  const pr = gl.createProgram();
  for (const [k, s] of [[gl.VERTEX_SHADER, VERT], [gl.FRAGMENT_SHADER, src]]) {
    const o = gl.createShader(k); gl.shaderSource(o, s); gl.compileShader(o);
    gl.attachShader(pr, o);
  }
  gl.bindAttribLocation(pr, 0, "p"); gl.linkProgram(pr);
  return { pr, u: null };
};
const finish = x => {
  if (x.u) return;
  if (!gl.getProgramParameter(x.pr, gl.LINK_STATUS)) throw new Error("idea a: " + (gl.getAttachedShaders(x.pr) || []).map(s => gl.getShaderInfoLog(s)).join() + gl.getProgramInfoLog(x.pr));
  const u = {}, n = gl.getProgramParameter(x.pr, gl.ACTIVE_UNIFORMS);
  for (let i = 0; i < n; i++) { const y = gl.getActiveUniform(x.pr, i).name; u[y] = gl.getUniformLocation(x.pr, y); }
  x.u = u;
};
const prepare = w => worlds[w.id] ||= Object.assign(begin(worldFrag(w, LOOK[w.id] || LOOK.keiryu)), { id: w.id, grey: w.grey.split(",").map(Number) });
/** Every frame: what has become ready is put to use. */
function arrive() {
  if (!gl) return;
  if (!gu) {
    if (!ready(glass)) return;
    try { finish(glass); gu = glass.u; } catch (e) { console.error(e); gl = null; if (wanted) wanted.then(); return; }
  }
  if (wanted && ready(worlds[wanted.w.id])) { const { w, then } = wanted; wanted = null; change(w, then); }
  // the other waters, one after the other, while somebody reads
  if (world && !wanted && st === "welcome" && !calm && Object.values(worlds).every(ready)) {
    const w = WATERS.find(w => !worlds[w.id]); if (w) prepare(w);
  }
}
function change(w, then) {
  const before = world;
  try { finish(worlds[w.id]); world = worlds[w.id]; } catch (e) { console.error(e); }
  then();
  dark = !w.light; look = LOOK[w.id] || LOOK.keiryu; K = { foam: rgb("--foam"), halo: rgb("--halo") }; bubblePicture();
  if (world) api.win.classList.add("a-on");
  if (before && before !== world) { // the new water spreads from its button
    pic.reverse(); V.Wp = calm ? .999 : 0;
    const b = [...document.querySelectorAll("#waters0 button")].find(x => x.title.startsWith(w.name)), r = b?.getBoundingClientRect(), o = api.win.getBoundingClientRect();
    if (r) wc = [(r.x + 12 - o.x) / 560, 1 - (r.y + 12 - o.y) / 560];
  }
}
const texture = () => {
  const t = gl.createTexture(); gl.bindTexture(gl.TEXTURE_2D, t);
  for (const [k, v] of [[gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE], [gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE], [gl.TEXTURE_MIN_FILTER, gl.LINEAR], [gl.TEXTURE_MAG_FILTER, gl.LINEAR]]) gl.texParameteri(gl.TEXTURE_2D, k, v);
  return t;
};
const rgb = name => {
  const s = getComputedStyle(document.documentElement).getPropertyValue(name).trim();
  return [0, 1, 2].map(i => parseInt(s.length < 7 ? s[i + 1].repeat(2) : s.slice(1 + i * 2, 3 + i * 2), 16) / 255);
};

// ---------- the characters ----------
// Where the brush goes, in writing order. The letters' shape comes from the font.
const STROKES = [
  [[.07, .25], [.93, .24]], [[.49, .03], [.47, .22], [.32, .42], [.05, .57]], [[.53, .25], [.68, .42], [.96, .56]],
  [[.27, .50], [.75, .50]], [[.50, .40], [.50, .66]], [[.05, .71], [.96, .70]], [[.34, .58], [.33, .76], [.13, .97]], [[.67, .57], [.67, .98]],
  [[.12, .07], [.26, .18]], [[.04, .31], [.19, .42]], [[.07, .95], [.29, .50]], [[.60, .01], [.60, .16]], [[.31, .18], [.96, .18]], [[.57, .20], [.41, .42], [.86, .38]],
  [[.72, .27], [.91, .47]], [[.43, .52], [.40, .76], [.25, .97]], [[.62, .52], [.62, .93]], [[.80, .52], [.80, .90], [.98, .90], [.98, .74]]];
function letters() {
  const W = 512, N = 1024, S = 424, c = document.createElement("canvas"); c.width = W; c.height = N;
  const x = c.getContext("2d", { willReadFrequently: true }), box = i => [(W - S) / 2, 64 + i * (S + 24)];
  const glyphs = blur => {
    x.fillStyle = "#000"; x.fillRect(0, 0, W, N);
    x.filter = `blur(${blur}px)`; x.fillStyle = x.strokeStyle = "#fff"; x.lineWidth = 9; x.lineJoin = "round";
    x.font = `600 ${S}px "Shippori JP","Yu Mincho",serif`; x.textAlign = "center"; x.textBaseline = "alphabetic";
    [..."奔流"].forEach((g, i) => { const [, y] = box(i); x.fillText(g, W / 2, y + S * .87); x.strokeText(g, W / 2, y + S * .87); });
    x.filter = "none"; return x.getImageData(0, 0, W, N).data;
  };
  const m = glyphs(2.2), b = glyphs(11);
  x.fillStyle = "#777"; x.fillRect(0, 0, W, N); x.lineCap = "round"; x.lineWidth = S * .15;
  // later strokes first, so that the earlier one wins where they cross
  for (let i = STROKES.length - 1; i >= 0; i--) {
    const [bx, by] = box(i < 8 ? 0 : 1), s = STROKES[i].map(([u, v]) => [bx + u * S, by + v * S]);
    const t0 = (i + (i > 7 ? .8 : 0)) / 18.8, t1 = t0 + .0528, seg = [];
    for (let j = 1; j < s.length; j++) for (let k = 0; k < 14; k++) seg.push([0, 1].map(q => [0, 1].map(d => lerp(s[j - 1][d], s[j][d], (k + q) / 14))));
    for (let j = seg.length - 1; j >= 0; j--) {
      const v = Math.round(lerp(t0, t1, j / seg.length) * 235); x.strokeStyle = `rgb(${v},${v},${v})`;
      x.beginPath(); x.moveTo(...seg[j][0]); x.lineTo(...seg[j][1]); x.stroke();
    }
  }
  const g = x.getImageData(0, 0, W, N), d = g.data;
  // the hairs of the brush: each runs along the whole stroke, and some dry out before its end
  x.fillStyle = "#ccc"; x.fillRect(0, 0, W, N); x.lineCap = "butt"; seed = 11;
  for (let i = STROKES.length - 1; i >= 0; i--) {
    const [bx, by] = box(i < 8 ? 0 : 1), s = STROKES[i].map(([u, v]) => [bx + u * S, by + v * S]), path = [], w = S * .155, n = 34;
    for (let j = 1; j < s.length; j++) for (let k = j > 1 ? 1 : 0; k <= 12; k++) path.push([lerp(s[j - 1][0], s[j][0], k / 12), lerp(s[j - 1][1], s[j][1], k / 12)]);
    const at = path.map((q, j) => { const m = path[Math.max(0, j - 4)], o = path[Math.min(path.length - 1, j + 4)], l = Math.hypot(o[0] - m[0], o[1] - m[1]) || 1; return [(m[1] - o[1]) / l, (o[0] - m[0]) / l]; });
    for (let h = 0; h < n; h++) {
      const off = (h / (n - 1) - .5) * w, b = rnd(.62, 1), end = rnd(.50, 1.5), gap = rnd(.25, .5); x.lineWidth = w / n * 1.5;
      for (let j = 1; j < path.length; j++) {
        const k = j / path.length, v = Math.round(255 * b * (1 - ease(k, end, end + gap) * .95)); x.strokeStyle = `rgb(${v},${v},${v})`;
        x.beginPath(); x.moveTo(path[j - 1][0] + at[j - 1][0] * off, path[j - 1][1] + at[j - 1][1] * off); x.lineTo(path[j][0] + at[j][0] * off, path[j][1] + at[j][1] * off); x.stroke();
      }
    }
  }
  x.filter = "blur(1.1px)"; x.drawImage(c, 0, 0); x.filter = "none";
  const hairs = x.getImageData(0, 0, W, N).data;
  for (let i = 0; i < d.length; i += 4) { d[i + 1] = d[i]; d[i] = m[i]; d[i + 2] = b[i]; d[i + 3] = 40 + hairs[i] * .784; }
  gl.bindTexture(gl.TEXTURE_2D, kTex);
  gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, true); gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, g);
}

// ---------- the lanterns ----------
// A paper box on a small raft. 0, 0 is the middle of the raft at the waterline.
let litImg, coldImg; const LW = 72, LH = 84, LX = 34, LY = 72, LQ = 4;
function lanternPicture(lit) {
  const c = document.createElement("canvas"); c.width = LW * LQ; c.height = LH * LQ;
  const x = c.getContext("2d"); x.scale(LQ, LQ); x.translate(LX, LY);
  const poly = (f, ...q) => { x.fillStyle = f; x.beginPath(); q.forEach(v => x.lineTo(...v)); x.closePath(); x.fill(); };
  const wood = lit ? ["#7a4524", "#4a2614", "#2c150b"] : ["#6b5a4c", "#43382f", "#2a231e"];
  // raft
  poly(wood[0], [-24, -3], [8, 2], [29, -7], [-2, -11]);
  poly(wood[1], [-24, -3], [8, 2], [8, 6.5], [-24, 1.5]);
  poly(wood[2], [8, 2], [29, -7], [29, -2.5], [8, 6.5]);
  const A = [-17.5, -4], B = [7.5, 0], C = [22, -7], top = 41, up = (q, h = top) => [q[0] * 1.04, q[1] - h], E = [-3, -11];
  // the far walls, seen over the near edge
  poly(lit ? "#ffd27e" : "#6f7d80", up(A), up(E), up(C), [C[0] * 1.04, C[1] - top + 6], [A[0] * 1.04, A[1] - top + 6]);
  const face = (f, hot, q0, q1, s) => {
    x.save(); x.beginPath(); [q0, q1, up(q1), up(q0)].forEach(v => x.lineTo(...v)); x.closePath(); x.clip();
    const gr = x.createRadialGradient(hot[0], hot[1], 1, hot[0], hot[1], 34); f.forEach((k, i) => gr.addColorStop(i / (f.length - 1), k));
    x.fillStyle = gr; x.fillRect(-40, -70, 80, 90);
    x.globalAlpha = .10; x.strokeStyle = lit ? "#a24b16" : "#26302f"; x.lineWidth = .5;
    for (let i = 0; i < 9; i++) { const k = i * 4.7 + s; x.beginPath(); x.moveTo(q0[0] - 2, q0[1] - k); x.quadraticCurveTo((q0[0] + q1[0]) / 2, (q0[1] + q1[1]) / 2 - k + Math.sin(i * 3 + s) * 2, q1[0] + 2, q1[1] - k); x.stroke(); }
    x.restore();
  };
  if (lit) { face(["#fffbe6", "#ffe3a0", "#ffb75c", "#ee8236"], [-4, -15], A, B, 1); face(["#fff0c0", "#ffc670", "#f08c3c", "#c95a22"], [8, -15], B, C, 2.4); }
  else { face(["#b9c2bd", "#a3adaa", "#8b9797"], [-4, -26], A, B, 1); face(["#8a9796", "#758383", "#5f6d6e"], [8, -26], B, C, 2.4); }
  // the sign for "flow" on the paper
  x.save(); x.transform(1, .16, 0, 1, -5.2, -14.6); x.font = '600 17px "Shippori JP","Yu Mincho",serif'; x.textAlign = "center"; x.fillStyle = lit ? "rgba(122,38,10,.82)" : "rgba(40,48,48,.6)"; x.fillText("流", 0, 0); x.restore();
  // frame
  x.strokeStyle = lit ? "#6e3514" : "#463c33"; x.lineCap = "round"; x.lineJoin = "round";
  const l = (w, ...q) => { x.lineWidth = w; x.beginPath(); q.forEach(v => x.lineTo(...v)); x.stroke(); };
  l(.8, up(A), up(E), up(C)); l(1.3, up(A), up(B), up(C)); l(1.5, A, B, C); for (const q of [A, B, C]) l(1.35, q, up(q));
  return c;
}
const soft = (x, X, Y, r, c, k, sy = 1) => {
  if (k <= .004) return;
  x.save(); x.translate(X, Y); x.scale(1, sy);
  const g = x.createRadialGradient(0, 0, 0, 0, 0, r);
  g.addColorStop(0, `rgba(${c},${k})`); g.addColorStop(.35, `rgba(${c},${k * .42})`); g.addColorStop(1, `rgba(${c},0)`);
  x.fillStyle = g; x.fillRect(-r, -r, 2 * r, 2 * r); x.restore();
};
/** One lantern. lit 0..1, wet: its reflection, al: how much of it is there. */
function lantern(x, X, Y, s, turn, lit, wet, al, seed) {
  if (al <= .01 || !litImg) return;
  const fl = .90 + .07 * Math.sin(time * 6.1 + seed * 9) + .03 * Math.sin(time * 13.7 + seed * 4), g = dark ? 1 : .55;
  x.save(); if (dark) x.globalCompositeOperation = "lighter";
  soft(x, X, Y - 22 * s, 108 * s, "255,158,70", .50 * lit * al * fl * g);
  soft(x, X, Y + 10 * s, 92 * s, "255,150,60", .42 * lit * al * wet * fl * g, .42);
  x.restore();
  if (wet > 0) { // light broken up by the ripples
    x.save(); x.globalAlpha = al * wet * (.16 + .62 * lit) * (dark ? 1 : .75);
    for (let k = 0; k < 11; k++) {
      const y = Y + (6 + k * 4.6) * s, w = (21 - k * 1.25) * s * (.72 + .28 * Math.sin(time * 2.6 + k * 1.9 + seed)), dx = Math.sin(time * 1.9 + k * 1.15 + seed * 3) * (1.2 + k * .42) * s;
      x.fillStyle = lit > .4 ? `rgba(255,${206 - k * 8},${128 - k * 7},${.72 * (1 - k / 11)})` : `rgba(150,170,172,${.5 * (1 - k / 11)})`;
      x.beginPath(); x.ellipse(X + dx, y, w, 1.5 * s, 0, 0, 7); x.fill();
    }
    x.restore();
  }
  x.save(); x.translate(X, Y); x.rotate(turn); x.scale(s, s);
  x.globalAlpha = al; x.drawImage(coldImg, -LX, -LY, LW, LH);
  x.globalAlpha = al * cl(lit * 1.05); x.drawImage(litImg, -LX, -LY, LW, LH);
  x.restore();
}
// They come from under the fall towards us. z: how far away.
const ZF = 8.2, fleet = [.86, .30, 1.0, .12, .62, .44, .95, .22].map((k, i) => ({ X: 30 + k * 420, z: 1.25 + i * .98, i, out: 1 }));
const floatAt = l => [452 + l.X / l.z, H + 4 + 178 / l.z, 1.42 / l.z];

// ---------- bubbles and spray ----------
const bubbles = Array.from({ length: 74 }, (_, i) => ({ on: false, x: 0, y: 0, r: 0, w: i, pop: 0 })), spray = [];
let bub, drop, nextB = 0;
let seed = 7; const rnd = (l = 0, h = 1) => { seed = (seed * 16807) % 2147483647; return l + seed / 2147483647 * (h - l); };
function bubblePicture() {
  const c = document.createElement("canvas"); c.width = c.height = 96; const x = c.getContext("2d"); x.translate(48, 48);
  const col = look.li.map(v => v * 255 | 0).join();
  const g = x.createRadialGradient(0, 0, 18, 0, 0, 44); g.addColorStop(0, `rgba(${col},.02)`); g.addColorStop(.72, `rgba(${col},.12)`); g.addColorStop(.93, `rgba(${col},.75)`); g.addColorStop(1, `rgba(${col},0)`);
  x.fillStyle = g; x.beginPath(); x.arc(0, 0, 46, 0, 7); x.fill();
  x.strokeStyle = "rgba(255,255,255,.95)"; x.lineCap = "round"; x.lineWidth = 6; x.beginPath(); x.arc(0, 0, 30, 3.5, 4.5); x.stroke();
  x.globalAlpha = .5; x.lineWidth = 4; x.beginPath(); x.arc(0, 0, 32, .5, 1.2); x.stroke();
  bub = c;
  // a drop in the air: clear in the middle, light below, a glint above
  const e = document.createElement("canvas"); e.width = e.height = 64; const y = e.getContext("2d"); y.translate(32, 32);
  const h = y.createRadialGradient(5, 8, 2, 0, 0, 29); h.addColorStop(0, `rgba(${col},.95)`); h.addColorStop(.6, `rgba(${col},.55)`); h.addColorStop(.85, `rgba(${col},.42)`); h.addColorStop(1, `rgba(${col},0)`);
  y.fillStyle = h; y.beginPath(); y.arc(0, 0, 30, 0, 7); y.fill(); y.fillStyle = "#fff"; y.beginPath(); y.ellipse(-9, -10, 7, 4.5, -.7, 0, 7); y.fill();
  drop = e;
}
/** The height of the surface at X, the same sum as wave() in the shader. */
const surf = X => { const x = X / 560, m = x / a - .6, T = V.T; return 560 * (1 - (V.L + V.A * (.5 * Math.sin(x * 4.1 + T * 1.9) + .32 * Math.sin(x * 8.3 - T * 2.7 + 1.3) + .18 * Math.sin(x * 15.7 + T * 3.9 + .7)) + V.B * (x / a - .5) + V.Bo * (m * m * 4 - .35))); };
// the lantern that waits on the dry bed and is lifted by the water
const REST = [588, 452], rider = { x: REST[0], y: REST[1], turn: -.17, lit: .12, al: 1, fx: 0, fy: 0, up: 0, size: 1.2 };

function simulate(dt) {
  ts += dt; time += dt; V.T += dt * (calm ? 0 : 1);
  const to = (k, v, r) => { V[k] += (v - V[k]) * Math.min(1, dt * r); };
  hover += ((over ? 1 : 0) - hover) * Math.min(1, dt * 5);
  V.Wp = Math.min(1, V.Wp + dt / 1.1);
  V.Fl *= Math.exp(-dt * 2.6); V.Film = Math.max(0, V.Film - dt * .42);
  if (st === "welcome") {
    to("S", 1, 3); to("G", 1, 3); to("D", 0, 4); to("W", 0, 5); to("F", 0, 3); to("Kv", 0, 6); to("L", -.2, 3); to("A", 0, 3); to("lan", 0, 5); V.Bo = V.B = V.Kd = V.Kc = 0;
    for (const k of ["D", "Kv", "W", "lan"]) if (V[k] < .02) V[k] = 0;
  } else if (st === "work") {
    V.lan = V.Kv = 0;
    if (calm) { V.D = V.W = ease(p); V.G = V.S = 1 - p; V.F = .2; V.L = -.2; }
    else {
      V.W = ease(p, 0, .07); V.D = ease(p, .03, .22) * .6 + cl((p - .03) / .19) * .4;
      V.S = 1 - ease(p, 0, .12); V.F = lerp(.5, .95, p); to("G", 1 - .75 * p, 4);
      V.L = p < .10 ? lerp(-.16, .035, ease(p, .03, .10)) : lerp(.035, .86, (p - .10) / .90);
      V.A = .012 + .018 * ease(p, .05, .2) + .006 * Math.sin(ts * 1.1); V.B = .030 * Math.sin(ts * .9) * ease(p, .08, .25);
    }
  } else if (st === "done") {
    to("S", 0, 4); to("G", 0, 4); V.D = V.W = 1; V.Kd = V.Kc = 0;
    if (calm) { V.L = -.2; to("Kv", 1, 1.6); to("lan", 1, 1.6); to("F", .3, 2); }
    else {
      to("F", ts < 3.5 ? 1 : .62, 1.4);
      V.L = ts < .26 ? lerp(.86, .93, Math.sin(ts / .26 * 1.57)) : lerp(.93, -.98, Math.pow(cl(ts - .26), 1.75));
      V.A = .03 + .045 * ease(ts, 0, .5); V.B *= Math.exp(-dt * 3); V.Bo = .62 * ease(ts, .12, 1);
      V.lan = ease(ts, .5, 1.5);
      ring[2] = Math.max(0, ts - .20) * 1.15; ring[3] = ts > .2 ? Math.pow(cl(1 - (ts - .2) / 1.25), 1.3) : 0;
      const k = cl((ts - .55) / 2.1); V.Kv = k * .7 + .3 * ease(k);
    }
  } else if (st === "ask") {
    to("S", 0, 5); to("G", 0, 5); V.D = V.W = 1; to("F", .55, 2); V.L = -.2; V.A = V.Kd = V.Kc = 0; V.lan = Math.min(1, V.lan + dt * 1.5); V.Kv = Math.min(1, V.Kv + dt * 1.2);
  } else if (st === "removing") {
    V.F = lerp(.55, 0, ease(p, 0, .8)); V.S = ease(p, .25, 1); V.G = .22 * ease(p, .3, 1); V.W = 1 + ease(p, .62, .92);
    if (calm) { V.Kv = 1 - ease(p, .1, .7); V.L = -.2; }
    else {
      const top = .93; V.L = p < .16 ? lerp(-.14, top, ease(p, 0, .16)) : lerp(top, -.06, Math.pow((p - .16) / .84, .92));
      V.A = lerp(.024, .005, ease(p, .1, .9)); V.B = .02 * Math.sin(ts * 1.2) * (1 - p);
      V.Kc = p > .16 ? 1 : 0; V.Kd = .42 * ease(p, .12, .62); if (p > .66) V.Kv = 0;
    }
  } else { // gone
    V.S = V.D = 1; V.W = 2; V.lan = 0; to("F", 0, 2); to("G", .16, 1); to("A", 0, 2); V.L = Math.max(-.2, V.L - dt * .05); V.Kv = calm ? V.Kv * Math.exp(-dt * 3) : 0; if (V.Kv < .02) V.Kv = 0;
    const q = cl((ts - .35) / 7.5); last[2] = .02 + 1.05 * Math.pow(q, .72); last[3] = calm ? 0 : ease(q, 0, .03) * Math.pow(1 - q, 1.6);
  }
  if (st !== "gone") last[3] = 0;
  to("M", st === "gone" ? 1 : st === "removing" ? ease(p, .7, 1) * .8 : 0, 1.5); if (V.M < .01) V.M = 0;
  if (st !== "done") ring[3] = V.Film = 0;
  V.P += dt * (.22 + V.F * 1.9) * (1 - V.S) * (calm ? 0 : 1);

  // the waiting lantern
  const r = rider;
  if (st === "welcome") { r.x = REST[0]; r.y = REST[1]; r.turn = -.17; r.lit += (.50 + .10 * Math.sin(time * 1.5) + .5 * hover - r.lit) * Math.min(1, dt * 4); r.al = Math.min(1, r.al + dt * 2); r.up = 0; }
  else if (st === "work" && !calm) {
    const X = REST[0] + 46 * Math.sin(ts * .55) * ease(p, .12, .4), sl = Math.atan2(surf(X + 16) - surf(X - 16), 32);
    r.x = lerp(r.x, X, Math.min(1, dt * 6)); r.y = Math.min(REST[1], surf(r.x) + 3); r.up = V.D > .55 ? Math.min(1, r.up + dt * 2.2) : 0; const high = r.y < REST[1] - .5;
    r.turn += ((high ? sl * .75 : r.up ? .07 * Math.sin(time * 2.1) : -.17) - r.turn) * Math.min(1, dt * 5);
    r.lit += ((V.D > .5 ? 1 : .5) - r.lit) * Math.min(1, dt * 2); r.al = 1; r.size = 1.2; r.fx = r.x; r.fy = r.y;
  } else if (st === "work") { r.lit = lerp(.5, 1, p); r.up = p; r.x = REST[0]; r.turn = -.17; }
  else if (st === "done" && !calm) {
    const k = ease(ts, .18, 1.15), q = floatAt(fleet[0]); r.x = lerp(r.fx, q[0], k); r.y = lerp(r.fy, q[1], k) - 26 * Math.sin(k * 3.14); r.size = lerp(1.2, q[2], k);
    r.turn = .34 * Math.sin(k * 6.28) * (1 - k * .5); r.al = k < 1 ? 1 : 0;
  } else r.al = 0;

  // the others
  const v = calm ? 0 : st === "removing" ? lerp(.42, .12, p) : .16 + V.F * .34;
  if (V.lan > 0) for (const l of fleet) {
    if (!(st === "done" && ts < 1.15 && l.i === 0)) l.z -= v * dt * (.45 + .10 * l.z);
    if (l.z < .52) { l.z = ZF; l.X = 30 + 420 * rnd(); }
    l.out = st === "removing" ? 1 - ease(p, .10 + .065 * l.i, .22 + .065 * l.i) : 1;
  }
  // bubbles
  if (st === "work" && !calm && p > .1) {
    nextB -= dt * (10 + 22 * p);
    while (nextB < 0) {
      nextB += 1; const b = bubbles.find(q => !q.on); if (!b) break;
      b.on = true; b.pop = 0; b.r = rnd() < .16 ? rnd(5, 11) : rnd(1.2, 4.2); b.x = rnd() < .55 ? 440 + (rnd() - .5) * 190 : rnd(20, 840); b.y = 566 + rnd(0, 30); b.w = rnd(0, 6);
    }
  }
  for (const b of bubbles) if (b.on) {
    if (b.pop) { b.pop += dt * 4; if (b.pop > 1.9) b.on = false; continue; }
    b.w += dt * (3.2 - b.r * .12); b.y -= (38 + b.r * 11) * dt; b.x += Math.sin(b.w) * 15 * dt;
    if (b.y - b.r < surf(b.x) + 2) { if (st === "work") { b.pop = 1; b.y = surf(b.x); } else b.on = false; }
  }
  for (let i = spray.length - 1; i >= 0; i--) { const d = spray[i]; d.t += dt; d.vy += 620 * dt; d.x += d.vx * dt; d.y += d.vy * dt; if (d.y > 600 || d.t > 2.2) spray.splice(i, 1); }
}

function burst() {
  V.Fl = dark ? .42 : .22; V.Film = 1;
  for (let i = 0; i < 110; i++) { const x = rnd(0, 860), f = (x - 516) / 430; spray.push({ x, y: surf(x) + rnd(-6, 22), vx: f * rnd(120, 420) + rnd(-50, 50), vy: -rnd(20, 330) * (.4 + Math.abs(f)), r: Math.pow(rnd(), 2.2) * 4.4 + .8, t: -rnd(0, .12) }); }
}

// ---------- painting ----------
function paint() {
  due = false;
  const c = api.ctx; c.clearRect(0, 0, 860, 560);
  if (!gl || !world) return;
  // things that stand in the world: leaves from the app's own scene, and the lanterns
  ox.setTransform(1, 0, 0, 1, 0, 0); ox.clearRect(0, 0, oc.width, oc.height); ox.setTransform(OS, 0, 0, OS, 0, 0);
  if (V.lan > 0) for (const l of [...fleet].sort((m, n) => n.z - m.z)) {
    if (l.i === 0 && st === "done" && rider.al) continue;
    const [X, Y, s] = floatAt(l), bob = Math.sin(time * 1.6 + l.i * 2) * 2.2 * s;
    lantern(ox, X + Math.sin(time * .5 + l.i) * 7 * s, Y + bob, s, Math.sin(time * 1.15 + l.i * 1.7) * .055, l.out, 1, ease(ZF - l.z, 0, .9) * Math.min(1, l.out * 1.6) * V.lan, l.i);
  }
  const stands = st === "welcome" || st === "work" && (calm || rider.y >= REST[1] - .5);
  if (stands) { // and its shadow on the sand
    soft(ox, REST[0] - 10, REST[1] + 3, 42, dark ? "0,6,10" : "70,40,55", (dark ? .75 : .34) * (1 - rider.up), .24);
    lantern(ox, rider.x, REST[1] + Math.sin(time * 1.9) * 1.6 * rider.up, 1.2, rider.turn, rider.lit, rider.up, rider.al, 1);
  }
  if (front.width) ox.drawImage(front, 0, 0, 860, 560);
  gl.activeTexture(gl.TEXTURE2); gl.bindTexture(gl.TEXTURE_2D, oTex);
  gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, true); gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, true);
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, oc);

  // the world
  const now = pic[0]; gl.bindFramebuffer(gl.FRAMEBUFFER, now.fb); gl.viewport(0, 0, now.w, now.h); gl.useProgram(world.pr);
  const f = (u, k, v) => u[k] && gl.uniform1f(u[k], v);
  gl.uniform2f(world.u.R, now.w, now.h);
  for (const k of ["T", "P", "S", "F", "D", "W"]) f(world.u, k, V[k]);
  f(world.u, "C", calm ? 1 : 0);
  gl.drawArrays(gl.TRIANGLES, 0, 3);

  // and the water in front
  const g = gl.canvas; gl.bindFramebuffer(gl.FRAMEBUFFER, null); gl.viewport(0, 0, g.width, g.height); gl.useProgram(glass.pr);
  [pic[0].tex, pic[1].tex, oTex, kTex].forEach((t, i) => { gl.activeTexture(gl.TEXTURE0 + i); gl.bindTexture(gl.TEXTURE_2D, t); gl.uniform1i(gu["XYOK"[i]], i); });
  gl.uniform2f(gu.R, g.width, g.height);
  for (const k of ["T", "L", "A", "B", "Bo", "G", "Wp", "Kv", "Kd", "Kc", "Film", "Fl", "M"]) f(gu, k, V[k]);
  f(gu, "Ke", calm ? 1 : 0); f(gu, "Li", dark ? 0 : 1); f(gu, "Pr", world.id === "nami" ? 1 : 0); f(gu, "Lx", look.lx); f(gu, "Hot", world.id === "yogan" ? 1 : 0);
  gl.uniform3fv(gu.Sh, look.sh); gl.uniform3fv(gu.Dp, look.dp); gl.uniform3fv(gu.Lc, look.li); gl.uniform3fv(gu.Gr, world.grey); gl.uniform3fv(gu.Kt, K.foam); gl.uniform3fv(gu.Ha, K.halo);
  gl.uniform4fv(gu.Ri, ring); gl.uniform4fv(gu.Ro, last); gl.uniform2fv(gu.Wc, wc);
  gl.drawArrays(gl.TRIANGLES, 0, 3);

  // in front of everything: bubbles, spray, the lantern that rides on the water
  for (const b of bubbles) if (b.on) {
    if (b.pop) { const k = b.pop - 1; c.strokeStyle = `rgba(255,255,255,${.6 * (1 - k)})`; c.lineWidth = 1; c.beginPath(); c.ellipse(b.x, b.y, b.r * (1 + k * 2.4), b.r * (.3 + k * .5), 0, 0, 7); c.stroke(); continue; }
    const sq = 1 + .08 * Math.sin(b.w * 2.1); c.globalAlpha = dark ? .85 : .95; c.drawImage(bub, b.x - b.r * sq, b.y - b.r / sq, 2 * b.r * sq, 2 * b.r / sq); c.globalAlpha = 1;
  }
  if (!stands && !calm && rider.al && (st === "work" || st === "done")) lantern(c, rider.x, rider.y, rider.size, rider.turn, rider.lit, 1, rider.al, 1);
  if (spray.length) {
    for (const d of spray) if (d.t > 0) {
      const k = 1 + Math.min(1.2, Math.hypot(d.vx, d.vy) / 520), w = d.r * k * 1.25, h = d.r / Math.sqrt(k) * 1.25;
      c.globalAlpha = cl((2.2 - d.t) * 1.2); c.save(); c.translate(d.x, d.y); c.rotate(Math.atan2(d.vy, d.vx)); c.drawImage(drop, -w, -h, 2 * w, 2 * h); c.restore();
    }
    c.globalAlpha = 1;
  }
}

return {
  secs: { work: 8, removing: 6 },
  lines: { work: ["Waking the river…", "Letting the water in…", "The colours are coming back…", "Almost up to the top…"], removing: ["Seeing the lanterns off…", "The river slows down…", "The water goes back…", "Almost still…"] },
  start(x) {
    api = x; calm = api.calm; front = api.win.querySelector(".front");
    const g = document.createElement("canvas"); g.id = "a-water"; g.setAttribute("aria-hidden", "true");
    const q = Math.min(api.dpr, 1.5); g.width = 860 * q | 0; g.height = 560 * q | 0;
    gl = g.getContext("webgl", { alpha: false, antialias: false });
    if (!gl) return;
    gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer()); gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
    gl.enableVertexAttribArray(0); gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
    side = gl.getExtension("KHR_parallel_shader_compile");
    glass = begin(GLASS);
    for (let i = 0; i < 2; i++) {
      const w = 860, h = 560, tex = texture(), fb = gl.createFramebuffer();
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, w, h, 0, gl.RGBA, gl.UNSIGNED_BYTE, null);
      gl.bindFramebuffer(gl.FRAMEBUFFER, fb); gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, tex, 0);
      pic.push({ w, h, tex, fb });
    }
    oTex = texture(); kTex = texture();
    oc = document.createElement("canvas"); OS = q; oc.width = 860 * q; oc.height = 560 * q; ox = oc.getContext("2d");
    const draw = () => { letters(); litImg = lanternPicture(true); coldImg = lanternPicture(false); }; draw();
    document.fonts.load('600 100px "Shippori JP"', "奔流").then(() => { draw(); paint(); });
    api.win.insertBefore(g, api.canvas);
    const b = api.win.querySelector('[data-s=welcome] .go0');
    b.addEventListener("pointerenter", () => over = true); b.addEventListener("pointerleave", () => over = false);
    b.addEventListener("focus", () => over = b.matches(":focus-visible")); b.addEventListener("blur", () => over = false);
  },
  /** `then`: gives the page the new colours, in the moment the picture has them too. */
  water(w, then) {
    if (!gl) return then();
    wanted = { w, then }; prepare(w);
  },
  state(s) {
    const was = st; st = s; ts = 0; p = 0; over = false;
    api.Scene.still(/welcome|gone|removing/.test(s));
    if (s === "ask" && was !== "ask") { Object.assign(V, { S: 0, G: 0, D: 1, W: 1, F: .55, L: -.2, A: 0, Kv: 1, Kd: 0, Kc: 0, lan: 1, M: 0 }); rider.al = 0; }
    if (s === "ask" || s === "done") fleet.forEach((l, i) => { l.z = 1.30 + i * .98; l.out = 1; });
    if (s === "work") { spray.length = 0; nextB = 0; }
    if (s === "done" && !calm) burst();
    if (s !== "work" && s !== "done") for (const b of bubbles) b.on = false;
  },
  progress(x) { p = x; },
  // Pictures are painted once after all the steps of one turn, so jumping ahead costs nothing.
  frame(t, dt) { arrive(); simulate(dt); if (!due) { due = true; queueMicrotask(paint); } },
};
})();
