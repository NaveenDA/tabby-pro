// Draws the Tabby Pro app icon (the menu bar's screen-cat on a dark rounded square with a cyan glow) and writes menubar/TabbyPro.icns.
// Run: node menubar/make-icon.cjs   (needs the playwright package of this repo and macOS sips + iconutil)
const { chromium } = require('playwright');
const { execFileSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const here = __dirname;
// The same drawing as TabbyPro.icon in TabbyPro.swift (a 26 x 18 canvas), with y turned over because SVG counts down from the top.
const cat = `<svg viewBox="0 0 26 18" width="620" height="429" style="overflow:visible">
  <rect x="1.5" y="5.5" width="23" height="11" rx="3.2" fill="none" stroke="#4de3ff" stroke-width="1.7"/>
  <polygon points="3.4,6.4 3.4,1.2 8.6,6.4" fill="#4de3ff"/>
  <polygon points="22.6,6.4 22.6,1.2 17.4,6.4" fill="#4de3ff"/>
  <circle cx="9.4" cy="11" r="1.8" fill="#4de3ff"/>
  <circle cx="16.6" cy="11" r="1.8" fill="#4de3ff"/>
</svg>`;
const html = `<!doctype html><html><body style="margin:0;background:transparent">
<div style="width:1024px;height:1024px;position:relative">
  <div style="position:absolute;inset:100px;border-radius:200px;background:radial-gradient(circle at 50% 38%,#16264a 0%,#0a1226 70%);
    box-shadow:0 0 0 6px #4de3ff33 inset,0 24px 60px #0008"></div>
  <div style="position:absolute;inset:0;display:grid;place-items:center;filter:drop-shadow(0 0 26px #4de3ffaa)">${cat}</div>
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
