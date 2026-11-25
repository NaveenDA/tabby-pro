#!/usr/bin/env node
/**
 * Shows the live Claude Code work map on the Trofeo Vision bar screen (1920x462).
 *
 * Loads lcd.html on the work map server's own address (so it can use the server's
 * stream and map.js), takes a picture about 12 times a second and sends it to the screen
 * through the local trcc API. The work map plugin and its server are not changed.
 *
 * Usage:
 *   node lcd.cjs              keep the screen up to date
 *   node lcd.cjs --preview    write one picture to the temp folder and exit
 *
 * Needs: the work map server running (type /lot in a Claude Code session), and for the
 * screen, trcc with its API (this script starts it on API_PORT if it is not running).
 *
 * Environment (all optional):
 *   TRCC_DEVICE   USB id of the screen         (default 0416:5408)
 *   TRCC_BIN      path to the trcc command     (default ~/.local/bin/trcc)
 *   API_PORT      port of the trcc API         (default 8765)
 *   WORK_MAP_URL  the work map server          (default http://127.0.0.1:47321)
 *   FPS           pictures per second to send  (default 12)
 */
const { chromium } = require('playwright');
const { spawn, execFile } = require('node:child_process');
const { promisify } = require('node:util');
const http = require('node:http');
const os = require('node:os');
const path = require('node:path');
const fs = require('node:fs/promises');

const W = 1920;
const H = 462;
const DEVICE = process.env.TRCC_DEVICE || '0416:5408';
const TRCC = process.env.TRCC_BIN || path.join(os.homedir(), '.local/bin/trcc');
const API_PORT = Number(process.env.API_PORT || 8765);
const BASE = `http://127.0.0.1:${API_PORT}/devices/${DEVICE}/display`;
const WORK_MAP_URL = (process.env.WORK_MAP_URL || 'http://127.0.0.1:47321').replace(/\/$/, '');
const FPS = Number(process.env.FPS || 12);
const PIN = process.env.PIN || ''; // show one session, by part of its name, instead of choosing
const STATUS_PORT = Number(process.env.STATUS_PORT || 47323); // where statusline.sh posts
const THEME = process.env.THEME || ''; // hud (default), terminal, blueprint, neon, paper, minimal
const THEME_TOUR = Number(process.env.THEME_TOUR || 0); // seconds per theme: cycle through all of them, to compare
// Whole different layouts (designs/*.html). "hud" is the main page, lcd.html.
const DESIGNS = ['hud', 'lanes', 'board', 'orbs', 'cluster', 'matrix'];
const DESIGN = process.env.DESIGN || 'hud';
const DESIGN_TOUR = Number(process.env.DESIGN_TOUR || 0); // seconds per design: cycle through all of them, to compare
const statusCache = new Map(); // the latest status line data per session, so a design can be given it straight after it loads
// The CPU and memory dial (the "circular" HUD): the screen fades to it now and then. Its artwork is a third party's
// theme, so it is not in this repo. Put dial.webm and dial-mask.png in ASSET_DIR (see the README); without them there is no dial.
const ASSET_DIR = path.join(os.homedir(), '.cache', 'bar-screen');
const run = promisify(execFile);

// Settings for this machine, kept out of git: config.local.json next to this file. Environment variables win over it.
// { "prOwner": "your-github-org", "views": "dial,flip,review", "viewEvery": 60, "viewFor": 10 }
let config = {};
try {
  config = JSON.parse(require('node:fs').readFileSync(path.join(__dirname, 'config.local.json'), 'utf8'));
} catch {
  // No config file: the defaults apply.
}
// The extra views fade in over the board now and then, one at a time, in this order.
const VIEWS = process.env.VIEWS ?? config.views ?? 'dial,flip,review';
const VIEW_EVERY = Number(process.env.VIEW_EVERY ?? process.env.DIAL_EVERY ?? config.viewEvery ?? 60); // seconds from one to the next; 0 turns them off
const VIEW_FOR = Number(process.env.VIEW_FOR ?? process.env.DIAL_FOR ?? config.viewFor ?? 10); // seconds each stays up
const PR_OWNER = process.env.PR_OWNER ?? config.prOwner ?? ''; // the GitHub organisation or user whose pull requests are counted
const SHOW = process.env.SHOW ?? (process.env.DIAL === 'show' ? 'dial' : ''); // keep one extra view up, to look at it
const OUT_DIR = path.join(os.tmpdir(), 'bar-screen');

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const log = (...args) => console.log(new Date().toISOString().slice(11, 19), ...args);

