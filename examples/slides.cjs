#!/usr/bin/env node
/**
 * Rotating dashboard for the Thermalright Trofeo Vision 9.16 screen (1920x462).
 *
 * Each tick: draw the current slide in a headless browser, take a screenshot,
 * and send it to the screen with `trcc display send-image` (trcc-linux).
 *
 * Usage:
 *   node examples/slides.cjs              rotate slides and send them to the screen
 *   node examples/slides.cjs --preview    write each slide to a PNG and exit (no screen needed)
 *
 * Environment (all optional):
 *   TRCC_DEVICE   USB id of the screen         (default 0416:5408)
 *   TRCC_BIN      path to the trcc command     (default ~/.local/bin/trcc)
 *   WORK_MAP_URL  the live work map page       (default http://127.0.0.1:47321/)
 *   TICK_MS       how often the picture is redrawn and sent   (default 5000)
 *   SLIDE_MS      how long each slide stays up                (default 20000)
 */
const { chromium } = require('playwright');
const { execFile } = require('node:child_process');
const { promisify } = require('node:util');
const os = require('node:os');
const path = require('node:path');
const fs = require('node:fs/promises');

const run = promisify(execFile);

const W = 1920;
const H = 462;
const DEVICE = process.env.TRCC_DEVICE || '0416:5408';
const TRCC = process.env.TRCC_BIN || path.join(os.homedir(), '.local/bin/trcc');
const WORK_MAP_URL = process.env.WORK_MAP_URL || 'http://127.0.0.1:47321/';
const TICK_MS = Number(process.env.TICK_MS || 5000);
const SLIDE_MS = Number(process.env.SLIDE_MS || 20000);
const OUT_DIR = path.join(os.tmpdir(), 'bar-screen');
const MAX_CARDS = 4;

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

/** Wraps slide content in a 1920x462 dark page. */
function page(body, extraCss = '') {
  return `<!doctype html><html><meta charset="utf-8"><style>
    html,body{margin:0;width:${W}px;height:${H}px;background:#0b0d14;color:#e7e9f0;
      font-family:ui-monospace,SFMono-Regular,Menlo,monospace;overflow:hidden}
    .center{width:${W}px;height:${H}px;display:flex;align-items:center;justify-content:center}
    ${extraCss}
  </style><body>${body}</body></html>`;
}

const state = { browser: null, slidePage: null, mapPage: null };

/** Slide: the live work map, one card per Claude session, side by side. */
async function workMapSlide() {
  try {
    if (!state.mapPage) {
      state.mapPage = await state.browser.newPage({ viewport: { width: 1100, height: 900 } });
      await state.mapPage.goto(WORK_MAP_URL, { waitUntil: 'domcontentloaded', timeout: 8000 });
    }
    await state.mapPage.waitForSelector('.card', { timeout: 4000 });
    const cards = (await state.mapPage.$$('.card')).slice(0, MAX_CARDS);
    const images = [];
    for (const card of cards) {
      const png = await card.screenshot();
      images.push(`<img src="data:image/png;base64,${png.toString('base64')}">`);
    }
    return page(`<div class="center" style="gap:24px">${images.join('')}</div>`, 'img{height:430px;width:auto}');
  } catch {
    // The page may have restarted. Drop it so the next tick reconnects.
    await state.mapPage?.close().catch(() => {});
    state.mapPage = null;
    return page('<div class="center" style="font-size:56px;color:#8a90a2">Work map is not running</div>');
  }
}

/** Slide: the time and date. */
async function clockSlide() {
  const now = new Date();
  const time = now.toLocaleTimeString('en-GB', { hour: '2-digit', minute: '2-digit' });
  const date = now.toLocaleDateString('en-GB', {
    weekday: 'long',
    day: 'numeric',
    month: 'long',
    year: 'numeric',
  });
  return page(
    `<div class="center" style="flex-direction:column">
       <div style="font-size:290px;font-weight:700;line-height:1;letter-spacing:6px">${time}</div>
       <div style="font-size:64px;color:#c8a46e;margin-top:14px">${date}</div>
     </div>`,
  );
}

/** CPU use per core over a short window, from the kernel's tick counters. */
async function sampleCpu(windowMs = 600) {
  const snap = () => os.cpus().map((core) => core.times);
  const before = snap();
  await sleep(windowMs);
  const after = snap();
  const cores = after.map((times, i) => {
    const idle = times.idle - before[i].idle;
    const total = Object.keys(times).reduce((sum, key) => sum + (times[key] - before[i][key]), 0);
    return total > 0 ? Math.round(100 * (1 - idle / total)) : 0;
  });
  const overall = Math.round(cores.reduce((sum, value) => sum + value, 0) / cores.length);
  return { overall, cores };
}

