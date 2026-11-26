// Draws the Tabby Pro app icon (the running cat on a dark rounded square with a cyan glow) and writes menubar/TabbyPro.icns.
// Run: node menubar/make-icon.cjs   (needs the playwright package of this repo and macOS sips + iconutil)
const { chromium } = require('playwright');
const { execFileSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const here = __dirname;
const cat = `data:image/png;base64,${fs.readFileSync(path.join(here, '..', 'assets', 'runner', 'cat_2.png')).toString('base64')}`;
const html = `<!doctype html><html><body style="margin:0;background:transparent">
<div style="width:1024px;height:1024px;position:relative">
  <div style="position:absolute;inset:100px;border-radius:200px;background:radial-gradient(circle at 50% 38%,#16264a 0%,#0a1226 70%);
    box-shadow:0 0 0 6px #4de3ff33 inset,0 24px 60px #0008"></div>
  <div style="position:absolute;left:222px;top:272px;width:580px;height:580px;background:#4de3ff;
    -webkit-mask:url(${cat}) center/contain no-repeat;mask:url(${cat}) center/contain no-repeat;
    image-rendering:pixelated;filter:drop-shadow(0 0 28px #4de3ffaa)"></div>
</div></body></html>`;

(async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'tabby-icon-'));
  const page = path.join(dir, 'icon.html');
  fs.writeFileSync(page, html);
  const browser = await chromium.launch();
  const tab = await browser.newPage({ viewport: { width: 1024, height: 1024 } });
  await tab.goto(`file://${page}`);
  await tab.waitForTimeout(300);
  const big = path.join(dir, 'icon.png');
  await tab.screenshot({ path: big, omitBackground: true });
  await browser.close();

  const set = path.join(dir, 'TabbyPro.iconset');
  fs.mkdirSync(set);
  for (const size of [16, 32, 128, 256, 512]) {
    execFileSync('sips', ['-z', size, size, big, '--out', path.join(set, `icon_${size}x${size}.png`)], { stdio: 'ignore' });
    execFileSync('sips', ['-z', size * 2, size * 2, big, '--out', path.join(set, `icon_${size}x${size}@2x.png`)], { stdio: 'ignore' });
  }
  execFileSync('iconutil', ['-c', 'icns', set, '-o', path.join(here, 'TabbyPro.icns')]);
  fs.copyFileSync(big, path.join(dir, '..', 'tabby-pro-icon-preview.png'));
  console.log('wrote', path.join(here, 'TabbyPro.icns'));
})();