let apiProcess = null;

async function post(endpoint, body) {
  const response = await fetch(`${BASE}/${endpoint}`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: body ? JSON.stringify(body) : undefined,
  });
  if (!response.ok) throw new Error(`${endpoint}: HTTP ${response.status}`);
}

async function apiIsUp() {
  try {
    return (await fetch(`http://127.0.0.1:${API_PORT}/health`, { signal: AbortSignal.timeout(1500) })).ok;
  } catch {
    return false;
  }
}

async function ensureApi() {
  if (await apiIsUp()) return;
  log(`starting the trcc API on port ${API_PORT}`);
  apiProcess = spawn(TRCC, ['api', '--port', String(API_PORT)], { stdio: 'ignore' });
  for (let i = 0; i < 30; i += 1) {
    if (await apiIsUp()) return;
    await sleep(500);
  }
  throw new Error('the trcc API did not start');
}

/** Plain pictures only: no video, no theme artwork, no number overlay on top. */
async function prepareScreen() {
  await post('stop-video').catch(() => {});
  await post('mask-visible', { visible: false });
  await post('overlay', { enabled: false });
}

async function sendPicture(jpeg) {
  const form = new FormData();
  form.append('image', new Blob([jpeg], { type: 'image/jpeg' }), 'frame.jpg');
  const response = await fetch(`${BASE}/send-image`, { method: 'POST', body: form });
  await response.arrayBuffer();
  if (!response.ok) throw new Error(`send-image: HTTP ${response.status}`);
}

async function openPage(browser) {
  const html = await fs.readFile(path.join(__dirname, 'lcd.html'), 'utf8');
  const page = await browser.newPage({ viewport: { width: W, height: H }, colorScheme: 'dark' });
  // Serve lcd.html at the work map server's address so /stream and /map.js are same-origin.
  const origin = new URL(WORK_MAP_URL).origin;
  await page.route(
    (url) => url.origin === origin && url.pathname === '/lcd',
    (route) => route.fulfill({ status: 200, contentType: 'text/html; charset=utf-8', body: html }),
  );
  // The other designs live in designs/ and are served the same way, under /bar/.
  await page.route(
    (url) => url.origin === origin && url.pathname.startsWith('/bar/'),
    async (route) => {
      const name = path.basename(new URL(route.request().url()).pathname);
      try {
        const body = await fs.readFile(path.join(__dirname, 'designs', name));
        const type = name.endsWith('.js') ? 'text/javascript' : 'text/html; charset=utf-8';
        await route.fulfill({ status: 200, contentType: type, body });
      } catch {
        await route.fulfill({ status: 404, body: 'not found' });
      }
    },
  );
  // The dial artwork, from ASSET_DIR.
  await page.route(
    (url) => url.origin === origin && url.pathname.startsWith('/asset/'),
    async (route) => {
      const name = path.basename(new URL(route.request().url()).pathname);
      try {
        const body = await fs.readFile(path.join(ASSET_DIR, name));
        await route.fulfill({ status: 200, contentType: name.endsWith('.webm') ? 'video/webm' : 'image/png', body });
      } catch {
        await route.fulfill({ status: 404, body: 'not found' });
      }
    },
  );
  await gotoDesign(page, DESIGN, DESIGN_TOUR > 0);
  return page;
}

// ---- CPU and memory of this Mac, for the dial ---------------------------------------------------
let lastCpu = null;
async function readSensors() {
  let idle = 0;
  let total = 0;
  for (const core of os.cpus()) {
    idle += core.times.idle;
    total += Object.values(core.times).reduce((sum, value) => sum + value, 0);
  }
  let cpu = null;
  if (lastCpu) cpu = total > lastCpu.total ? Math.round(100 * (1 - (idle - lastCpu.idle) / (total - lastCpu.total))) : 0;
  lastCpu = { idle, total };
  // Memory used, close to Activity Monitor: active + wired + compressed pages.
  const [{ stdout: vm }, { stdout: size }] = await Promise.all([run('vm_stat'), run('sysctl', ['-n', 'hw.memsize'])]);
  const pageSize = Number(/page size of (\d+) bytes/.exec(vm)?.[1] ?? 16384);
  const pages = (label) => Number(new RegExp(`${label}:\\s+(\\d+)`).exec(vm)?.[1] ?? 0);
  const used = (pages('Pages active') + pages('Pages wired down') + pages('Pages occupied by compressor')) * pageSize;
  return { cpu, mem: Math.round((100 * used) / Number(size)) };
}

