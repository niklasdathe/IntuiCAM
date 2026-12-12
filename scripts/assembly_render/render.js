// Renders the ModuLathe v2 meshes (`intuicam machine-model --full --pose zero --stl-dir`,
// one sub-folder per kinematic group, as kept in linuxcnc-lathe-sim's
// vismach/models/modulathe_v2/) as an orthographic iso view with three.js in headless
// Chromium. The slides are moved to a pose: carriage_z by z, cross_slide_x by (x, z).
//   npm i three@0.170   (three.js, MIT; a render tool only, never shipped or committed)
//   node scripts/assembly_render/render.js <models_dir> <out.png> [z=60] [x=30] [title]
// The README image uses the start pose MachineProfile::MODULATHE_START_Z/_X (60, 30).
const fs = require('fs'), path = require('path'), http = require('http');
const { chromium } = require('playwright');
const [models, out, z = '60', x = '30', title = 'ModuLathe v2: 109 meshes (upstream assembly, the parts it leaves out, chuck), native B-rep, start pose'] = process.argv.slice(2);
const three = path.resolve(path.dirname(require.resolve('three')), '..'); // three/build/three.cjs -> three/
const groups = ['static', 'spindle', 'carriage_z', 'cross_slide_x', 'tailstock'];
const files = Object.fromEntries(groups.map(g => [g, fs.readdirSync(path.join(models, g)).filter(f => f.endsWith('.stl')).sort()]));
const roots = { '/models/': models, '/three/': three, '/': __dirname };
const server = http.createServer((req, res) => {
  const u = decodeURIComponent(req.url.split('?')[0]);
  if (u === '/files.json') return res.end(JSON.stringify(files));
  const key = Object.keys(roots).find(k => u.startsWith(k));
  const f = path.join(roots[key], u.slice(key.length) || 'index.html');
  fs.readFile(f, (e, d) => { if (e) { res.statusCode = 404; return res.end(); }
    res.setHeader('Content-Type', f.endsWith('.js') ? 'text/javascript' : f.endsWith('.html') ? 'text/html' : 'application/octet-stream'); res.end(d); });
}).listen(0, async () => {
  const port = server.address().port;
  const b = await chromium.launch({ args: ['--use-gl=angle', '--use-angle=swiftshader', '--enable-unsafe-swiftshader'] });
  const p = await b.newPage({ viewport: { width: 1400, height: 860 }, deviceScaleFactor: 1 });
  p.on('pageerror', e => console.error(e.message));
  const q = new URLSearchParams({ z, x, dx: 1, dy: -1.1, dz: 0.9, zoom: 0.83, sy: -12, title });
  await p.goto(`http://127.0.0.1:${port}/index.html?${q}`);
  await p.waitForFunction('window.DONE', null, { timeout: 300000 });
  await p.screenshot({ path: out });
  console.log(`${await p.evaluate('window.DONE')} meshes -> ${out}`);
  await b.close(); server.close();
});