/**
 * Memory in use, close to Activity Monitor's "Memory Used":
 * active + wired + compressed pages (os.freemem() is misleading on macOS because of caches).
 */
async function readMemory() {
  const [{ stdout: vm }, { stdout: total }] = await Promise.all([
    run('vm_stat'),
    run('sysctl', ['-n', 'hw.memsize']),
  ]);
  const pageSize = Number(/page size of (\d+) bytes/.exec(vm)?.[1] ?? 16384);
  const pages = (label) => Number(new RegExp(`${label}:\\s+(\\d+)`).exec(vm)?.[1] ?? 0);
  const usedBytes =
    (pages('Pages active') + pages('Pages wired down') + pages('Pages occupied by compressor')) * pageSize;
  const totalBytes = Number(total);
  return {
    pct: Math.round((100 * usedBytes) / totalBytes),
    usedGb: usedBytes / 2 ** 30,
    totalGb: totalBytes / 2 ** 30,
  };
}

/** Teal when calm, amber when busy, red when close to the limit. */
const levelColour = (pct) => (pct >= 90 ? '#e5604d' : pct >= 70 ? '#c8a46e' : '#5fd4c4');

function ring({ pct, label, sub }) {
  const radius = 150;
  const circumference = 2 * Math.PI * radius;
  const colour = levelColour(pct);
  return `<svg width="360" height="360" viewBox="0 0 360 360">
    <circle cx="180" cy="180" r="${radius}" fill="none" stroke="#1b2030" stroke-width="22"/>
    <circle cx="180" cy="180" r="${radius}" fill="none" stroke="${colour}" stroke-width="22" stroke-linecap="round"
      stroke-dasharray="${((pct / 100) * circumference).toFixed(1)} ${circumference.toFixed(1)}"
      transform="rotate(-90 180 180)"/>
    <text x="180" y="104" text-anchor="middle" font-size="30" letter-spacing="6" fill="#8a90a2">${label}</text>
    <text x="180" y="212" text-anchor="middle" font-size="104" font-weight="700" fill="#e7e9f0">${pct}<tspan font-size="46" fill="#8a90a2">%</tspan></text>
    <text x="180" y="264" text-anchor="middle" font-size="28" fill="${colour}">${sub}</text>
  </svg>`;
}

/** Slide: CPU and memory of this Mac, as two gauges and one bar per core. */
async function systemSlide() {
  const [cpu, memory] = await Promise.all([sampleCpu(), readMemory()]);
  const bars = cpu.cores
    .map(
      (value) => `<div style="flex:1;min-width:0;height:300px;background:#1b2030;border-radius:6px;position:relative;overflow:hidden">
        <div style="position:absolute;left:0;right:0;bottom:0;height:${Math.max(value, 2)}%;background:${levelColour(value)}"></div>
      </div>`,
    )
    .join('');
  return page(
    `<div class="center" style="gap:70px">
       ${ring({ pct: cpu.overall, label: 'CPU', sub: `${cpu.cores.length} cores` })}
       ${ring({ pct: memory.pct, label: 'MEMORY', sub: `${memory.usedGb.toFixed(1)} / ${memory.totalGb.toFixed(0)} GB` })}
       <div style="width:640px">
         <div style="font-size:34px;letter-spacing:6px;color:#8a90a2;margin-bottom:22px">CORES</div>
         <div style="display:flex;gap:8px;align-items:flex-end">${bars}</div>
       </div>
     </div>`,
    `body{background-image:linear-gradient(#11141e 1px,transparent 1px),linear-gradient(90deg,#11141e 1px,transparent 1px);
      background-size:48px 48px}`,
  );
}

const polar = (cx, cy, r, deg) => {
  const rad = (deg * Math.PI) / 180;
  return [cx + r * Math.cos(rad), cy + r * Math.sin(rad)];
};

/** SVG arc from one angle to another (0 degrees is 3 o'clock, angles grow clockwise). */
function arcPath(cx, cy, r, from, to) {
  const [x0, y0] = polar(cx, cy, r, from);
  const [x1, y1] = polar(cx, cy, r, to);
  const sweep = to > from ? 1 : 0;
  const large = Math.abs(to - from) > 180 ? 1 : 0;
  return `M${x0.toFixed(1)} ${y0.toFixed(1)} A${r} ${r} 0 ${large} ${sweep} ${x1.toFixed(1)} ${y1.toFixed(1)}`;
}

/** Ring of tick marks, every `longEvery`th one longer. */
function ticks(cx, cy, rOuter, count, longEvery, shortLen, longLen, colour) {
  let out = '';
  for (let i = 0; i < count; i += 1) {
    const deg = (360 / count) * i;
    const [x0, y0] = polar(cx, cy, rOuter, deg);
    const [x1, y1] = polar(cx, cy, rOuter - (i % longEvery === 0 ? longLen : shortLen), deg);
    out += `<line x1="${x0.toFixed(1)}" y1="${y0.toFixed(1)}" x2="${x1.toFixed(1)}" y2="${y1.toFixed(1)}" stroke="${colour}" stroke-width="2"/>`;
  }
  return out;
}

