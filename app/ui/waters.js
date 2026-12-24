// SPDX-License-Identifier: GPL-3.0-or-later
// The waters to choose from. Each one draws its own world above the waterline;
// its colours for the rest of the window are in themes.css.
//
// world(u, a): the picture at u (0..1 high, 0..a wide, H is the waterline).
// water(u, a): the same below it. `mirror` is the usual one. Without a graphics card
// every dot works out both, so what can't be seen in moving water is left out there:
// a world made twice, `fine` or not.
// P: how far the water has flowed. F: how fast it flows. S: 1 = no VPN, it
// stands still. T: time.
"use strict";

const WATERS = (() => {
  /** Water that shows the world above it. deep: its own colour, crest: light on
   *  the waves, glint: the same under the light at `lx`, cover: how little of
   *  the world it shows, foam: what else is on it. */
  const mirror = ({ deep, crest, glint, lx = ".79", cover = ".30", foam = "", shows = "world" }) => `
vec3 water(vec2 u,float a){
  float dep=(H-u.y)/H;float z=.10/(H-u.y+.018);
  vec2 q=vec2((u.x-a*.52)*z*1.15,z*2.4);
  float live=1.-S;
  float n=fbm(vec2(q.x*2.2-P*1.15,q.y*3.1));
  float n2=fbm(vec2(q.x*5.-P*1.9,q.y*7.+4.));
  float bend=((n-.47)*.23+(n2-.47)*.07)*(.18+dep)*mix(.10,1.,live)*(.55+.65*F);
  vec2 m=vec2(u.x+bend*.55,2.*H-u.y+abs(bend)*.5+bend*.35);
  vec3 c=${shows}(vec2(m.x,max(m.y,H+.002)),a);
  c=mix(c,vec3(${deep}),${cover}+.25*dep);
  // crests catch the light, most of all under the moon or the sun
  float crest=smoothstep(.60,.83,n*.6+n2*.5);
  float light=exp(-pow((u.x-a*${lx})*1.25,2.));
  c+=vec3(${crest})*crest*live*(.13+.36*F+.30*light);
  c+=vec3(${glint})*smoothstep(.58,.74,n2)*light*.30*(.35+.65*live)*(1.-dep*.45);
  ${foam}
  return c;
}`;

  const forest = (name, fine) => `
vec3 ${name}(vec2 u,float a){
  float y=u.y;
  vec3 c=mix(vec3(.115,.235,.130),vec3(.014,.052,.040),smoothstep(H,1.,y));
  // moonlight falls through the leaves
  vec2 m=u-vec2(a*.60,1.02);
  float ang=atan(m.x,-m.y);
  float ray=smoothstep(.42,.80,${fine ? "fbm(vec2(ang*7.,T*.02))" : ".165+.65*noise(vec2(ang*7.,T*.02))"})*exp(-length(m)*1.5);
  c+=vec3(.36,.52,.25)*ray*.75+vec3(.22,.34,.17)*exp(-length(m)*2.1)*.7;
  // trunks, three rows deep
  for(int i=0;i<3;i++){
    float k=float(i),s=5.2-1.5*k,x=u.x*s+k*3.7+.10*sin(y*(3.+k)+k*2.);
    float id=floor(x),f=abs(fract(x)-.5-(hash(vec2(id,k))-.5)*.5);
    float w=(.055+.055*hash(vec2(id,k+5.)))*(1.+.9*smoothstep(H+.16,H,y))*step(.34-.04*k,hash(vec2(id,k+9.)));
    vec3 t=mix(vec3(.062,.135,.085),vec3(.010,.030,.022),k*.5);
    ${fine ? "t*=1.-.17*k*smoothstep(.45,.75,line(x*46.+1.5*sin(y*11.+x*9.),k));" : ""} // bark: a few long lines, only on the near ones
    c=mix(c,t,smoothstep(w,w-.012*s,f)*(.80+.10*k));
    // A fine line of light on the side of each trunk facing the clearing.
    float inward=step(0.,(.5-fract(x))*m.x);
    t+=vec3(.014,.024,.006)*ray;
    c+=vec3(.15,.26,.08)*exp(-abs(w-f)*43.)*step(.01,w)*inward*(.23+ray);
    // leaves, which only begin some way up: below that, nothing is worked out
    float up=(y-.83)*(.9+.3*k);
    if(up>-.42)c=mix(c,t*1.25,smoothstep(.50,.60,up+fbm(u*vec2(6.+3.*k,7.+3.*k)+k*13.)${fine ? "+.17*(noise(u*(58.+14.*k)+k*3.)-.5)" : ""})*.85);
  }
  // A scattering of distant lights behind the larger moving ones.
  vec2 swarm=vec2(u.x*5.5,(y-H)*7.);
  vec2 box=floor(swarm);
  float l=hash(box+9.);
  vec2 off=fract(swarm)-.5+.23*sin(vec2(18.,30.)*l+T*.4);
  float flash=step(.46,l)*(.55+.45*sin(l*30.+T*1.5))*smoothstep(.91,.52,y);
  c+=vec3(.71,.96,.17)*(exp(-dot(off,off)*420.)+.18*exp(-dot(off,off)*24.))*flash;
  // reeds and long grass on the bank, each blade with a bend of its own, moving a little
  if(y<H+.17){
    for(int i=0;i<3;i++){
      float k=float(i),up=y-H,bow=(line(u.x*4.+k*5.,2.)-.5)*1.5+.10*sin(T*.8+u.x*3.+k);
      float gx=(u.x-bow*up*up*7.)*(36.+15.*k)+k*7.3,id=floor(gx),h=hash(vec2(id,13.+k));
      float tall=(.022+.115*h*h*line(id*.13,5.+k)*1.7)*(1.-.12*k),v=up/tall;
      float blade=smoothstep(.10,.0,abs(fract(gx)-.5+.3*(h-.5))-.20*(1.-v))*step(v,1.);
      c=mix(c,mix(vec3(.050,.115,.055),vec3(.010,.034,.022),k*.5)+vec3(.045,.080,.020)*v*(1.-.4*k),blade*.92);
    }
  }
  if(y<H+.040)c=mix(c,vec3(.012,.040,.026),smoothstep(.004,-.004,y-H-.014-.022*line(u.x*9.,4.)));
  if(y<H+.20)c+=vec3(.16,.25,.13)*smoothstep(.15,.0,abs(y-H-.05))*${fine ? "fbm(vec2(u.x*1.1-T*.03,y*4.+2.))" : "(.165+.65*noise(vec2(u.x*1.1-T*.03,y*4.+2.)))"}*.60;
  return c;
}`;

  const city = (name, fine) => `
vec3 ${name}(vec2 u,float a){
  float y=u.y;
  vec3 c=mix(vec3(.30,.10,.31),vec3(.030,.022,.075),smoothstep(H,.98,y));
  c+=vec3(.16,.05,.15)*${fine ? "fbm(vec2(u.x*1.2-T*.015,y*3.))" : ".47"}*smoothstep(1.,.5,y);
  // the city goes on far behind, in the haze
  if(y<H+.434){
  float sk=u.x*11.,sh=hash(vec2(floor(sk),21.));
  float far=H+.17+.26*sh*${fine ? "line(u.x*1.7,3.)" : ".5"};
  vec2 fw=vec2(sk*7.,(y-H)*92.);
  if(y<far+.004)c=mix(c,vec3(.105,.050,.150)+vec3(.55,.36,.30)*step(.80,hash(floor(fw)))*step(.3,fract(fw.x))*step(.35,fract(fw.y))*.55,smoothstep(.003,-.003,y-far)*.80);
  }
  for(int i=0;i<3;i++){
    float k=float(i),s=4.6-.95*k,x=u.x*s+k*4.3,id=floor(x),f=fract(x);
    float h=hash(vec2(id,k+2.)),h2=hash(vec2(id,k+7.));
    // the nearest row leaves the middle open
    float gap=i==2?smoothstep(.10,.16,abs((id+.5-k*4.3)/s/a-.52)):1.;
    float top=H+(.20+.40*h)*(1.-.19*k)*mix(.25,1.,gap);
    float house=step(y,top)*step(.006*s,f);
    vec3 wall=mix(vec3(.135,.060,.175),vec3(.030,.020,.062),k*.5)*(.70+.65*smoothstep(H+.3,H,y));
    vec2 w=vec2(f*(5.+floor(h2*4.)),(y-H)*(30.-5.*k)),wi=floor(w),wf=fract(w);
    // Windows: some bright, some with only a lamp or a curtain, the dark ones just a pane.
    if(y<=top-.02&&wf.x>=.20&&wf.x<=.80&&wf.y>=.26&&wf.y<=.76){
    float wh=hash(wi+vec2(id*3.1,k*17.));
    float on=step(.66-.06*k,wh),dim=.45+.75*fract(wh*37.);
    ${fine ? "dim*=1.-.42*step(wf.y,.30+.40*fract(wh*91.))*step(.5,fract(wh*53.));dim*=1.-.55*step(abs(wf.x-.50),.035);" : "dim*=.86;"}
    wall+=(1.-on)*vec3(.018,.022,.045);
    wall+=mix(vec3(1.,.66,.32),vec3(.40,.72,.92),step(.74,hash(wi+id)))*on*dim*(.34+.18*k);
    }
    // a dark line under every floor
    wall*=1.-.28*step(wf.y,.07);
    // Tanks on some roofs, aerials with small red lights on others.
    float ay=y-top,ax=(f-.30-.38*h2)/s;
    if(ay>0.&&ay<.10){
      if(h2>.56){
        c=mix(c,wall,step(ay,.048)*step(abs(ax),.0025));
        vec2 b=vec2(ax,ay-.050);
        c+=vec3(1.,.07,.13)*(.55+.45*sin(T*1.8+h*10.))*(exp(-dot(b,b)*42000.)+.22*exp(-length(b)*70.));
      }${fine ? `else if(h2<.34){
        float tank=step(abs(ax),.022)*step(.010,ay)*step(ay,.036+.010*(1.-abs(ax)*40.));
        tank=max(tank,step(abs(abs(ax)-.015),.0022)*step(ay,.012));
        c=mix(c,wall*.75+vec3(.06,.03,.10)*smoothstep(.0,.022,-ax),tank);
      }` : ""}
    }
    wall+=vec3(.26,.15,.46)*smoothstep(-.009,0.,ay);
    wall+=vec3(.14,.21,.34)*smoothstep(.04,.014,f);
    c=mix(c,wall,house);
    // signs: a dark board, characters in light, a tube around it
    if(i>0&&h2>.28){
      vec2 p=vec2((f-.22-.5*h)/s,y-H-.085-.10*h2);float sh=.060+.075*h,sw=.017+.008*h2;
      vec2 b=abs(p)-vec2(sw,sh);float d=max(b.x,b.y);
      float lit=(.86+.14*sin(T*(1.5+h*3.)+h2*30.))*step(.04,fract(T*.11+h2*9.))*gap;
      vec3 n=neon(hash(vec2(id+3.,k)));
      c+=n*exp(-max(d,0.)*26.)*.40*lit;
      if(d<.006){
        ${fine ? `// each character: strokes across and down, chosen by its own number
        float cell=sw*1.75,n0=floor((2.*sh-.010)/cell);
        vec2 g=vec2(p.x/cell+.5,(p.y+n0*cell*.5)/cell);float gi=floor(g.y),gh=hash(vec2(gi+id*7.,k+31.));
        vec2 q=vec2(g.x,fract(g.y))*1.25-.125;
        float in1=step(0.,g.y)*step(g.y,n0)*step(abs(q.x-.5),.5)*step(abs(q.y-.5),.42),th=.075;
        float across=max(step(abs(q.y-.86),th),max(step(abs(q.y-.50),th)*step(.25,gh),step(abs(q.y-.14),th)*step(fract(gh*7.),.70)));
        float down=max(step(abs(q.x-.50),th)*step(.35,fract(gh*13.)),max(step(abs(q.x-.12),th)*step(fract(gh*29.),.62)*step(q.y,.90),step(abs(q.x-.88),th)*step(fract(gh*41.),.62)*step(q.y,.56+.4*step(.5,gh))));
        float glyph=max(across,down)*in1;` : "float glyph=.27;"}
        vec3 board=n*.13+vec3(.02,.01,.04);
        c=mix(c,mix(board,mix(n,vec3(1.),.50)*1.05,glyph),smoothstep(.002,-.001,d)*max(lit,.55*gap));
        c=mix(c,mix(n,vec3(1.),.15)*1.15,smoothstep(.0035,.0015,abs(d))*lit);
      }
    }
  }
  // Rails in front of the signs. A trace of reflected neon on the wet top.
  float rail=1.-smoothstep(.001,.004,abs(y-H-.031));
  c=mix(c,vec3(.21,.15,.35)+vec3(.05,.18,.20)*sin(u.x*19.),rail*.87);
  c=mix(c,vec3(.02,.01,.05),step(.94,fract(u.x*16.))*step(y,H+.031));
  // quay and lamps
  c=mix(c,vec3(.025,.016,.045),smoothstep(H+.020,H+.017,y));
  vec2 lp=vec2((fract(u.x*3.2)-.5)/3.2,y-H-.052);
  c=mix(c,vec3(.03,.02,.05),step(abs(lp.x),.0016)*step(lp.y,0.));
  c+=vec3(1.,.70,.40)*(exp(-dot(lp,lp)*2600.)+.30*exp(-length(lp)*28.));
  return c;
}`;

  return [
    {
      id: "keiryu", ja: "渓流", name: "Night river", says: "A mountain stream under the moon",
      world: `
vec3 world(vec2 u,float a){
  float y=u.y;
  vec3 c=mix(vec3(.055,.205,.262),vec3(.012,.048,.075),smoothstep(H,1.05,y));
  c+=stars(u)*vec3(.55,.75,.8)*smoothstep(.5,.85,y);
  // moon
  vec2 m=u-vec2(a*.79,.74);float d=length(m);
  c+=vec3(.36,.52,.50)*exp(-d*5.5)*.55;
  c=mix(c,vec3(.95,.96,.87)-vec3(.21,.18,.14)*smoothstep(.34,.72,fbm(m*11.+4.6))-.10*smoothstep(.05,.118,d),smoothstep(.118,.112,d));
  // An outer ice halo and a cool rim on the moon.
  c+=vec3(.10,.21,.26)*exp(-abs(d-.20)*50.)*.38;
  c+=vec3(.16,.28,.25)*exp(-abs(d-.114)*108.);
  vec2 dust=vec2(u.x*.6,(y-.91+.12*sin(u.x*1.4))*6.);
  c+=vec3(.10,.22,.30)*(.20+.50*noise(dust*4.))*exp(-dust.y*dust.y);
  // drifting cloud in front of it
  float cl=fbm(vec2(u.x*1.4-T*.018,y*6.));
  c=mix(c,vec3(.07,.19,.235),smoothstep(.52,.82,cl)*.5*smoothstep(.45,.7,y));
  // far, middle and near mountains, mist between them
  vec2 al=alps(u.x*1.15,2.);
  float r1=.45+.26*al.x+.022*noise(vec2(u.x*17.,3.));
  c=mix(c,mix(vec3(.080,.225,.275),vec3(.046,.138,.178),smoothstep(H,r1,y)),smoothstep(.004,-.004,y-r1));
  // the moon lies along its top
  c+=vec3(.10,.17,.17)*exp(-abs(y-r1+.004)*170.)*exp(-pow((u.x-a*.79)*1.1,2.));
  float x0=a*.52,gx=u.x-x0;
  // the peak the stream comes from, with the gorge it has cut
  float top=.53+.34*ridge(x0,1.35,11.);
  float r2=.40+.34*ridge(u.x,1.35,11.)+.13*exp(-pow(gx*1.7,2.))-.075*exp(-pow(gx*7.,2.));
  vec3 rock=mix(vec3(.052,.16,.195),vec3(.020,.072,.098),smoothstep(H,r2,y));
  // gullies down its slopes, fainter in the mist below
  // ridges and gullies down its slopes, the moonward sides lighter, fading into the mist below
  // they fan out from the summit, as spurs do
  float fan=gx/(top+.45-y+.6*abs(gx));
  float gl=noise(vec2(fan*40.+1.6*noise(vec2(u.x*9.,y*7.)),y*5.));
  rock*=.82+.50*smoothstep(.45,.85,gl)*smoothstep(H+.01,H+.14,y)*smoothstep(.0,.04,r2-y);
  // its skyline catches the moon
  rock+=vec3(.035,.075,.085)*smoothstep(.014,.0,r2-y)*(.4+.6*gl);
  c=mix(c,rock,smoothstep(.005,-.005,y-r2));
  // where it falls over: a ledge at the foot of the gorge
  float lip=top-.135;
  // bare rock around the falls, wider further down, with ledges and cracks;
  // the moon is to the right, so faces on that side catch its light.
  // Only worked out near the falls: without a graphics card every pixel counts.
  float cw=.05+.55*max(lip-y,0.)+.025*noise(vec2(y*13.,5.));
  if(abs(gx)<cw+.03&&y<lip+.06){
    float edge=lip+.03+.025*noise(vec2(gx*16.,3.))-.12*abs(gx);
    float cliff=smoothstep(cw,cw-.03,abs(gx))*smoothstep(edge+.004,edge-.004,y)*smoothstep(.005,-.005,y-r2);
    // rock, a little lighter than the mountain: bands of ledges, cracks down them
    float ledge=fbm(vec2(gx*7.,y*40.)),crack=noise(vec2(gx*45.,y*4.));
    vec3 cr=rock*(1.25+1.4*smoothstep(.42,.78,ledge));
    cr*=1.-.40*smoothstep(.62,.85,crack);
    // lit from the right, in shadow on the left
    cr*=.70+.70*smoothstep(-.12,.14,gx);
    // its top edge catches the moon
    cr+=vec3(.05,.10,.11)*smoothstep(.012,.0,abs(y-edge+.006))*smoothstep(-.05,.08,gx);
    // darker the lower it goes, into the trees and the mist
    cr=mix(cr,vec3(.025,.075,.095),smoothstep(lip-.05,H,y)*.5);
    c=mix(c,cr,cliff);
    // wet and dark right beside the water
    c*=1.-.45*exp(-pow(gx*16.,2.))*cliff;
  }
  // the gorge above it, and the stream coming down it to the ledge
  float gw=.022+.16*max(y-lip,0.);
  if(abs(gx)<gw+.03&&y>lip-.01){
    float side=smoothstep(gw+.03,gw,abs(gx))*smoothstep(r2+.002,r2-.02,y)*smoothstep(lip-.005,lip+.01,y);
    // its walls: the right one lit, the left one dark
    c=mix(c,gx>0.?vec3(.070,.155,.175):vec3(.018,.055,.072),side*.85);
    float sw=.020+.05*max(y-lip,0.);
    float stream=smoothstep(sw,sw-.007,abs(gx+.006*sin(y*34.+1.)))*smoothstep(lip-.004,lip+.006,y)*smoothstep(r2-.002,r2-.03,y);
    float sf=fbm(vec2(gx*80.,y*16.+P*3.));
    // it tumbles over small steps on the way down
    float steps=.55+.45*smoothstep(.3,.9,fract((y-lip)*55.+.2*noise(vec2(gx*30.,y))));
    c=mix(c,mix(mix(vec3(.15,.36,.42),vec3(.72,.88,.90),smoothstep(.35,.75,sf)*steps),vec3(.25,.38,.42),S*.75),stream*(.90-.35*S));
  }
  // the waterfall, from the ledge down
  float w=.030+.12*max(lip-y,0.)+.006*noise(vec2(y*9.,2.));
  float in1=smoothstep(w,w-.012,abs(gx+.008*sin(y*7.)))*smoothstep(lip+.006,lip-.008,y)*smoothstep(H-.01,H,y);
  float fall=fbm(vec2((u.x-x0)*70.,y*5.+P*2.2));
  vec3 fc=mix(vec3(.16,.40,.46),vec3(.86,.97,.98),smoothstep(.30,.72,fall));
  c=mix(c,mix(fc,vec3(.30,.45,.50),S*.75),in1*(.93-.35*S));
  // foam where it tips over the ledge
  if(abs(y-lip)<.03&&abs(gx)<w+.02){
    // the water bends over the edge: brightest just below it, rounded at the sides
    float bend=exp(-pow((y-lip+.007)*95.,2.))*smoothstep(w,w-.02,abs(gx)+.25*max(y-lip+.004,0.));
    c+=vec3(.50,.66,.68)*bend*(.55+.45*noise(vec2(gx*60.,T*.8)))*(1.-.6*S);
  }
  // spray where it lands
  float sp=exp(-pow((u.x-x0)*4.2,2.)-pow((y-H)*13.,2.))*(.35+.65*fbm(vec2(u.x*7.,y*9.-T*.35)));
  c+=vec3(.42,.60,.62)*sp*(.35+.55*F)*(1.-S);
  // firs along both banks, the far ones in the mist. The stream leaves a gap in the middle.
  float open=smoothstep(.16,.62,abs(gx)),lie=.018*noise(vec2(u.x*5.,1.));
  for(int i=0;i<2;i++){
    float k=float(i),fx=u.x*(31.-12.*k)+k*5.3,at=floor(fx),h=hash(vec2(at,6.+k));
    float tall=(.050+.062*h+.022*k)*(.30+.70*open),foot=H+.030-.016*k+lie;
    float tree=fir(vec2(fract(fx)-.5+.22*(h-.5),(y-foot)/tall),.05)*step(.10,h);
    float bank=smoothstep(.004,-.004,y-foot-.012*noise(vec2(u.x*30.,k)));
    c=mix(c,mix(vec3(.040,.125,.152),vec3(.010,.040,.055),k),max(tree,bank)*(.80+.20*k)*smoothstep(.04,.16,abs(gx)));
  }
  // light on the wet stones where the banks meet the water
  c+=vec3(.10,.24,.27)*exp(-abs(y-H-.004)*300.)*smoothstep(.35,.75,noise(vec2(u.x*34.,2.)))*exp(-abs(gx)*1.1);
  float mist=fbm(vec2(u.x*1.1-T*.03,y*4.+2.));
  c+=vec3(.12,.23,.25)*smoothstep(.16,.0,abs(y-H-.05))*mist*.55;
  return c;
}`,
      water: mirror({
        deep: ".020,.105,.135", crest: ".42,.76,.80", glint: ".90,.92,.78",
        // below the waterfall
        foam: `
  float fo=exp(-pow(abs(u.x-a*.52)*2.6,2.))*smoothstep(.55,.0,dep);
  c+=vec3(.62,.80,.82)*fo*smoothstep(.40,.70,n2)*live*(.35+.45*F);
  float r=length(vec2(u.x-a*.52,dep*1.18))+.035*n;
  float rings=1.-smoothstep(.02,.15,abs(fract(r*6.-P*1.2)-.5));
  c+=vec3(.40,.82,.94)*rings*(1.-smoothstep(.08,.66,r))*live*(.33+.28*F);
  float path=abs(u.x-a*.79+.075*(n-.45))/(.07+.32*dep);
  c+=vec3(.78,.86,.69)*exp(-path*path)*smoothstep(.47,.73,n2)*(.34+.34*live);
  `,
      }),
      grey: ".80,1.,1.12", drop: "190,240,245", air: "maple", many: 9,
    },

    {
      id: "koyo", ja: "紅葉", name: "Autumn evening", says: "Red maples and a gate in the last sun",
      world: `
vec3 world(vec2 u,float a){
  float y=u.y;
  vec3 c=mix(vec3(.86,.42,.17),vec3(.20,.075,.135),smoothstep(H-.02,.98,y));
  // the sun, low and large
  vec2 s=u-vec2(a*.79,.60);float d=length(s);
  c+=vec3(.75,.32,.08)*exp(-d*3.1)*.75;
  c=mix(c,vec3(1.,.80,.48),smoothstep(.152,.146,d));
  // long evening clouds
  float cl=fbm(vec2(u.x*.9-T*.012,y*11.));
  c=mix(c,mix(vec3(.93,.45,.24),vec3(.38,.13,.17),smoothstep(.5,.95,y)),smoothstep(.50,.72,cl)*.62*smoothstep(.46,.62,y));
  float r1=.47+.30*ridge(u.x,.80,41.);
  c=mix(c,mix(vec3(.60,.25,.17),vec3(.33,.12,.16),smoothstep(H,r1,y)),smoothstep(.006,-.006,y-r1));
  float r2=.36+.33*ridge(u.x,1.25,17.)+.06*smoothstep(a*.40,0.,u.x);
  c=mix(c,mix(vec3(.36,.13,.09),vec3(.19,.065,.075),smoothstep(H,r2,y)),smoothstep(.005,-.005,y-r2));
  // geese on their way south
  if(abs(u.x-a*.655)<.10&&abs(y-.75)<.05)for(int i=0;i<5;i++){
    float k=float(i)-2.;vec2 b=u-vec2(a*.655+k*.034+.010*sin(k*5.),.765-abs(k)*.018+.004*sin(T*.6+k));
    if(abs(b.x)<.015){b.y-=.30*abs(b.x)*(.7+.5*sin(T*3.+k*2.));c=mix(c,vec3(.16,.05,.08),smoothstep(.0045,.0015,abs(b.y-.10*b.x*b.x*20.))*smoothstep(.015,.010,abs(b.x))*.85);}
  }
  // the gate in the water, each edge as soft as one dot
  vec2 g=(u-vec2(a*.50,H))/.31;float gx=abs(g.x),e=1.1/(R.y*.31);
  if(gx<.72&&g.y>-.02&&g.y<1.2){
    float lean=gx-.350+.03*g.y,post=smoothstep(.036+e,.036-e,abs(lean))*step(g.y,.90);
    float beam=smoothstep(.47+e,.47-e,gx)*smoothstep(.038+e,.038-e,abs(g.y-.68));
    float bow=g.y-.93-.16*gx*gx,roof=smoothstep(.62+e,.62-e,gx-.35*bow)*smoothstep(.055+e,.055-e,abs(bow));
    float mid=smoothstep(.030+e,.030-e,gx)*smoothstep(.09+e,.09-e,abs(g.y-.79));
    float gate=max(max(post,beam),max(roof,mid));
    // round posts, lit by the sun on the right; under each beam its shadow
    float turn=mix(.5+.5*clamp((g.x>0.?1.:-1.)*lean/.036,-1.,1.),smoothstep(-.5,.5,g.x),max(beam,roof));
    vec3 red=mix(vec3(.33,.040,.028),vec3(.93,.23,.09),turn*.80+.08);
    red*=1.-.45*post*(1.-beam)*max(smoothstep(.10,.0,.642-g.y)*step(g.y,.642),smoothstep(.09,.0,.875-g.y)*step(.72,g.y));
    red+=vec3(.30,.10,.03)*smoothstep(.022,.034,g.y-.68)*beam;
    // black feet, black roof with a gilded edge, brass collars
    red=mix(red,vec3(.075,.026,.032),max(smoothstep(.095+e,.095-e,g.y)*post,smoothstep(-.002,.008,bow-.012)*roof));
    float band=smoothstep(.047+e,.047-e,abs(lean))*smoothstep(.018+e,.018-e,abs(g.y-.598));
    float gilt=max(band*(.45+.55*turn),smoothstep(.013,.004,abs(bow-.046))*roof);
    // the name tablet, two characters in gold
    vec2 t=vec2(g.x,g.y-.80);float tab=smoothstep(.060+e,.060-e,gx)*smoothstep(.088+e,.088-e,abs(t.y));
    vec2 s1=vec2(t.x,abs(t.y)-.038);
    float ink=max(smoothstep(.007+e,.007-e,abs(abs(s1.y)-.014))*step(gx,.026),smoothstep(.006+e,.006-e,gx)*step(abs(s1.y),.027));
    red=mix(red,vec3(.105,.032,.034),tab);
    gilt=max(gilt*(1.-tab),tab*max(ink,max(smoothstep(.046,.050,gx),smoothstep(.074,.078,abs(t.y)))*.8));
    c=mix(c,red,max(gate,max(band,tab))*step(0.,g.y));
    c=mix(c,vec3(1.,.66,.22)*(.72+.28*smoothstep(-.5,.5,g.x)),gilt*step(0.,g.y));
  }
  // maples on both banks: round crowns one behind the other, lit from the side of the sun
  float side=smoothstep(a*.30,0.,u.x)+smoothstep(a*.74,a*1.02,u.x)*.8;
  float low=(.030+.014*noise(vec2(u.x*24.,5.)))*(.40+.60*smoothstep(.10,.24,abs(u.x-a*.50)));
  if(y<H+low+side*.29+.02){
    vec3 t=crowns(u+vec2(0.,.006),side,low);
    if(t.z>=0.)c=mix(vec3(.17,.030,.032),vec3(.52,.105,.040),clamp(t.x*.8,0.,1.));
    // leaves in two layers, the lit ones from crimson to gold
    for(int i=0;i<2;i++){
      vec3 d=dab(u,50.+22.*float(i),17.3*float(i));t=crowns(d.xy,side,low);
      float s=hash(floor(d.xy*611.)),lit=clamp(t.x+.55*(s-.45),0.,1.);
      vec3 gold=mix(vec3(.90,.20,.055),vec3(1.,.62,.16),clamp(t.y*.9+.35*(s-.5),0.,1.));
      if(t.z>=0.)c=mix(c,mix(vec3(.24,.040,.036),gold,lit*lit*(1.15-.35*lit)),d.z*(.70+.25*lit));
    }
  }
  float mist=fbm(vec2(u.x*1.1-T*.03,y*4.+2.));
  c+=vec3(.45,.20,.08)*smoothstep(.13,.0,abs(y-H-.04))*mist*.45;
  return c;
}`,
      water: mirror({ deep: ".19,.055,.060", crest: ".95,.55,.28", glint: "1.,.70,.34", cover: ".24" }),
      grey: "1.04,1.,1.", drop: "255,214,170", air: "maple", many: 26,
    },

    {
      id: "hana", ja: "花筏", name: "Petal raft", says: "Cherry petals on a spring morning", light: true,
      world: `
vec3 world(vec2 u,float a){
  float y=u.y;
  vec3 c=mix(vec3(1.,.90,.84),vec3(.72,.82,.93),smoothstep(H+.06,1.,y));
  c=mix(c,vec3(1.,.83,.85),.55*smoothstep(.28,.0,abs(y-.60)));
  vec2 s=u-vec2(a*.79,.70);
  c+=vec3(.20,.14,.08)*exp(-length(s)*3.);
  c=mix(c,vec3(1.,.985,.95),smoothstep(.098,.090,length(s)));
  float cl=fbm(vec2(u.x*1.1-T*.012,y*8.));
  c=mix(c,vec3(1.,.97,.97),smoothstep(.46,.74,cl)*.7);
  // the mountain with its snow
  float mx=abs(u.x-a*.47);
  float fuji=H+.50-.30*pow(mx/.62,.72)-.012*noise(vec2(u.x*26.,3.));
  float snow=smoothstep(.0,.03,y-(H+.315+.050*noise(vec2(u.x*23.,8.))+.02*sin(u.x*41.)));
  c=mix(c,mix(mix(vec3(.80,.80,.88),vec3(.55,.62,.79),smoothstep(H,H+.25,y)),vec3(.99,.98,1.),snow),smoothstep(.004,-.004,y-fuji)*step(H,fuji)*.96);
  // Morning light catches the radial cuts in the snow on Fuji.
  float flank=(u.x-a*.47)/max(.08,H+.55-y);
  float ravine=noise(vec2(flank*22.+sin(y*48.)*.35,y*9.));
  float onPeak=(1.-smoothstep(-.008,.003,y-fuji))*smoothstep(H+.05,H+.34,y);
  c+=mix(vec3(-.16,-.13,-.05),vec3(.15,.105,.07),smoothstep(-1.,1.,flank))*ravine*onPeak;
  c+=vec3(.18,.17,.13)*smoothstep(.59,.76,ravine)*onPeak*(1.-snow);
  float r1=H+.02+.15*ridge(u.x,1.3,31.);
  c=mix(c,vec3(.69,.74,.83),smoothstep(.006,-.006,y-r1)*.85);
  // blossoming trees, like clouds
  float side=smoothstep(a*.36,0.,u.x)+smoothstep(a*.66,a*1.04,u.x);
  float low=.016+.03*noise(vec2(u.x*16.,5.));
  if(y<H+low+side*.31+.02){
    vec3 t=crowns(u+vec2(0.,.006),side,low);
    if(t.z>=0.)c=mix(vec3(.87,.56,.68),vec3(.985,.80,.86),clamp(t.x,0.,1.));
    // blossom in two layers: rosy shade inside each crown, morning light on top of it
    for(int i=0;i<2;i++){
      vec3 d=dab(u,46.+20.*float(i),17.3*float(i));t=crowns(d.xy,side,low);
      float s=hash(floor(d.xy*611.)),lit=clamp(t.x+.50*(s-.40),0.,1.);
      if(t.z>=0.)c=mix(c,mix(mix(vec3(.84,.48,.62),vec3(.90,.60,.71),t.y),vec3(1.,.93,.945),lit),d.z*(.55+.35*s));
    }
  }
  // single blossoms among them, each turned its own way, with a carmine heart
  vec2 bud=u*24.;vec2 bi=floor(bud);float bh=hash(bi+3.);
  vec2 bc=fract(bud)-.5-.42*(vec2(bh,hash(bi+8.))-.5);
  float size=.19+.09*bh,petals=size*(.86+.20*cos(5.*atan(bc.y,bc.x+.0001)+bh*40.)),bl=length(bc);
  float flower=smoothstep(petals+.05,petals-.03,bl)*step(.50,hash(bi))*smoothstep(.030,.075,H+low+side*.19-y)*smoothstep(.25,.55,side);
  c=mix(c,mix(vec3(.86,.30,.46),vec3(1.,.985,.97),smoothstep(.03,.10,bl)),flower*(.45+.45*bh));
  float mist=fbm(vec2(u.x*1.1-T*.03,y*4.+2.));
  c=mix(c,vec3(1.,.95,.94),smoothstep(.11,.0,abs(y-H-.03))*mist*.8);
  return c;
}`,
      water: `
vec3 water(vec2 u,float a){
  float dep=(H-u.y)/H;float z=.10/(H-u.y+.018);
  vec2 q=vec2((u.x-a*.52)*z*1.15,z*2.4);
  float live=1.-S;
  float n=fbm(vec2(q.x*2.2-P*1.15,q.y*3.1));
  float n2=fbm(vec2(q.x*5.-P*1.9,q.y*7.+4.));
  float bend=((n-.47)*.23+(n2-.47)*.07)*(.18+dep)*mix(.10,1.,live)*(.55+.65*F);
  vec3 c=world(vec2(u.x+bend*.55,max(2.*H-u.y+abs(bend)*.5+bend*.35,H+.002)),a);
  c=mix(c,vec3(.60,.78,.86),.22+.20*dep);
  c=mix(c,vec3(.40,.60,.74),smoothstep(.52,.30,n)*.30);
  c+=vec3(.30,.28,.26)*smoothstep(.58,.80,n*.6+n2*.5)*(.25+.5*F+.25*live);
  // petals that drift together into rafts
  float raft=smoothstep(.50,.64,fbm(vec2(q.x*1.5-P*.9+5.,q.y*3.2+n*.5)));
  vec2 cell=vec2(q.x*13.-P*7.8,q.y*27.);vec2 id=floor(cell);
  float petal=smoothstep(.50,.30,length((fract(cell)-.5-(vec2(hash(id),hash(id+4.))-.5)*.5)*vec2(1.,1.3)));
  c=mix(c,mix(vec3(.97,.72,.80),vec3(1.,.93,.95),hash(id+9.)),petal*raft*step(.25,hash(id+2.))*.95);
  return c;
}`,
      grey: "1.,1.,1.02", drop: "255,255,255", air: "petal", many: 34,
    },

    {
      id: "yuki", ja: "雪明り", name: "Winter light", says: "Northern lights over snow",
      world: `
vec3 world(vec2 u,float a){
  float y=u.y;
  vec3 c=mix(vec3(.10,.19,.34),vec3(.012,.026,.075),smoothstep(H,1.,y));
  c+=stars(u)*vec3(.75,.85,1.)*smoothstep(.45,.8,y);
  // curtains of light
  for(int i=0;i<3;i++){
    float k=float(i),v=fbm(vec2(u.x*1.25+k*7.-T*.020,T*.030+k*3.));
    float up=y-(.50+.13*k+.24*(v-.5));
    float ray=.55+.45*fbm(vec2(u.x*17.+k*9.+v*6.,T*.10+k));
    float g=smoothstep(-.012,.02,up)*exp(-max(up,0.)*(5.6-k))*ray*smoothstep(.22,.62,v+.12);
    c+=mix(vec3(.10,.82,.55),vec3(.42,.26,.86),smoothstep(.0,.30,up)+k*.12)*g*(.72-.16*k);
  }
  // A thin mint hem and filaments where the curtain folds back on itself.
  float bow=.76+.07*sin(u.x*3.+T*.09)+.04*sin(u.x*6.7-T*.06);
  float dy=y-bow;
  float spokes=noise(vec2(u.x*126.+dy*2.+sin(u.x*6.+T*.13),T*.21));
  float veil=exp(-abs(dy)*10.)*smoothstep(-.012,.015,dy)*(.35+.65*spokes);
  c+=mix(vec3(.06,.62,.38),vec3(.46,.175,.70),smoothstep(.0,.16,dy))*veil*.63;
  c+=vec3(.12,.65,.47)*exp(-abs(dy)*80.)*.16;
  // snowy peaks
  // Each summit has a side in the light and a blue one, cut by gullies that spread out on their way down.
  vec2 al=alps(u.x*1.5+3.,2.);
  float dn=.40+.27*al.x+.020*noise(vec2(u.x*21.,3.))+.008*noise(vec2(u.x*70.,5.))-y;
  float fan=al.y/(max(dn,0.)+.16),gully=noise(vec2(fan*15.+1.2*noise(vec2(u.x*12.,y*15.)),y*9.));
  float f1=smoothstep(-.09,.05,.03-al.y+.10*(noise(vec2(dn*17.,al.y*9.))-.5));
  vec3 snowy=mix(mix(vec3(.085,.160,.330),vec3(.215,.340,.555),gully),mix(vec3(.46,.61,.82),vec3(.80,.90,1.),gully),f1);
  // bare rock in the steepest cuts
  snowy=mix(snowy,vec3(.075,.125,.240),smoothstep(.34,.20,gully)*smoothstep(.02,.07,dn)*.60);
  c=mix(c,mix(vec3(.25,.38,.56),snowy,smoothstep(H+.02,H+.15,y)),smoothstep(-.003,.003,dn));
  c+=vec3(.10,.30,.26)*exp(-abs(dn)*130.)*.4;
  // soft drifts in front
  float r2=H+.035+.15*ridge(u.x,1.7,29.),lee=fbm(vec2(u.x*3.2-y*6.,y*11.));
  c=mix(c,mix(vec3(.36,.50,.70),vec3(.74,.86,.97),smoothstep(.36,.66,lee+.9*(y-H-.05))),smoothstep(.004,-.004,y-r2));
  c+=vec3(.20,.30,.36)*exp(-abs(y-r2+.003)*150.)*.7;
  // firs with snow on their branches, a far row and a near one
  for(int i=0;i<2;i++){
    float k=float(i),tx=u.x*(33.-15.*k)+k*3.7,ti=floor(tx),h=hash(vec2(ti,3.+k));
    float th=(.034+.040*h+.050*k)*smoothstep(.06,.34,abs((ti+.5-k*3.7)/(33.-15.*k)/a-.52)),up=(y-H-.022+.017*k)/max(th,.001);
    vec2 q=vec2(fract(tx)-.5+.24*(h-.5),up);
    float tree=fir(q,.055)*step(.24,hash(vec2(ti,8.+k)))*step(.03,th),tier=fract(up*6.+abs(q.x)*1.8);
    c=mix(c,mix(mix(vec3(.16,.27,.43),vec3(.030,.080,.135),k),vec3(.62,.77,.93),smoothstep(.34,.70,tier)*(.40+.32*smoothstep(-.06,.06,q.x))),tree*(.75+.25*k));
  }
  c+=vec3(.16,.25,.36)*smoothstep(.10,.0,abs(y-H-.02))*fbm(vec2(u.x*1.2-T*.03,y*4.))*.6;
  return c;
}`,
      water: mirror({
        deep: ".030,.085,.17", crest: ".55,.75,.95", glint: ".60,1.,.85", lx: ".50", cover: ".16",
        // floes
        foam: "float ice=smoothstep(.60,.64,fbm(vec2(q.x*1.2-P*.35,q.y*2.1+30.)));c=mix(c,mix(vec3(.46,.62,.80),vec3(.86,.94,1.),n2),ice*.80*(1.-.4*dep));",
      }),
      grey: ".86,.96,1.14", drop: "215,232,255", air: "snow", many: 70,
    },

    {
      id: "nami", ja: "大波", name: "Great wave", says: "A woodblock print that moves", light: true, own: true,
      world: `
vec3 world(vec2 u,float a){
  float y=u.y;
  // paper, with the dark band printers rubbed into the sky
  vec3 c=mix(vec3(.945,.885,.745),vec3(.86,.80,.69),smoothstep(.40,.85,y));
  c=mix(c,vec3(.30,.42,.52),smoothstep(.86,1.04,y)*.60);
  // flat clouds
  float cl=fbm(vec2(u.x*1.25-T*.010,y*5.)),e=smoothstep(.50,.505,cl)*smoothstep(.50,.62,y);
  c=mix(c,vec3(.975,.94,.85),e*.9);
  c=mix(c,vec3(.80,.22,.14),smoothstep(.125,.121,length(u-vec2(a*.79,.72))));
  // Slender cloud cuts across the vermilion disk.
  float silk=abs(y-.697-.005*sin(u.x*8.));
  c=mix(c,vec3(1.,.88,.65),(.48+.32*cl)*(1.-smoothstep(.001,.006,silk))*smoothstep(.43,.21,abs(u.x-a*.79+.09)));
  // the mountain, small and far
  float mx=abs(u.x-a*.60),f=H+.31-.22*pow(mx/.36,.74);
  float cap=step(H+.195+.022*sin(u.x*95.)+.012*sin(u.x*37.),y);
  c=mix(c,vec3(.12,.18,.30),smoothstep(.007,.003,abs(y-f))*step(H,f));
  c=mix(c,mix(vec3(.36,.49,.60),vec3(.98,.96,.90),cap),step(y,f-.003));
  return c;
}`,
      // Rows of waves in flat colours, each with an outline and white fingers.
      water: `
float crestAt(float x,float k){
  float way=mod(k,2.)>.5?-.6:1.;
  float w=x*(2.5-.22*k)+P*(.55+.10*k)*way+k*2.1;
  float s=.5+.5*sin(w+.55*sin(w));
  return pow(s,2.2)*(.092+.016*k)+.016*noise(vec2(x*5.+k*9.,k));
}
vec3 picture(vec2 u,float a){
  vec3 c=world(u,a);
  float calm=mix(1.,.28,S)*(.75+.45*F),ln=max(.0034,1.05/R.y); // no line thinner than a dot, or it breaks up
  for(int i=0;i<6;i++){
    float k=float(i);
    // the tops lean forward, the great wave on the left most of all
    float big=i==2?exp(-pow((u.x-a*.35)*2.3,2.)):0.;
    float base=H+.035-.078*k;
    vec2 v=u;float lw=ln;
    if(i==2){
      // the paper is turned around the hollow of the great wave, so its crest rolls over
      vec2 o=u-vec2(a*.35+.185,H+.250);
      float turn=2.7*exp(-dot(o,o)*30.)*calm;
      lw*=1.+.55*turn;
      v=u-o+vec2(o.x*cos(turn)-o.y*sin(turn),o.x*sin(turn)+o.y*cos(turn));
    }
    float x=v.x-max(v.y-base,0.)*(.55+big*.75);
    float h=base+(crestAt(x,k)+big*.42*(.84+.16*sin(P*.8)))*calm;
    float claw=big*smoothstep(.10,.30,v.y-base),d=h-v.y,fing=0.;
    if(d>0.&&d<.16)fing=claw*.030*pow(abs(sin(x*27.+.6*sin(x*61.))),.7)+.016*fbm(vec2(x*34.+P*2.,k*5.))+.010*abs(sin(x*62.+k))*(.6+big);
    if(d>0.){
      vec3 deep=mix(vec3(.42,.58,.68),vec3(.075,.17,.33),min(1.,k*.17+.12));
      // printed stripes follow the wave
      float st=fract(d*(17.-k)+.35*sin(x*5.+k*2.+P*.5));
      vec3 w=mix(deep,mix(deep,vec3(.80,.86,.84),.62),smoothstep(.60,.64,st)*smoothstep(.34,.03,d)*.85);
      float foam=.015+fing+.030*big;
      w=mix(vec3(.975,.95,.88),w,smoothstep(foam,foam+.003,d));
      w=mix(vec3(.06,.11,.22),w,smoothstep(lw*.7,lw*1.35,d));
      w=mix(vec3(.06,.11,.22),w,smoothstep(lw*.35,lw*.9,abs(d-foam)));
      // A second narrow key line follows each cut in the wood.
      float stroke=1.-smoothstep(.016,.052,abs(st-.50));
      w=mix(w,vec3(.08,.18,.32),stroke*.56*step(foam+.005,d));
      float fingers=sin(x*96.+P*3.+k*5.);
      float comb=smoothstep(.42,.98,fingers)*smoothstep(.042,.01,d-foam);
      w=mix(w,vec3(.99,.97,.91),comb*step(foam,d)*(.24+.65*big));
      c=w;
    }else if(i==2&&big>.12){
      // Drops thrown off the crest, with an indigo outline on the cream paper.
      vec2 cell=(u-vec2(.022,.010)*P)*30.,ci=floor(cell);
      float ch=hash(ci),dotR=length(fract(cell)-.5-.4*(vec2(ch,hash(ci+4.))-.5))/(.45+.75*hash(ci+7.));
      float spray=step(.45,ch)*step(-.085-.05*ch,d)*step(H+.30,u.y)*smoothstep(.12,.35,big);
      c=mix(c,mix(vec3(1.,.98,.90),vec3(.08,.17,.31),smoothstep(.15,.20,dotR)),spray*(1.-smoothstep(.23,.29,dotR)));
    }
  }
  // grain of the wood and the paper
  c*=.965+.055*fbm(u*vec2(7.,150.))+.02*hash(floor(u*420.));
  return c;
}`,
      grey: "1.,.99,.95", drop: "250,244,226", air: "spray", many: 26,
    },

    {
      id: "hotaru", ja: "蛍火", name: "Fireflies", says: "A warm night deep in the forest",
      world: forest("world", true) + forest("under", false),
      water: mirror({
        deep: ".020,.085,.050", crest: ".55,.80,.42", glint: ".80,.95,.55", lx: ".60", shows: "under",
        // water lilies near the banks
        foam: `
  vec2 lc=vec2(q.x*5.2,q.y*3.1),li=floor(lc);float lh=hash(li+3.);
  float near=smoothstep(.10,.24,dep)*smoothstep(.10,.30,abs(u.x/a-.5));
  if(near>0.&&lh>=.5){
  vec2 lf=fract(lc)-.5-(vec2(hash(li+1.),hash(li+6.))-.5)*.30;
  float lr=length(lf),la=atan(lf.y,lf.x+.0001),size=.24+.10*lh;
  float pad=smoothstep(size+.03,size-.02,lr)*near*smoothstep(.06,.14,abs(la-6.*lh+4.2));
  c=mix(c,mix(vec3(.040,.115,.055),vec3(.13,.27,.11),smoothstep(-.3,.3,lf.y-lf.x)),pad*.92);
  c+=vec3(.14,.24,.07)*pad*((1.-smoothstep(.05,.22,abs(sin(la*4.))))*.30+smoothstep(size-.09,size,lr)*.55);
  // here and there a flower on its pad, that shines a little
  vec2 lb=(lf-vec2(.02,.05))*vec2(1.,.75);float bloom=length(lb)*(1.+.35*abs(sin(atan(lb.y,lb.x+.0001)*3.5)));
  c=mix(c,mix(vec3(1.,.93,.62),vec3(.86,.93,.80),smoothstep(.02,.06,bloom)),smoothstep(.105,.075,bloom)*step(.80,lh)*near*.90);
  }
  `,
      }),
      grey: ".95,1.05,.97", drop: "225,250,190", air: "firefly", many: 34,
    },

    {
      id: "unga", ja: "運河", name: "Neon canal", says: "A city in the rain, long after midnight",
      world: `
vec3 neon(float h){ return h<.30?vec3(1.,.20,.52):h<.55?vec3(.14,.86,.95):h<.75?vec3(.66,.34,1.):h<.90?vec3(1.,.56,.18):vec3(.35,1.,.62); }
` + city("world", true) + city("shine", false),
      water: mirror({
        deep: ".035,.020,.075", crest: ".75,.45,.90", glint: ".95,.55,.85", lx: ".52", cover: ".06",
        // wet light, drawn out downwards
        foam: "for(int i=0;i<3;i++){float k=float(i);c+=shine(vec2(u.x+bend*(.8+.6*k),H+.03+(H-u.y)*(.30+.60*k)),a)*.17;}c*=.86;",
      }),
      grey: ".92,.97,1.12", drop: "255,190,235", air: "rain", many: 90,
    },

    {
      id: "yogan", ja: "溶岩", name: "Lava", says: "The mountain is awake",
      world: `
vec3 world(vec2 u,float a){
  float y=u.y,live=1.-S*.8;
  vec3 c=mix(vec3(.36,.085,.035),vec3(.040,.018,.026),smoothstep(H,.96,y));
  vec2 top=vec2(a*.55,.735),sm=u-top;
  // smoke, lit from below
  float up=max(sm.y,0.),in0=smoothstep(.11+.75*up,.02,abs(sm.x-.45*up-.03*sin(y*23.-T*.2)))*smoothstep(-.03,.05,sm.y);
  if(in0>0.){
    float plume=fbm(vec2(u.x*2.6-T*.030,y*2.8-T*.055)+fbm(u*3.-T*.02));
    float puff=fbm(vec2((sm.x-.45*up)*9./(1.+3.*up),sm.y*8.-T*.10)+plume);
    vec3 smoke=mix(vec3(.075,.036,.040),vec3(.23,.095,.075),smoothstep(.38,.66,puff));
    smoke+=vec3(.90,.24,.05)*exp(-up*8.)*smoothstep(.30,.65,puff)*live;
    c=mix(c,smoke,in0*smoothstep(.22,.50,puff+.10)*.90);
  }
  c+=vec3(1.,.34,.07)*exp(-length(sm*vec2(1.,1.3))*6.)*.85*live*(.85+.15*sin(T*1.7));
  float cl=fbm(vec2(u.x*1.3-T*.016,y*5.));
  c=mix(c,vec3(.17,.050,.040),smoothstep(.48,.78,cl)*.55*smoothstep(.45,.75,y));
  // Glowing cinders thrown up out of it in arcs, each on a way of its own.
  if(abs(sm.x)<.45&&sm.y>-.10){
    for(int i=0;i<14;i++){
      float k=float(i),h=hash(vec2(k,3.)),t=fract(T*(.16+.10*h)+h*7.),s=hash(vec2(k,9.))-.5;
      vec2 p=sm-vec2(s*.62*t,(.62+.45*h)*t-.95*t*t);
      c+=vec3(1.,.50,.13)*(exp(-dot(p,p)*(26000.+9000.*h))*1.2+.13*exp(-length(p)*70.))*(1.-t)*live;
    }
  }
  // the mountain
  float mx=abs(u.x-top.x);
  float m=H+.385-.40*pow(mx/.80,.66)+.045*(ridge(u.x,5.,3.)-.5);
  m=min(m,top.y-.017+.016*noise(vec2(u.x*50.,2.)));
  if(y<m+.005){
    float rock=fbm(vec2(u.x*11.,y*13.));
    vec3 mc=mix(vec3(.135,.042,.032),vec3(.034,.017,.021),smoothstep(H,top.y,y))*(.65+.8*rock);
    // ribs of cooled rock that spread out on their way down, the glow of the sea on their feet
    float depth=max(top.y-y,0.),fan=(u.x-top.x)/(depth+.05);
    float rib=noise(vec2(fan*9.+1.4*noise(vec2(u.x*16.,y*12.)),y*7.));
    mc*=.55+1.15*smoothstep(.25,.80,rib);
    mc+=vec3(.150,.030,.010)*smoothstep(.45,.85,rib)*smoothstep(H+.24,H,y)*live;
    // rivers of fire: they leave the crater together, part, and cool towards their edges
    float run=0.,glow=0.;
    for(int i=0;i<5;i++){
      float k=float(i),s=(k-2.)*.5,h=hash(vec2(k,4.));
      float px=top.x+s*(.026*smoothstep(0.,.03,depth)+.52*pow(depth/.40,1.45)*(.80+.30*h))+.020*sin(depth*(21.+5.*k)+k*2.)*smoothstep(0.,.12,depth);
      float w=(.0050+.020*depth*h)*smoothstep(.40+.3*h,.10,depth*(1.-.6*h)),q=abs(u.x-px);
      run=max(run,smoothstep(w,w*.2,q)*(.62+.38*noise(vec2(u.x*70.,y*22.+P*1.6))));
      glow=max(glow,exp(-q*38.)*step(.001,w));
    }
    mc+=mix(vec3(.80,.11,.015),vec3(1.,.76,.30),run)*run*(.42+.75*live)+vec3(.42,.065,.010)*glow*glow*(.35+.65*live);
    mc+=vec3(.85,.19,.025)*exp(-abs(m-y)*70.)*live*(.18+.50*exp(-depth*7.));
    c=mix(c,mc,smoothstep(.004,-.004,y-m));
  }
  c+=vec3(1.,.48,.11)*exp(-length(sm*vec2(1.,4.))*19.)*live;
  // black rocks in front
  float r3=H+.012+.11*ridge(u.x,2.5,61.)*smoothstep(.05,.40,abs(u.x/a-.52));
  c=mix(c,vec3(.030,.013,.015)+vec3(.22,.045,.012)*smoothstep(.05,.0,y-H)*live,smoothstep(.003,-.003,y-r3));
  return c;
}`,
      water: `
vec3 water(vec2 u,float a){
  float dep=(H-u.y)/H,z=.10/(H-u.y+.018),live=1.-S;
  vec2 q=vec2((u.x-a*.52)*z*1.15,z*2.4);
  vec2 f=vec2(q.x*1.7-P*.75,q.y*2.5);
  float w=fbm(f*1.4+vec2(0.,T*.03));
  float n=fbm(f+vec2(w,w*.6)*1.5);
  float crack=1.-smoothstep(.0,.105,abs(n-.47));
  float pool=smoothstep(.50,.70,fbm(f*.62+vec2(9.,w)));
  float heat=clamp(crack*.75+pool*.95*(.55+.6*F),0.,1.)*mix(.30,1.,live);
  vec3 crust=vec3(.055,.022,.022)*(.6+1.1*fbm(f*6.))+vec3(.15,.030,.008)*live;
  vec3 hot=mix(vec3(.62,.065,.010),mix(vec3(1.,.36,.045),vec3(1.,.84,.40),smoothstep(.62,1.,heat)),smoothstep(.12,.70,heat));
  vec3 c=mix(crust,hot,smoothstep(.06,.50,heat));
  c+=vec3(.9,.28,.05)*smoothstep(.30,.0,dep)*.16*live;
  return c*(1.-.22*dep);
}`,
      grey: "1.06,1.,.98", drop: "255,196,110", air: "ember", many: 46,
    },
  ];
})();

/** The one that's chosen. Asked before anything is drawn. */
const waterNow = () => WATERS.find(w => w.id === localStorage.getItem("water")) || WATERS[0];
document.documentElement.dataset.theme = waterNow().id;
