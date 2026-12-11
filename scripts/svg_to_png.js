// Renders an SVG (plus an optional caption text file) to a PNG at device scale 2, with
// headless Chromium via Playwright.
//   node scripts/svg_to_png.js <in.svg> <out.png> [caption.txt]
const fs = require('fs');
const { chromium } = require('playwright');

(async () => {
  const [svgPath, pngPath, capPath] = process.argv.slice(2);
  const svg = fs.readFileSync(svgPath, 'utf8');
  const cap = capPath ? fs.readFileSync(capPath, 'utf8') : '';
  const esc = (t) => t.replace(/&/g, '&amp;').replace(/</g, '&lt;');
  const html = `<body style="margin:0;background:#fbfbf8;width:1100px;font-family:Helvetica,Arial,sans-serif">
    ${svg}<div style="padding:10px 12px;font-size:14px;line-height:1.4;color:#222;border-top:1px solid #ccc">${esc(cap)}</div></body>`;
  const b = await chromium.launch();
  const page = await b.newPage({ viewport: { width: 1100, height: 600 }, deviceScaleFactor: 2 });
  await page.setContent(html);
  await page.locator('body').screenshot({ path: pngPath });
  await b.close();
})();