/** Slide: sci-fi dial. CPU load above the line, memory below, HUD detail around it. */
async function hudSlide() {
  const [cpu, memory] = await Promise.all([sampleCpu(), readMemory()]);
  const now = new Date();
  const cx = 960;
  const cy = 231;
  const bright = '#cfe6ff';
  const line = '#8fbfff';
  const dim = '#27497f';
  const glow = '#4a8cff';
  const text = (x, y, value, size = 16, fill = line, anchor = 'start') =>
    `<text x="${x}" y="${y}" font-size="${size}" fill="${fill}" text-anchor="${anchor}" letter-spacing="2">${value}</text>`;

  const clock = now.toLocaleTimeString('en-GB', { hour: '2-digit', minute: '2-digit' });
  const day = now.toLocaleDateString('en-GB', { weekday: 'short', day: '2-digit', month: 'short' }).toUpperCase();
  const uptime = os.uptime();
  const uptimeText = `${Math.floor(uptime / 86400)}D ${Math.floor((uptime % 86400) / 3600)}H`;
  const load = os.loadavg().map((value) => value.toFixed(2));
  const model = (os.cpus()[0]?.model ?? 'CPU').toUpperCase();

  // Left: one bar per core.
  const coreBars = cpu.cores
    .map((value, i) => {
      const height = Math.max(4, Math.round((value / 100) * 120));
      return `<rect x="${120 + i * 26}" y="${372 - height}" width="14" height="${height}" fill="${line}"/>`;
    })
    .join('');

  // Right: a grid of small cells, lit by core load.
  const cells = [];
  for (let row = 0; row < 3; row += 1) {
    for (let col = 0; col < 8; col += 1) {
      const value = cpu.cores[col] ?? 0;
      const lit = value >= (row + 1) * 25 - 20;
      cells.push(
        `<rect x="${1262 + col * 34}" y="${96 + row * 30}" width="24" height="20" fill="${lit ? line : 'none'}" stroke="${dim}" stroke-width="2" opacity="${lit ? 0.9 : 1}"/>`,
      );
    }
  }

  // Small dial, top right: minutes of the hour.
  const minuteArc = arcPath(1780, 76, 26, -90, -90 + (now.getMinutes() / 60) * 359.9);

  const svg = `<svg width="${W}" height="${H}" viewBox="0 0 ${W} ${H}" style="position:absolute;left:0;top:0"
      font-family="ui-monospace,SFMono-Regular,Menlo,monospace">
    <defs><filter id="g" x="-30%" y="-30%" width="160%" height="160%">
      <feGaussianBlur stdDeviation="4" result="b"/><feMerge><feMergeNode in="b"/><feMergeNode in="SourceGraphic"/></feMerge>
    </filter></defs>

    <!-- left: text, rules, core bars -->
    ${text(100, 84, 'SYSTEM / ONLINE', 20, bright)}
    ${text(100, 112, model, 15)}
    ${text(100, 136, `${cpu.cores.length} CORES / ${os.arch().toUpperCase()}`, 15, dim)}
    <line x1="100" y1="158" x2="700" y2="158" stroke="${dim}" stroke-width="2"/>
    <line x1="100" y1="170" x2="520" y2="170" stroke="${dim}" stroke-width="2"/>
    ${text(100, 206, `UPTIME ${uptimeText}`, 15)}
    ${text(100, 230, `LOAD ${load.join(' / ')}`, 15)}
    ${text(100, 254, `MEMORY ${memory.usedGb.toFixed(1)} / ${memory.totalGb.toFixed(0)} GB`, 15)}
    <line x1="100" y1="284" x2="700" y2="284" stroke="${dim}" stroke-width="2"/>
    ${coreBars}
    <line x1="108" y1="378" x2="${120 + cpu.cores.length * 26}" y2="378" stroke="${line}" stroke-width="2"/>
    ${text(330, 372, 'CORE LOAD', 15, dim)}

    <!-- right: cells, rules, small dial -->
    ${cells.join('')}
    <line x1="1220" y1="212" x2="1820" y2="212" stroke="${dim}" stroke-width="2"/>
    <line x1="1400" y1="224" x2="1820" y2="224" stroke="${dim}" stroke-width="2"/>
    ${text(1262, 268, `CPU ${String(cpu.overall).padStart(3, '0')} %`, 18, bright)}
    ${text(1262, 296, `MEM ${String(memory.pct).padStart(3, '0')} %`, 18, bright)}
    ${text(1262, 332, `NODE ${process.version}`, 15, dim)}
    ${text(1262, 356, 'DISPLAY 1920 X 462', 15, dim)}
    <circle cx="1780" cy="76" r="26" fill="none" stroke="${dim}" stroke-width="3"/>
    <path d="${minuteArc}" fill="none" stroke="${line}" stroke-width="3"/>
    <circle cx="1780" cy="76" r="5" fill="${line}"/>

    <!-- top centre -->
    ${text(cx, 28, `${clock} / ${day}`, 20, bright, 'middle')}

    <!-- dial -->
    <circle cx="${cx}" cy="${cy}" r="214" fill="none" stroke="${dim}" stroke-width="2"/>
    ${ticks(cx, cy, 206, 120, 5, 8, 16, dim)}
    <path d="${arcPath(cx, cy, 186, 200, 250)}" fill="none" stroke="${dim}" stroke-width="4"/>
    <path d="${arcPath(cx, cy, 186, 290, 340)}" fill="none" stroke="${dim}" stroke-width="4"/>
    <path d="${arcPath(cx, cy, 186, 20, 70)}" fill="none" stroke="${dim}" stroke-width="4"/>
    <path d="${arcPath(cx, cy, 186, 110, 160)}" fill="none" stroke="${dim}" stroke-width="4"/>
    <path d="${arcPath(cx, cy, 158, 180, 360)}" fill="none" stroke="${dim}" stroke-width="14"/>
    <path d="${arcPath(cx, cy, 158, 180, 0)}" fill="none" stroke="${dim}" stroke-width="14"/>
    <path d="${arcPath(cx, cy, 158, 180, 180 + cpu.overall * 1.8)}" fill="none" stroke="${glow}" stroke-width="14" filter="url(#g)"/>
    <path d="${arcPath(cx, cy, 158, 180, 180 - memory.pct * 1.8)}" fill="none" stroke="${glow}" stroke-width="14" filter="url(#g)"/>
    <circle cx="${cx}" cy="${cy}" r="124" fill="#04060c" stroke="${line}" stroke-width="2"/>
    <line x1="${cx - 124}" y1="${cy}" x2="${cx + 124}" y2="${cy}" stroke="${line}" stroke-width="2"/>
    ${text(cx - 108, cy - 10, 'CPU', 22, line)}
    ${text(cx + 108, cy + 28, 'MEM', 22, line, 'end')}
    <text x="${cx}" y="${cy - 24}" font-size="84" font-weight="700" fill="${bright}" text-anchor="middle" filter="url(#g)">${cpu.overall}<tspan font-size="30">%</tspan></text>
    <text x="${cx}" y="${cy + 86}" font-size="84" font-weight="700" fill="${bright}" text-anchor="middle" filter="url(#g)">${memory.pct}<tspan font-size="30">%</tspan></text>
  </svg>`;

  return page(svg, 'body{background:#02040a}');
}

