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
const { spawn } = require('node:child_process');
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
  await page.route(
    (url) => url.origin === new URL(WORK_MAP_URL).origin && url.pathname === '/lcd',
    (route) => route.fulfill({ status: 200, contentType: 'text/html; charset=utf-8', body: html }),
  );
  const params = new URLSearchParams();
  if (PIN) params.set('pin', PIN);
  if (process.env.RAIN === '1') params.set('rain', '1'); // the falling-code background, off by default
  const query = params.toString() ? `?${params}` : '';
  await page.goto(`${WORK_MAP_URL}/lcd${query}`, { waitUntil: 'domcontentloaded', timeout: 10000 });
  return page;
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
    await page.waitForTimeout(Number(process.env.PREVIEW_WAIT_MS || 2000));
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
  let stopping = false;
  const shutdown = async () => {
    stopping = true;
    receiver.close();
    await browser.close().catch(() => {});
    apiProcess?.kill();
    process.exit(0);
  };
  process.on('SIGINT', shutdown);
  process.on('SIGTERM', shutdown);

  await ensureApi();
  await prepareScreen();
  log(`work map on ${DEVICE} at up to ${FPS} pictures a second. Ctrl+C to stop.`);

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
