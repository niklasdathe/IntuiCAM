// Turns the output of `modulathe_render` into PNGs: section.svg -> section.png and
// assembly.json -> assembly.png (iso projection, painter's algorithm, flat shading).
// usage: node modulathe_render.mjs dir [png_dir]   (needs `playwright` with Chromium)
import fs from 'fs';
import { createRequire } from 'module';
const { chromium } = createRequire(import.meta.url)('playwright');
const dir = process.argv[2], outDir = process.argv[3] ?? dir;
const parts = JSON.parse(fs.readFileSync(`${dir}/assembly.json`));
const colours = { headstock: '#7a8794', chuck: '#8896a8', jaws: '#c0392b', carriage: '#b9b3a4',
  cross_slide: '#a39d8f', toolpost: '#2a7fb8', bar: '#e0c36a' };
const html = `<body style="margin:0;background:#fbfbf8"><canvas id=c width=1600 height=1000></canvas><script>
const parts=${JSON.stringify(parts)}, colours=${JSON.stringify(colours)};
// machine (x,y,z) -> screen: view from +x,-y,+z-ish iso; z (spindle) runs right-up.
const az=-35*Math.PI/180, el=25*Math.PI/180;
const P=([x,y,z])=>{const a=z*Math.cos(az)-y*Math.sin(az), d=z*Math.sin(az)+y*Math.cos(az);
 return [a, x*Math.cos(el)-d*Math.sin(el), x*Math.sin(el)+d*Math.cos(el)];};
const tris=[];
const add=(k,list)=>{for(const t of list){const q=t.map(P);const u=[0,1,2].map(i=>q[1][i]-q[0][i]),w=[0,1,2].map(i=>q[2][i]-q[0][i]);
 let n=[u[1]*w[2]-u[2]*w[1],u[2]*w[0]-u[0]*w[2],u[0]*w[1]-u[1]*w[0]];const l=Math.hypot(...n)||1;n=n.map(c=>c/l);
 tris.push({k,q,n,d:(q[0][2]+q[1][2]+q[2][2])/3});}};
for(const [k,v] of Object.entries(parts)) k==='jaws'?v.forEach(j=>add(k,j)):add(k,v);
tris.sort((a,b)=>b.d-a.d);
let xs=[],ys=[];tris.forEach(t=>t.q.forEach(p=>{xs.push(p[0]);ys.push(p[1]);}));
const x0=Math.min(...xs),x1=Math.max(...xs),y0=Math.min(...ys),y1=Math.max(...ys);
const s=Math.min(1400/(x1-x0),800/(y1-y0)),ox=100-x0*s,oy=900+y0*s;
const S=p=>[ox+p[0]*s,oy-p[1]*s];
const g=c.getContext('2d');g.fillStyle='#fbfbf8';g.fillRect(0,0,1600,1000);
const shade=(hex,f)=>'#'+[1,3,5].map(i=>Math.round(parseInt(hex.substr(i,2),16)*f).toString(16).padStart(2,'0')).join('');
for(const t of tris){const f=0.45+0.55*Math.abs(t.n[0]*0.4+t.n[1]*0.5+t.n[2]*0.77)/1.0;
 g.beginPath();t.q.forEach((p,i)=>{const [X,Y]=S(p);i?g.lineTo(X,Y):g.moveTo(X,Y)});g.closePath();
 g.fillStyle=shade(colours[t.k],Math.min(f,1.1));g.fill();g.strokeStyle=g.fillStyle;g.lineWidth=0.6;g.stroke();}
g.font='20px sans-serif';g.fillStyle='#222';
const arrow=(v,l,c)=>{const o=S(P([0,0,0])),e=S(P(v));g.strokeStyle=c;g.lineWidth=3;g.beginPath();g.moveTo(...o);g.lineTo(...e);g.stroke();g.fillStyle=c;g.fillText(l,e[0]+6,e[1]-6);};
arrow([0,0,-130],'-Z (to headstock)','#555');arrow([0,0,130],'+Z (to tailstock)','#00a');arrow([95,0,0],'+X (radial)','#a00');arrow([0,95,0],'+Y','#070');
g.fillStyle='#222';g.font='24px sans-serif';g.fillText('ModuLathe v2 assembly: toolpost at planned start pose (iso view). Z spindle axis, z=0 jaw front face',20,36);
const L=[['headstock','headstock'],['chuck','chuck body'],['jaws','jaws'],['toolpost','toolpost'],['cross_slide','cross slide'],['carriage','carriage'],['bar','bar stock']];
L.forEach(([k,n],i)=>{g.fillStyle=colours[k];g.fillRect(20,60+i*26,18,18);g.fillStyle='#222';g.font='18px sans-serif';g.fillText(n,46,75+i*26);});
</script></body>`;
const b = await chromium.launch();
const pg = await b.newPage({ viewport: { width: 1600, height: 1000 }, deviceScaleFactor: 2 });
await pg.setContent(html);
await pg.locator('canvas').screenshot({ path: `${outDir}/assembly.png` });
const svg = fs.readFileSync(`${dir}/section.svg`, 'utf8');
const sp = await b.newPage({ viewport: { width: 800, height: 600 }, deviceScaleFactor: 2 });
await sp.setContent(`<body style="margin:0">${svg}</body>`);
await sp.locator('svg').screenshot({ path: `${outDir}/section.png` });
await b.close();