// ---- pull requests, for the review queue --------------------------------------------------------
// Counts only, never titles. Needs the GitHub CLI (gh) logged in, and a prOwner in config.local.json (or PR_OWNER).
async function readPulls() {
  const count = async (flag) => {
    const { stdout } = await run('gh', ['search', 'prs', '--owner', PR_OWNER, flag, '--state=open', '--json', 'isDraft,repository', '--limit', '200'], { timeout: 30000 });
    const list = JSON.parse(stdout);
    // The same list, counted per repository, biggest first. Drafts are counted apart.
    const byRepo = new Map();
    for (const pr of list) {
      const name = pr.repository?.name ?? 'unknown';
      const entry = byRepo.get(name) ?? { name, n: 0, drafts: 0 };
      entry.n += 1;
      if (pr.isDraft) entry.drafts += 1;
      byRepo.set(name, entry);
    }
    return { total: list.length, drafts: list.filter((pr) => pr.isDraft).length, repos: [...byRepo.values()].sort((a, b) => b.n - a.n) };
  };
  const [mine, review] = await Promise.all([count('--author=@me'), count('--review-requested=@me')]);
  return { open: mine.total, drafts: mine.drafts, review: review.total, openRepos: mine.repos, reviewRepos: review.repos, at: Date.now() };
}

/** Ask GitHub every three minutes, and hand the page the counts. Without a prOwner the review view is simply not shown. */
function startPulls(page) {
  if (!PR_OWNER) return null;
  const push = async () => {
    try {
      const pulls = await readPulls();
      await page.evaluate((p) => window.setPulls?.(p), pulls);
    } catch (error) {
      log('pull requests:', error.message.split('\n')[0]);
    }
  };
  push();
  return setInterval(push, 180000);
}

/** Send the page fresh numbers every two seconds. */
function startSensors(page) {
  const push = async () => {
    try {
      const sensors = await readSensors();
      if (sensors.cpu !== null) await page.evaluate((s) => window.setSensors?.(s), sensors);
    } catch {
      // A sample that fails is skipped; the next one comes in two seconds.
    }
  };
  push();
  return setInterval(push, 2000);
}

function lcdQuery() {
  const params = new URLSearchParams();
  if (PIN) params.set('pin', PIN);
  if (process.env.RAIN === '1') params.set('rain', '1'); // the falling-code background, off by default
  if (THEME) params.set('theme', THEME);
  params.set('viewEvery', String(VIEW_EVERY));
  params.set('viewFor', String(VIEW_FOR));
  params.set('views', VIEWS);
  if (SHOW) params.set('show', SHOW);
  return params.toString() ? `?${params}` : '';
}

/** Show one design. With a tour on, its name is written in the top-left corner so you can pick it by name. */
async function gotoDesign(page, name, tour) {
  const url = name === 'hud' ? `${WORK_MAP_URL}/lcd${lcdQuery()}` : `${WORK_MAP_URL}/bar/${name}.html`;
  await page.goto(url, { waitUntil: 'domcontentloaded', timeout: 10000 });
  for (const s of statusCache.values()) await page.evaluate((x) => window.setStatus?.(x), s).catch(() => {});
  if (tour) {
    await page.evaluate((n) => {
      const tag = document.createElement('div');
      tag.textContent = `design: ${n}`;
      tag.style.cssText = 'position:fixed;left:10px;top:2px;z-index:99;font:12px ui-monospace,Menlo,monospace;letter-spacing:3px;text-transform:uppercase;color:#7488ad';
      document.body.append(tag);
    }, name).catch(() => {});
  }
}

/** The few fields of Claude Code's status line data that the screen uses. */
function pickStatus(json) {
  const limits = json.rate_limits;
  const cache = json.prompt_cache;
  return {
    session_id: json.session_id,
    model: json.model?.display_name,
    cost: json.cost?.total_cost_usd,
    durationMs: json.cost?.total_duration_ms,
    added: json.cost?.total_lines_added,
    removed: json.cost?.total_lines_removed,
    ctx: json.context_window?.used_percentage,
    effort: json.effort?.level,
    branch: json.worktree?.branch,
    pr: json.pr ? { number: json.pr.number, state: json.pr.review_state } : null,
    cache: cache ? { warm: cache.warm, expiresAt: cache.expires_at, ttl: cache.ttl } : null,
    limits: limits
      ? {
          five: limits.five_hour ? { pct: limits.five_hour.used_percentage, resetsAt: limits.five_hour.resets_at } : null,
          seven: limits.seven_day ? { pct: limits.seven_day.used_percentage, resetsAt: limits.seven_day.resets_at } : null,
        }
      : null,
  };
}