// Add new slides here. Calendar, traffic graph and Claude Code stats come next.
const SLIDES = [
  { name: 'work-map', render: workMapSlide },
  { name: 'hud', render: hudSlide },
  { name: 'system', render: systemSlide },
  { name: 'clock', render: clockSlide },
];

async function draw(slide, file) {
  const html = await slide.render();
  await state.slidePage.setContent(html);
  await state.slidePage.screenshot({ path: file });
}

async function send(file) {
  await run(TRCC, ['display', 'send-image', DEVICE, file], { timeout: 30000 });
}

async function main() {
  const preview = process.argv.includes('--preview');
  await fs.mkdir(OUT_DIR, { recursive: true });
  state.browser = await chromium.launch();
  state.slidePage = await state.browser.newPage({ viewport: { width: W, height: H } });

  const shutdown = async () => {
    await state.browser?.close().catch(() => {});
    process.exit(0);
  };
  process.on('SIGINT', shutdown);
  process.on('SIGTERM', shutdown);

  if (preview) {
    for (const slide of SLIDES) {
      const file = path.join(OUT_DIR, `${slide.name}.png`);
      await draw(slide, file);
      console.log('wrote', file);
    }
    await state.browser.close();
    return;
  }

  const frame = path.join(OUT_DIR, 'frame.png');
  let index = 0;
  let shownSince = Date.now();
  console.log(`Sending to ${DEVICE} every ${TICK_MS} ms, ${SLIDE_MS} ms per slide. Ctrl+C to stop.`);

  for (;;) {
    const slide = SLIDES[index % SLIDES.length];
    try {
      await draw(slide, frame);
      await send(frame);
    } catch (error) {
      console.error(`[${new Date().toISOString()}] ${slide.name}: ${error.message.split('\n')[0]}`);
    }
    await sleep(TICK_MS);
    if (Date.now() - shownSince >= SLIDE_MS) {
      index += 1;
      shownSince = Date.now();
    }
  }
}

main().catch((error) => {
  console.error(error);
  process.exit(1);
});
