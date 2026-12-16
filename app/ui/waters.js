// SPDX-License-Identifier: GPL-3.0-or-later
// The waters to choose from. Each one draws its own world above the waterline;
// its colours for the rest of the window are in themes.css.
//
// world(u, a): the picture at u (0..1 high, 0..a wide, H is the waterline).
// water(u, a): the same below it. `mirror` is the usual one.
// P: how far the water has flowed. F: how fast it flows. S: 1 = no VPN, it
// stands still. T: time.
"use strict";

const WATERS = (() => {
  /** Water that shows the world above it. deep: its own colour, crest: light on
   *  the waves, glint: the same under the light at `lx`, cover: how little of
   *  the world it shows, foam: what else is on it. */
  const mirror = ({ deep, crest, glint, lx = ".79", cover = ".30", foam = "" }) => `
vec3 water(vec2 u,float a){
  float dep=(H-u.y)/H;float z=.10/(H-u.y+.018);
  vec2 q=vec2((u.x-a*.52)*z*1.15,z*2.4);
  float live=1.-S;
  float n=fbm(vec2(q.x*2.2-P*1.15,q.y*3.1));
  float n2=fbm(vec2(q.x*5.-P*1.9,q.y*7.+4.));
  float bend=((n-.47)*.23+(n2-.47)*.07)*(.18+dep)*mix(.10,1.,live)*(.55+.65*F);
  vec2 m=vec2(u.x+bend*.55,2.*H-u.y+abs(bend)*.5+bend*.35);
  vec3 c=world(vec2(m.x,max(m.y,H+.002)),a);
  c=mix(c,vec3(${deep}),${cover}+.25*dep);
  // crests catch the light, most of all under the moon or the sun
  float crest=smoothstep(.60,.83,n*.6+n2*.5);
  float light=exp(-pow((u.x-a*${lx})*1.25,2.));
  c+=vec3(${crest})*crest*live*(.13+.36*F+.30*light);
  c+=vec3(${glint})*smoothstep(.58,.74,n2)*light*.30*(.35+.65*live)*(1.-dep*.45);
  ${foam}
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
  c=mix(c,vec3(.93,.95,.86)-.10*fbm(m*16.+4.),smoothstep(.118,.111,d));
  // An outer ice halo and a cool rim on the moon.
  c+=vec3(.10,.21,.26)*exp(-abs(d-.20)*50.)*.38;
  c+=vec3(.16,.28,.25)*exp(-abs(d-.114)*108.);
  vec2 dust=vec2(u.x*.6,(y-.91+.12*sin(u.x*1.4))*6.);
  c+=vec3(.10,.22,.30)*(.20+.50*noise(dust*4.))*exp(-dust.y*dust.y);
  // drifting cloud in front of it
  float cl=fbm(vec2(u.x*1.4-T*.018,y*6.));
  c=mix(c,vec3(.07,.19,.235),smoothstep(.52,.82,cl)*.5*smoothstep(.45,.7,y));
  // far, middle and near mountains, mist between them
  float r1=.50+.34*ridge(u.x,.85,3.);
  c=mix(c,mix(vec3(.075,.215,.265),vec3(.045,.135,.175),smoothstep(H,r1,y)),smoothstep(.006,-.006,y-r1));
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
  // trees along the bank
  float r3=H+.022+.075*ridge(u.x,3.3,23.)+.032*noise(vec2(u.x*42.,1.));
  r3-=.10*exp(-pow((u.x-x0)*3.2,2.));
  // Pines along the ragged edge. The stream leaves a gap in the middle.
  float pine=u.x*22., tree=hash(vec2(floor(pine),6.));
  float base=H+.034+.028*noise(vec2(floor(pine)*.12,3.));
  float v=(y-base)/(.052+.088*tree);
  float limb=abs(fract(pine)-.5)+.34*v-.06*fract(4.*v);
  float grove=(1.-smoothstep(.34,.44,limb))*step(0.,v)*step(v,1.)*smoothstep(.14,.50,abs(gx));
  c=mix(c,vec3(.020,.080,.100)+vec3(.025,.079,.09)*fract(pine),grove*.92);
  c=mix(c,vec3(.012,.046,.062),smoothstep(.004,-.004,y-r3));
  float shelf=abs(y-H-.006-.008*sin(gx*55.));
  c+=vec3(.09,.24,.27)*(1.-smoothstep(.001,.008,shelf))*smoothstep(.12,.28,abs(gx))*gl;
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
  // the gate in the water
  vec2 g=(u-vec2(a*.50,H))/.31;float gx=abs(g.x);
  float post=step(abs(gx-.350+.03*g.y),.036)*step(g.y,.90);
  float gate=max(post,step(gx,.47)*step(abs(g.y-.68),.038));
  gate=max(gate,step(gx,.030)*step(abs(g.y-.79),.09));
  gate=max(gate,step(gx,.62)*step(abs(g.y-.93-.16*gx*gx),.055));
  vec3 red=mix(vec3(.42,.055,.030),vec3(.86,.19,.08),smoothstep(-.1,.45,g.x)*.75+.12);
  red=mix(red,vec3(.10,.03,.035),step(.955+.16*gx*gx,g.y));
  // Vermilion joinery with brass collars on the posts, sunlit roof and name tablet.
  float band=step(abs(gx-.350+.03*g.y),.047)*step(abs(g.y-.595),.021);
  float tab=step(gx,.066)*step(abs(g.y-.79),.089);
  red=mix(red,vec3(.14,.043,.042),max(band,tab));
  float rim=1.-smoothstep(.007,.017,abs(g.y-.98-.16*gx*gx));
  float gilt=max(tab*step(.047,gx),max(band*.8,rim*step(gx,.63)));
  c=mix(c,red,max(gate,max(band,tab))*step(0.,g.y));
  c+=vec3(.86,.46,.10)*gilt*(.63+.34*smoothstep(-.5,.5,g.x));
  c+=vec3(1.,.66,.12)*tab*step(gx,.025)*step(.32,fract(g.y*24.));
  // maples on both banks
  float side=smoothstep(a*.30,0.,u.x)+smoothstep(a*.74,a*1.02,u.x)*.8;
  float r3=H+.018+.030*noise(vec2(u.x*30.,5.))+side*(.19+.20*fbm(vec2(u.x*5.5,9.)));
  float leaf=fbm(u*vec2(24.,27.)+3.);
  vec3 tree=mix(vec3(.17,.028,.030),mix(vec3(.80,.15,.045),vec3(.95,.45,.09),noise(u*vec2(5.,6.)+8.)),smoothstep(.36,.72,leaf)*(.45+.55*smoothstep(H,r3,y)));
  float tips=y-r3+.05*(leaf-.5);
  tree+=vec3(.80,.32,.035)*smoothstep(.50,.73,leaf)*smoothstep(-.12,.01,tips);
  c=mix(c,tree,smoothstep(.006,-.006,tips));
  c+=vec3(.60,.18,.02)*exp(-abs(tips)*95.)*leaf*side;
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
  float puff=fbm(u*vec2(7.,8.)+21.),tip=fbm(u*vec2(30.,32.)+2.);
  float r3=H+.016+.03*noise(vec2(u.x*16.,5.))+side*(.22+.20*noise(vec2(u.x*6.,2.)));
  vec3 bloom=mix(vec3(.86,.50,.62),vec3(1.,.90,.93),smoothstep(.30,.62,puff*.55+tip*.45+.25*(y-H)));
  // Tiny five-lobed blossoms at the crowns, warm white with carmine hearts.
  vec2 bud=u*32., bc=fract(bud)-.5;
  float petals=.26+.065*cos(5.*atan(bc.y,bc.x+.0001));
  float flower=(1.-smoothstep(petals,petals+.09,length(bc)))*step(.53,hash(floor(bud)));
  bloom=mix(bloom,mix(vec3(.92,.30,.48),vec3(1.,.98,.96),smoothstep(.05,.15,length(bc))),flower*.82);
  c=mix(c,bloom,smoothstep(.010,-.010,y-r3+.10*(tip-.5)));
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
  float r1=.46+.33*ridge(u.x,1.05,53.);
  // the side that faces the light is bright, the other blue
  float f1=.5+(ridge(u.x+.012,1.05,53.)-ridge(u.x-.012,1.05,53.))*9.+(fbm(vec2(u.x*7.+y*3.,y*5.-u.x*2.))-.47)*.9;
  c=mix(c,mix(vec3(.23,.35,.53),mix(vec3(.17,.27,.45),vec3(.62,.76,.92),smoothstep(.30,.72,f1)),smoothstep(H,r1,y)),smoothstep(.004,-.004,y-r1));
  float r2=H+.03+.20*ridge(u.x,1.9,29.);
  float f2=.5+(ridge(u.x+.012,1.9,29.)-ridge(u.x-.012,1.9,29.))*6.+(fbm(vec2(u.x*9.-y*4.,y*7.))-.47)*.7;
  c=mix(c,mix(vec3(.40,.54,.72),vec3(.72,.84,.95),smoothstep(.28,.74,f2)),smoothstep(.004,-.004,y-r2));
  // firs
  float tx=u.x*19.,ti=floor(tx),tf=fract(tx)-.5;
  float th=(.055+.085*hash(vec2(ti,3.)))*step(.30,hash(vec2(ti,8.)))*smoothstep(.10,.34,abs(u.x/a-.52));
  float up=(y-H-.006)/max(th,.001);
  float fir=step(0.,up)*step(up,1.)*step(abs(tf),(1.-up)*.30*(.72+.28*step(.5,fract(up*5.)))+.015);
  c=mix(c,mix(vec3(.035,.085,.14),vec3(.55,.68,.82),step(.62,fract(up*5.))*.45),fir);
  c+=vec3(.24,.40,.64)*fir*smoothstep(.67,.94,fract(up*5.));
  c+=vec3(.34,.54,.70)*exp(-abs(y-r2)*120.)*.36*(1.-fir);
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
  float calm=mix(1.,.28,S)*(.75+.45*F);
  for(int i=0;i<6;i++){
    float k=float(i);
    // the tops lean forward, the great wave on the left most of all
    float big=i==2?exp(-pow((u.x-a*.35)*2.3,2.)):0.;
    float base=H+.035-.078*k;
    float x=u.x-max(u.y-base,0.)*(.55+big*.75);
    float h=base+(crestAt(x,k)+big*.42*(.84+.16*sin(P*.8)))*calm;
    float fing=.016*fbm(vec2(x*34.+P*2.,k*5.))+.010*abs(sin(x*62.+k))*(.6+big);
    float d=h-u.y;
    if(d>0.){
      vec3 deep=mix(vec3(.42,.58,.68),vec3(.075,.17,.33),min(1.,k*.17+.12));
      // printed stripes follow the wave
      float st=fract(d*(17.-k)+.35*sin(x*5.+k*2.+P*.5));
      vec3 w=mix(deep,mix(deep,vec3(.80,.86,.84),.62),smoothstep(.60,.64,st)*smoothstep(.34,.03,d)*.85);
      float foam=.015+fing+.030*big;
      w=mix(vec3(.975,.95,.88),w,smoothstep(foam,foam+.003,d));
      w=mix(vec3(.06,.11,.22),w,smoothstep(.0025,.0045,d));
      w=mix(vec3(.06,.11,.22),w,smoothstep(.0012,.003,abs(d-foam)));
      // A second narrow key line follows each cut in the wood.
      float stroke=1.-smoothstep(.016,.052,abs(st-.50));
      w=mix(w,vec3(.08,.18,.32),stroke*.56*step(foam+.005,d));
      float fingers=sin(x*96.+P*3.+k*5.);
      float comb=smoothstep(.42,.98,fingers)*smoothstep(.042,.01,d-foam);
      w=mix(w,vec3(.99,.97,.91),comb*step(foam,d)*(.24+.65*big));
      c=w;
    }else if(i==2&&big>.12){
      // Detached droplets with an indigo outline on the cream paper.
      vec2 seed=vec2((x+.025*P)*21.,d*34.);
      float dotR=length((fract(seed)-.5)*vec2(1.2,.94));
      float spray=step(.64,hash(floor(seed)))*smoothstep(.116,.014,-d)*big;
      c=mix(c,mix(vec3(1.,.98,.90),vec3(.08,.17,.31),smoothstep(.16,.22,dotR)),spray*(1.-smoothstep(.20,.30,dotR)));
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
      world: `
vec3 world(vec2 u,float a){
  float y=u.y;
  vec3 c=mix(vec3(.115,.235,.130),vec3(.014,.052,.040),smoothstep(H,1.,y));
  // moonlight falls through the leaves
  vec2 m=u-vec2(a*.60,1.02);
  float ang=atan(m.x,-m.y);
  float ray=smoothstep(.42,.80,fbm(vec2(ang*7.,T*.02)))*exp(-length(m)*1.5);
  c+=vec3(.36,.52,.25)*ray*.75+vec3(.22,.34,.17)*exp(-length(m)*2.1)*.7;
  // trunks, three rows deep
  for(int i=0;i<3;i++){
    float k=float(i),s=5.2-1.5*k,x=u.x*s+k*3.7+.10*sin(y*(3.+k)+k*2.);
    float id=floor(x),f=abs(fract(x)-.5-(hash(vec2(id,k))-.5)*.5);
    float w=(.055+.055*hash(vec2(id,k+5.)))*(1.+.9*smoothstep(H+.16,H,y))*step(.34-.04*k,hash(vec2(id,k+9.)));
    vec3 t=mix(vec3(.062,.135,.085),vec3(.010,.030,.022),k*.5);
    c=mix(c,t,smoothstep(w,w-.012*s,f)*(.80+.10*k));
    // A fine line of light on the side of each trunk facing the clearing.
    float inward=step(0.,(.5-fract(x))*m.x);
    t+=vec3(.014,.024,.006)*ray;
    c+=vec3(.15,.26,.08)*exp(-abs(w-f)*43.)*step(.01,w)*inward*(.23+ray);
    float lf=fbm(u*vec2(6.+3.*k,7.+3.*k)+k*13.);
    c=mix(c,t*1.25,smoothstep(.50,.60,lf+(y-.83)*(.9+.3*k))*.85);
  }
  // A scattering of distant lights behind the larger moving ones.
  vec2 swarm=vec2(u.x*5.5,(y-H)*7.);
  vec2 box=floor(swarm);
  float l=hash(box+9.);
  vec2 off=fract(swarm)-.5+.23*sin(vec2(18.,30.)*l+T*.4);
  float flash=step(.46,l)*(.55+.45*sin(l*30.+T*1.5))*smoothstep(.91,.52,y);
  c+=vec3(.71,.96,.17)*(exp(-dot(off,off)*420.)+.18*exp(-dot(off,off)*24.))*flash;
  // ferns on the bank
  float r3=H+.018+.030*noise(vec2(u.x*9.,4.))+.050*pow(abs(sin(u.x*38.+3.*noise(vec2(u.x*6.,1.)))),5.)*noise(vec2(u.x*11.,7.));
  c=mix(c,vec3(.012,.040,.026),smoothstep(.004,-.004,y-r3));
  float mist=fbm(vec2(u.x*1.1-T*.03,y*4.+2.));
  c+=vec3(.16,.25,.13)*smoothstep(.15,.0,abs(y-H-.05))*mist*.60;
  return c;
}`,
      water: mirror({
        deep: ".020,.085,.050", crest: ".55,.80,.42", glint: ".80,.95,.55", lx: ".60",
        // water lilies near the banks
        foam: `
  vec2 lc=vec2(q.x*1.9,q.y*2.6),li=floor(lc),lf=fract(lc)-.5-(vec2(hash(li+1.),hash(li+6.))-.5)*.36;
  float pad=smoothstep(.34,.31,length(lf))*step(.52,hash(li+3.))*smoothstep(.16,.36,abs(u.x/a-.5))*step(.12,abs(atan(lf.y,lf.x)-.6));
  c=mix(c,mix(vec3(.050,.135,.065),vec3(.14,.29,.12),smoothstep(-.3,.3,lf.x+lf.y)),pad*.94);
  float rib=abs(sin(atan(lf.y,lf.x+.0001)*4.));
  c+=vec3(.16,.26,.07)*pad*((1.-smoothstep(.02,.10,rib))*.38+smoothstep(.26,.34,length(lf))*.55);
  `,
      }),
      grey: ".95,1.05,.97", drop: "225,250,190", air: "firefly", many: 34,
    },

    {
      id: "unga", ja: "運河", name: "Neon canal", says: "A city in the rain, long after midnight",
      world: `
vec3 neon(float h){ return h<.30?vec3(1.,.20,.52):h<.55?vec3(.14,.86,.95):h<.75?vec3(.66,.34,1.):h<.90?vec3(1.,.56,.18):vec3(.35,1.,.62); }
vec3 world(vec2 u,float a){
  float y=u.y;
  vec3 c=mix(vec3(.30,.10,.31),vec3(.030,.022,.075),smoothstep(H,.98,y));
  c+=vec3(.16,.05,.15)*fbm(vec2(u.x*1.2-T*.015,y*3.))*smoothstep(1.,.5,y);
  for(int i=0;i<3;i++){
    float k=float(i),s=4.6-.95*k,x=u.x*s+k*4.3,id=floor(x),f=fract(x);
    float h=hash(vec2(id,k+2.)),h2=hash(vec2(id,k+7.));
    // the nearest row leaves the middle open
    float gap=i==2?smoothstep(.10,.16,abs((id+.5-k*4.3)/s/a-.52)):1.;
    float top=H+(.20+.40*h)*(1.-.19*k)*mix(.25,1.,gap);
    float house=step(y,top)*step(.006*s,f);
    vec3 wall=mix(vec3(.135,.060,.175),vec3(.030,.020,.062),k*.5)*(.75+.5*smoothstep(H+.3,H,y));
    vec2 w=vec2(f*(5.+floor(h2*4.)),(y-H)*(30.-5.*k)),wi=floor(w),wf=fract(w);
    float on=step(.66-.06*k,hash(wi+vec2(id*3.1,k*17.)))*step(.22,wf.x)*step(wf.x,.80)*step(.28,wf.y)*step(wf.y,.74)*step(y,top-.02);
    wall+=mix(vec3(.95,.66,.34),vec3(.40,.72,.90),step(.72,hash(wi+id)))*on*(.30+.16*k);
    // Cool rooflines, aerials and slow red beacons behind the next row.
    float ay=y-top, ax=(f-.30-.38*h2)/s;
    float mast=step(.56,h2)*step(0.,ay)*step(ay,.048)*step(abs(ax),.0025);
    c=mix(c,wall,mast);
    if(ay>0.&&ay<.12&&h2>.56){
      vec2 b=vec2(ax,ay-.048);
      c+=vec3(1.,.045,.135)*(.63+.28*sin(T*1.8+h*10.))*exp(-length(b)*78.);
    }
    wall+=vec3(.26,.15,.46)*smoothstep(-.009,0.,ay);
    wall+=vec3(.14,.21,.34)*smoothstep(.04,.014,f);
    c=mix(c,wall,house);
    // signs
    if(i>0&&h2>.28){
      vec2 p=vec2((f-.22-.5*h)/s,y-H-.085-.10*h2);float sh=.060+.075*h;
      vec2 b=abs(p)-vec2(.017+.008*h2,sh);float d=max(b.x,b.y);
      float lit=(.86+.14*sin(T*(1.5+h*3.)+h2*30.))*step(.04,fract(T*.11+h2*9.))*gap;
      vec3 n=neon(hash(vec2(id+3.,k)));
      c+=n*exp(-max(d,0.)*26.)*.40*lit;
      float glyph=step(.22,fract((p.y+sh)*34.))*step(.34,hash(floor(vec2(p.x*260.,(p.y+sh)*150.))+id));
      c=mix(c,mix(n*.30,mix(n,vec3(1.),.55),glyph),smoothstep(.002,-.001,d)*lit);
      c=mix(c,n*1.15,smoothstep(.0035,.0015,abs(d))*lit);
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
}`,
      water: mirror({
        deep: ".035,.020,.075", crest: ".75,.45,.90", glint: ".95,.55,.85", lx: ".52", cover: ".06",
        // wet light, drawn out downwards
        foam: "for(int i=0;i<4;i++){float k=float(i);c+=world(vec2(u.x+bend*(.8+.5*k),H+.03+(H-u.y)*(.25+.45*k)),a)*.13;}c*=.86;",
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
  float plume=fbm(vec2(u.x*2.6-T*.030,y*2.8-T*.055)+fbm(u*3.-T*.02));
  float in0=smoothstep(.26+.62*max(sm.y,0.),.0,abs(sm.x-.45*max(sm.y,0.)))*smoothstep(-.05,.10,sm.y);
  c=mix(c,mix(vec3(.60,.17,.055),vec3(.085,.048,.055),smoothstep(-.02,.22,sm.y+.18*(plume-.5))),in0*smoothstep(.30,.62,plume)*.92);
  c+=vec3(1.,.34,.07)*exp(-length(sm*vec2(1.,1.3))*6.)*.85*live*(.85+.15*sin(T*1.7));
  float cl=fbm(vec2(u.x*1.3-T*.016,y*5.));
  c=mix(c,vec3(.17,.050,.040),smoothstep(.48,.78,cl)*.55*smoothstep(.45,.75,y));
  // Ash rising through the plume, cooling as it drifts.
  if(abs(sm.x)<.48&&sm.y>-.11){
    vec2 ash=vec2((sm.x-.55*sm.y)*32.,sm.y*29.-T*1.35);
    vec2 coal=fract(ash)-.5;
    float heat=step(.70,hash(floor(ash)))*exp(-abs(sm.x-.5*sm.y)*6.)*live;
    c+=vec3(1.,.57,.13)*exp(-dot(coal,coal)*24.)*heat;
  }
  // the mountain
  float mx=abs(u.x-top.x);
  float m=H+.385-.40*pow(mx/.80,.66)+.045*(ridge(u.x,5.,3.)-.5);
  m=min(m,top.y-.004+.010*noise(vec2(u.x*50.,2.)));
  float rock=fbm(vec2(u.x*11.,y*13.));
  vec3 mc=mix(vec3(.135,.042,.032),vec3(.034,.017,.021),smoothstep(H,top.y,y))*(.65+.8*rock);
  // rivers of fire down its sides
  float run=0.;
  for(int i=0;i<4;i++){
    float k=float(i),dn=max(top.y-y,0.);
    float px=top.x+(k-1.5)*(.040+.46*dn)+.045*sin(dn*(13.+3.*k)+k*2.)*(.3+dn*2.);
    float w=.0075+.022*dn*hash(vec2(k,4.));
    run=max(run,smoothstep(w,w*.25,abs(u.x-px))*(.65+.35*fbm(vec2(u.x*40.,y*16.+P*1.6))));
    run=max(run,.24*exp(-abs(u.x-px)*34.));
  }
  mc+=mix(vec3(.85,.13,.02),vec3(1.,.72,.24),run)*run*(.42+.75*live);
  float depth=top.y-y;
  float vein=abs(fract(rock*3.+depth*1.4)-.5);
  mc+=vec3(1.,.24,.025)*(1.-smoothstep(.012,.064,vein))*smoothstep(.025,.15,run)*live*.53;
  mc+=vec3(.85,.19,.025)*exp(-abs(m-y)*54.)*live*.45;
  c=mix(c,mc,smoothstep(.004,-.004,y-m));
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