/** Receives what statusline.sh posts (this Mac only) and hands it to the page. */
function startStatusReceiver(page) {
  const server = http.createServer((req, res) => {
    if (req.method !== 'POST' || req.url !== '/status') {
      res.writeHead(404).end();
      return;
    }
    let body = '';
    req.on('data', (chunk) => {
      body += chunk;
      if (body.length > 400_000) req.destroy();
    });
    req.on('end', async () => {
      try {
        const picked = pickStatus(JSON.parse(body));
        if (picked.session_id) statusCache.set(picked.session_id, picked);
        if (picked.session_id) await page.evaluate((s) => window.setStatus?.(s), picked).catch(() => {});
        res.writeHead(204).end();
      } catch {
        res.writeHead(400).end();
      }
    });
  });
  server.on('error', (error) => log('status receiver:', error.message));
  server.listen(STATUS_PORT, '127.0.0.1');
  return server;
}

async function main() {
  const preview = process.argv.includes('--preview');
  await fs.mkdir(OUT_DIR, { recursive: true });
  const browser = await chromium.launch();
  const page = await openPage(browser);
  page.on('pageerror', (error) => log('page error:', error.message));

  if (preview) {
    const previewSensors = startSensors(page);
    const previewPulls = startPulls(page);
    await page.waitForTimeout(Number(process.env.PREVIEW_WAIT_MS || 2000));
    clearInterval(previewSensors);
    if (previewPulls) clearInterval(previewPulls);
    // A few pictures a moment apart, to see that things move.
    for (let i = 0; i < 3; i += 1) {
      const file = path.join(OUT_DIR, `lcd-${i}.png`);
      await page.screenshot({ path: file });
      console.log('wrote', file);
      await page.waitForTimeout(700);
    }
    await browser.close();
    return;
  }

  const receiver = startStatusReceiver(page);
  const sensorTimer = startSensors(page);
  const pullsTimer = startPulls(page);
  let stopping = false;
  const shutdown = async () => {
    stopping = true;
    receiver.close();
    clearInterval(sensorTimer);
    if (pullsTimer) clearInterval(pullsTimer);
    await browser.close().catch(() => {});
    apiProcess?.kill();
    process.exit(0);
  };
  process.on('SIGINT', shutdown);
  process.on('SIGTERM', shutdown);

  await ensureApi();
  await prepareScreen();
  log(`work map on ${DEVICE} at up to ${FPS} pictures a second. Ctrl+C to stop.`);

  if (DESIGN_TOUR > 0) {
    // Show each whole design in turn on the screen, and say which one it is.
    let n = Math.max(0, DESIGNS.indexOf(DESIGN));
    log(`design: ${DESIGNS[n % DESIGNS.length]}`);
    n += 1;
    setInterval(async () => {
      const name = DESIGNS[n % DESIGNS.length];
      n += 1;
      await gotoDesign(page, name, true).catch((error) => log('design:', error.message.split('\n')[0]));
      log(`design: ${name}`);
    }, DESIGN_TOUR * 1000);
  }

  if (THEME_TOUR > 0) {
    // Show each theme in turn on the screen, and say which one it is.
    const names = await page.evaluate(() => window.themeNames);
    let n = Math.max(0, names.indexOf(THEME));
    const show = async () => {
      const name = names[n % names.length];
      await page.evaluate((x) => { window.tourOn = true; window.setTheme(x); }, name).catch(() => {});
      log(`theme: ${name}`);
      n += 1;
    };
    await show();
    setInterval(show, THEME_TOUR * 1000);
  }

  const frameMs = 1000 / FPS;
  let sent = 0;
  let windowStart = Date.now();
  while (!stopping) {
    const started = Date.now();
    try {
      await sendPicture(await page.screenshot({ type: 'jpeg', quality: 85 }));
      sent += 1;
    } catch (error) {
      log(error.message.split('\n')[0]);
      await sleep(2000);
    }
    if (Date.now() - windowStart >= 30000) {
      log(`${(sent / ((Date.now() - windowStart) / 1000)).toFixed(1)} pictures a second`);
      sent = 0;
      windowStart = Date.now();
    }
    const spare = frameMs - (Date.now() - started);
    if (spare > 0) await sleep(spare);
  }
}

main().catch((error) => {
  console.error(error);
  process.exit(1);
});
