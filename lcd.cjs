#!/usr/bin/env node
/**
 * Tabby Pro: shows the live Claude Code work map on the Trofeo Vision bar screen (1920x462).
 *
 * Loads lcd.html on the work map server's own address (so it can use the server's
 * stream and map.js), takes a picture about 12 times a second and sends it to the screen
 * through the local trcc API. The work map plugin and its server are not changed.
 *
 * Usage:
 *   node lcd.cjs              keep the screen up to date
 *   node lcd.cjs --preview    write one picture to the temp folder and exit
 *   node lcd.cjs --no-screen  no bar screen: only feed the phone page (phone/), with no browser and no trcc
 *
 * Needs: the work map server (workmap/server.cjs, started here when it is down; fed by the work-map.sh hook), and for the
 * screen, trcc with its API (this script starts it on API_PORT if it is not running).
 *
 * Environment (all optional):
 *   TRCC_DEVICE   USB id of the screen         (default 0416:5408)
 *   TRCC_BIN      path to the trcc command     (default ~/.local/bin/trcc)
 *   API_PORT      port of the trcc API         (default 8765)
 *   WORK_MAP_URL  the work map server          (default http://127.0.0.1:47321)
 *   FPS           pictures per second to send  (default 6)
 *   JPEG_QUALITY  picture quality, 1 to 100    (default 70)
 */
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
// The screen's firmware hung after 13 to 95 minutes at 12 pictures a second of quality 85 (about 1 MB/s), so the default is gentler.
const FPS = Number(process.env.FPS || 6);
const JPEG_QUALITY = Number(process.env.JPEG_QUALITY || 70);
const PIN = process.env.PIN || ''; // show one session, by part of its name, instead of choosing
const STATUS_PORT = Number(process.env.STATUS_PORT || 47323); // where statusline.sh posts
const THEME = process.env.THEME || ''; // hud (default), terminal, blueprint, neon, paper, minimal
const THEME_TOUR = Number(process.env.THEME_TOUR || 0); // seconds per theme: cycle through all of them, to compare
// Whole different layouts (designs/*.html). "hud" is the main page, lcd.html.
const DESIGNS = ['hud', 'lanes', 'board', 'orbs', 'cluster', 'matrix'];
const DESIGN = process.env.DESIGN || 'hud';
const DESIGN_TOUR = Number(process.env.DESIGN_TOUR || 0); // seconds per design: cycle through all of them, to compare
const statusCache = new Map(); // the latest status line data per session, so a design can be given it straight after it loads
const lastPost = new Map(); // when each session last posted its status line (an open session keeps posting; a closed one stops)
// One function per outside source (GitHub, Notion, calendar, weather). "Refresh now" and a page reload call them all.
const refreshers = [];
async function refreshAll() {
  await Promise.allSettled(refreshers.map((fn) => fn()));
}

/**
 * Everything the page is told (window.setStatus, setPulls, setSprint, ...) goes through here, so it reaches every screen: the
 * bar screen's page when there is one, and every phone page (phone/server.cjs). The latest value of each is kept, so a page
 * that loads late, or reloads, is given the whole picture at once.
 */
class Feed {
  constructor() {
    this.page = null; // the bar screen's page, or null with --no-screen
    this.last = new Map(); // what a new page needs: name (setStatus per session) -> [function name, data]
    this.listeners = new Set(); // phone pages: fn(name, data)
  }

  async push(name, data) {
    if (name === 'endSession') this.last.delete(`setStatus:${data}`);
    else this.last.set(name === 'setStatus' ? `setStatus:${data?.session_id}` : name, [name, data]);
    for (const listener of this.listeners) listener(name, data);
    if (this.page) await this.page.evaluate(([n, d]) => window[n]?.(d), [name, data]).catch(() => {});
  }

  /** Hand a page that has just loaded everything it has missed. */
  async replayTo(page) {
    for (const [name, data] of this.last.values()) await page.evaluate(([n, d]) => window[n]?.(d), [name, data]).catch(() => {});
  }

  snapshot() {
    return [...this.last.values()];
  }
}
const feed = new Feed();
// The CPU and memory dial (the "circular" HUD): the screen fades to it now and then. Its artwork is a third party's
// theme, so it is not in this repo. Put dial.webm and dial-mask.png in ASSET_DIR (see the README); without them there is no dial.
const ASSET_DIR = path.join(os.homedir(), '.cache', 'tabby-pro');
const run = promisify(execFile);
// Started from the menu bar app, the feed gets the short PATH a Mac app has, without Homebrew, so `gh` was not found.
for (const dir of ['/opt/homebrew/bin', '/usr/local/bin']) {
  if (!(process.env.PATH ?? '').split(':').includes(dir)) process.env.PATH = `${process.env.PATH ?? ''}:${dir}`;
}

// Settings for this machine, kept out of git: config.local.json next to this file. Environment variables win over it.
// { "prOwner": "your-github-org", "views": "dial,flip,review", "viewEvery": 60, "viewFor": 10 }
let config = {};
try {
  config = JSON.parse(require('node:fs').readFileSync(path.join(__dirname, 'config.local.json'), 'utf8'));
} catch {
  // No config file: the defaults apply.
}
// The extra views fade in over the board now and then, one at a time, in this order.
const VIEWS = process.env.VIEWS ?? config.views ?? 'dial,flip,calendar,review,sprint';
const VIEW_EVERY = Number(process.env.VIEW_EVERY ?? process.env.DIAL_EVERY ?? config.viewEvery ?? 60); // seconds from one to the next; 0 turns them off
const VIEW_FOR = Number(process.env.VIEW_FOR ?? process.env.DIAL_FOR ?? config.viewFor ?? 10); // seconds each stays up
const PR_OWNER = process.env.PR_OWNER ?? config.prOwner ?? ''; // the GitHub organisation or user whose pull requests are counted
const SHOW = process.env.SHOW ?? (process.env.DIAL === 'show' ? 'dial' : ''); // keep one extra view up, to look at it
// How often the outside numbers are fetched. A little out of date is fine, so the default is gentle.
const PULLS_EVERY = Number(process.env.PULLS_EVERY ?? config.pullsEvery ?? 10) * 60000; // GitHub pull request counts, in minutes
// The Notion sprint board. The token is a read-only Notion integration shared with the board. It is read from NOTION_TOKEN or from
// ~/.config/tabby-pro/notion-token and is never put in this repo. The two ids are the data sources of the board's Sprints and Tasks databases.
const NOTION = {
  base: process.env.NOTION_API_BASE ?? 'https://api.notion.com/v1',
  sprintsId: process.env.NOTION_SPRINTS_ID ?? config.notion?.sprintsId ?? '',
  tasksId: process.env.NOTION_TASKS_ID ?? config.notion?.tasksId ?? '',
  userId: config.notion?.userId ?? '', // your Notion user id, to count the tasks assigned to you (optional)
  every: Number(process.env.NOTION_EVERY ?? config.notion?.every ?? 10) * 60000,
};
// Today's work calendar. Anything can write this file; the screen only reads it. See the README for its shape.
// On a screen other people can see, set "calendar": { "showTitles": false } in config.local.json to show "Meeting" instead of the title.
const CALENDAR_FILE = process.env.CALENDAR_FILE ?? path.join(os.homedir(), '.cache', 'tabby-pro', 'calendar.json');
const CALENDAR_TITLES = config.calendar?.showTitles !== false;
const OUT_DIR = path.join(os.tmpdir(), 'tabby-pro');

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

/**
 * The page and its map script come from the work map server (port 47321, workmap/server.cjs, fed by the work-map.sh hook). If it
 * is not running, start it here, so the screen never loads an empty page. It is left running on its own: the hooks post to it.
 * The script's place can be set with workMapServer in config.local.json or WORK_MAP_SERVER.
 */
async function ensureWorkMap() {
  const up = async () => {
    try {
      return (await fetch(`${WORK_MAP_URL}/map.js`, { signal: AbortSignal.timeout(1500) })).ok;
    } catch {
      return false;
    }
  };
  if (await up()) return;
  const script = process.env.WORK_MAP_SERVER ?? config.workMapServer ?? path.join(__dirname, 'workmap', 'server.cjs');
  log(`starting the work map server: ${script}`);
  const logFile = require('node:fs').openSync(path.join(os.homedir(), 'Library', 'Logs', 'tabby-pro-map.log'), 'a');
  spawn(process.execPath, [script], { detached: true, stdio: ['ignore', logFile, logFile] }).unref();
  for (let i = 0; i < 20; i += 1) {
    if (await up()) return;
    await sleep(500);
  }
  log('the work map server did not start; the screen will stay empty until it does');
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

/** Stop the trcc driver and its daemon and start them again: a fresh hold on the USB device, which a replugged cable needs. */
async function restartDriver() {
  // SIGKILL, not a polite quit: a trcc told to quit while it retries a hung screen can crash in libusb as it shuts down (seen
  // 2026-11-27), and macOS then shows a "Python quit unexpectedly" box. Killed outright, it has no shutdown to trip over, and
  // macOS frees the USB device all the same.
  await run('/usr/bin/pkill', ['-9', '-f', 'trcc api']).catch(() => {});
  await run('/usr/bin/pkill', ['-9', '-f', 'trcc daemon']).catch(() => {});
  await sleep(3000);
  apiProcess = null;
  await ensureApi();
  await prepareScreen().catch(() => {});
}

/** A macOS notification, so a stuck screen is noticed even when nobody is looking at the log. */
async function notify(message) {
  await run('/usr/bin/osascript', ['-e', `display notification ${JSON.stringify(message)} with title "Tabby Pro"`]).catch(() => {});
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
  // The running cat frames, from assets/runner/.
  await page.route(
    (url) => url.origin === origin && url.pathname.startsWith('/runner/'),
    async (route) => {
      const name = path.basename(new URL(route.request().url()).pathname);
      try {
        const body = await fs.readFile(path.join(__dirname, 'assets', 'runner', name));
        await route.fulfill({ status: 200, contentType: 'image/png', body });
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
  const [mine, review, each] = await Promise.all([count('--author=@me'), count('--review-requested=@me'), readMyPulls().catch(() => null)]);
  return {
    open: mine.total, drafts: mine.drafts, review: review.total, openRepos: mine.repos, reviewRepos: review.repos,
    mine: each, repos: config.prRepos ?? null, at: Date.now(),
  };
}

// Each of your open pull requests, for the ring on the review view: its repository, the day it was opened, its stage and whether its
// checks fail. Still no titles. One GraphQL search, because the plain search cannot give review decisions or check results.
const MY_PULLS_QUERY = 'query($q:String!){search(query:$q,type:ISSUE,first:100){nodes{... on PullRequest{repository{name} createdAt isDraft reviewDecision commits(last:1){nodes{commit{statusCheckRollup{state}}}}}}}}';
async function readMyPulls() {
  const { stdout } = await run('gh', ['api', 'graphql', '-f', `q=is:pr is:open author:@me org:${PR_OWNER}`, '-f', `query=${MY_PULLS_QUERY}`], { timeout: 30000 });
  const nodes = JSON.parse(stdout).data?.search?.nodes ?? [];
  return nodes.filter((pr) => pr.repository).map((pr) => {
    const checks = pr.commits?.nodes?.[0]?.commit?.statusCheckRollup?.state;
    return {
      repo: pr.repository.name,
      opened: pr.createdAt,
      // Draft first; then what the reviewers decided. No decision yet counts as waiting for review.
      stage: pr.isDraft ? 'draft' : pr.reviewDecision === 'CHANGES_REQUESTED' ? 'changes' : pr.reviewDecision === 'APPROVED' ? 'ready' : 'review',
      failing: checks === 'FAILURE' || checks === 'ERROR',
    };
  });
}

/** Ask GitHub every PULLS_EVERY (10 minutes by default), and hand the page the counts. Without a prOwner the review view is simply not shown. */
function startPulls(feed) {
  if (!PR_OWNER) return null;
  const push = async () => {
    try {
      const pulls = await readPulls();
      await feed.push('setPulls', pulls);
      // The GitHub cache: the latest counts and when they were fetched. Anything else on this Mac can read it.
      await fs.writeFile(path.join(ASSET_DIR, 'github.json'), JSON.stringify({ fetchedAt: Date.now(), ...pulls }, null, 2)).catch(() => {});
    } catch (error) {
      log('pull requests:', error.message.split('\n')[0]);
    }
  };
  push();
  refreshers.push(push);
  return setInterval(push, PULLS_EVERY);
}

// ---- the current Notion sprint -------------------------------------------------------------------
function notionToken() {
  if (process.env.NOTION_TOKEN) return process.env.NOTION_TOKEN.trim();
  try {
    return require('node:fs').readFileSync(path.join(os.homedir(), '.config', 'tabby-pro', 'notion-token'), 'utf8').trim();
  } catch {
    return '';
  }
}

async function notionQuery(token, dataSourceId, body) {
  const response = await fetch(`${NOTION.base}/data_sources/${dataSourceId}/query`, {
    method: 'POST',
    headers: { Authorization: `Bearer ${token}`, 'Notion-Version': '2025-09-03', 'content-type': 'application/json' },
    body: JSON.stringify(body),
    signal: AbortSignal.timeout(20000),
  });
  if (!response.ok) throw new Error(`Notion answered ${response.status}`);
  return response.json();
}

const STATUS_ORDER = ['Not Started', "Today's Top 3 Priority", 'In Progress', 'In Review', 'Done'];

/** The sprint whose "Sprint status" is Current (Notion moves that on every week), and its tasks counted per status. */
async function readSprint(token) {
  const found = await notionQuery(token, NOTION.sprintsId, { filter: { property: 'Sprint status', status: { equals: 'Current' } }, page_size: 1 });
  const page = found.results?.[0];
  if (!page) return { none: true, at: Date.now() };
  const props = page.properties ?? {};
  const sprint = {
    name: (props['Sprint name']?.title ?? []).map((t) => t.plain_text).join('') || 'Sprint',
    start: props.Dates?.date?.start ?? null,
    end: props.Dates?.date?.end ?? props.Dates?.date?.start ?? null,
  };
  const tasks = [];
  let cursor;
  for (let i = 0; i < 5; i += 1) {
    const body = { filter: { property: 'Sprint', relation: { contains: page.id } }, page_size: 100, ...(cursor ? { start_cursor: cursor } : {}) };
    const batch = await notionQuery(token, NOTION.tasksId, body);
    tasks.push(...(batch.results ?? []));
    if (!batch.has_more) break;
    cursor = batch.next_cursor;
  }
  const counts = new Map(STATUS_ORDER.map((name) => [name, 0]));
  let total = 0;
  let done = 0;
  let urgentOpen = 0;
  let bugsOpen = 0;
  const points = { done: 0, total: 0 };
  const mine = { n: 0, done: 0, tasks: [] };
  for (const task of tasks) {
    const p = task.properties ?? {};
    const status = p.Status?.status?.name ?? 'Not Started';
    if (status === 'Archived') continue;
    total += 1;
    const isDone = status === 'Done';
    if (isDone) done += 1;
    counts.set(status, (counts.get(status) ?? 0) + 1);
    const estimate = Number(p.Estimates?.select?.name);
    if (Number.isFinite(estimate)) {
      points.total += estimate;
      if (isDone) points.done += estimate;
    }
    if (!isDone && p.Priority?.select?.name === 'Urgent') urgentOpen += 1;
    if (!isDone && (p.Type?.select?.name ?? '').includes('Bug')) bugsOpen += 1;
    if (NOTION.userId && (p.Assignee?.people ?? []).some((person) => person.id === NOTION.userId)) {
      mine.n += 1;
      if (isDone) mine.done += 1;
      // Your own tasks, for the sprint view. Names and due dates only; nothing else leaves Notion.
      mine.tasks.push({
        name: (p['Task name']?.title ?? []).map((t) => t.plain_text).join('') || 'Untitled',
        status,
        priority: p.Priority?.select?.name ?? null,
        est: Number.isFinite(estimate) ? estimate : null,
        due: p.Due?.date?.start ?? null,
        type: p.Type?.select?.name ?? null,
        created: task.created_time ?? null,
      });
    }
  }
  return {
    sprint,
    byStatus: [...counts].map(([name, n]) => ({ name, n })),
    total, done, urgentOpen, bugsOpen, points,
    mine: NOTION.userId ? mine : null,
    at: Date.now(),
  };
}

/**
 * Keep a line of history each time your closed count, total or sprint changes (~/.cache/tabby-pro/sprint-history.jsonl).
 * Notion keeps no status history, so this is where "closed per day" comes from: a graph can be drawn from it later.
 */
async function recordSprint(data) {
  try {
    if (!data?.sprint || !data.mine) return;
    const entry = { at: data.at ?? Date.now(), sprint: data.sprint.name, mineDone: data.mine.done, mineTotal: data.mine.n, done: data.done, total: data.total };
    const file = path.join(ASSET_DIR, 'sprint-history.jsonl');
    let last = null;
    try {
      const lines = (await fs.readFile(file, 'utf8')).trim().split('\n');
      last = JSON.parse(lines[lines.length - 1]);
    } catch {
      // No history yet.
    }
    const same = last && last.sprint === entry.sprint && last.mineDone === entry.mineDone && last.mineTotal === entry.mineTotal && last.done === entry.done && last.total === entry.total;
    if (!same) await fs.appendFile(file, `${JSON.stringify(entry)}\n`);
  } catch {
    // History is a bonus; never let it stop the screen.
  }
}

/** Ask Notion every ten minutes. With no token, or no ids, the sprint view is simply not shown. */
function startSprint(feed) {
  const token = notionToken();
  if (!token || !NOTION.sprintsId || !NOTION.tasksId) {
    // No Notion token: show whatever is in SPRINT_FILE (~/.cache/tabby-pro/sprint.json), if anything is. Anything can write that
    // file, in the shape readSprint returns. It is shown as it is and not refreshed, so it goes stale; the page says how old it is.
    const file = process.env.SPRINT_FILE ?? path.join(os.homedir(), '.cache', 'tabby-pro', 'sprint.json');
    const pushFile = async () => {
      try {
        const data = JSON.parse(await fs.readFile(file, 'utf8'));
        await feed.push('setSprint', data);
        await recordSprint(data);
      } catch {
        // No file, or not valid JSON: there is no sprint view.
      }
    };
    pushFile();
    refreshers.push(pushFile);
    return setInterval(pushFile, 60000);
  }
  let lastError = '';
  const push = async () => {
    try {
      const data = await readSprint(token);
      await feed.push('setSprint', data);
      await recordSprint(data);
      lastError = '';
    } catch (error) {
      if (error.message !== lastError) log('sprint:', error.message);
      lastError = error.message;
    }
  };
  push();
  refreshers.push(push);
  return setInterval(push, NOTION.every);
}

/**
 * Fetch the weather for config.weather { lat, lon, name } from Open-Meteo (free, no key) every 20 minutes and hand it to the page.
 * Only the coordinates leave this machine. Without config.weather there is no weather tile.
 */
function startWeather(feed) {
  const fixed = config.weather;
  const hasFixed = fixed && typeof fixed.lat === 'number' && typeof fixed.lon === 'number';
  if (!hasFixed && config.weather?.auto !== true) return null;
  // config.weather.auto: find this Mac's city from its network address on every pull, so the tile follows you. The configured
  // lat/lon is the fallback when the lookup fails. Weather.app has no API, so this is the closest to "where I am now".
  const where = async () => {
    if (fixed?.auto === true) {
      try {
        const found = await (await fetch('https://ipwho.is/?fields=success,city,latitude,longitude', { signal: AbortSignal.timeout(8000) })).json();
        if (found.success && typeof found.latitude === 'number') return { lat: found.latitude, lon: found.longitude, name: found.city };
      } catch {
        // Fall through to the configured place.
      }
    }
    return hasFixed ? fixed : null;
  };
  const push = async () => {
    try {
      const place = await where();
      if (!place) return;
      const url =
        `https://api.open-meteo.com/v1/forecast?latitude=${place.lat}&longitude=${place.lon}` +
        '&current=temperature_2m,weather_code&daily=temperature_2m_max,temperature_2m_min,precipitation_probability_max&timezone=auto&forecast_days=1';
      const response = await fetch(url, { signal: AbortSignal.timeout(10000) });
      const data = await response.json();
      const weather = {
        at: Date.now(),
        name: String(place.name ?? '').toUpperCase(),
        temp: data.current.temperature_2m,
        code: data.current.weather_code,
        high: data.daily.temperature_2m_max[0],
        low: data.daily.temperature_2m_min[0],
        rain: data.daily.precipitation_probability_max?.[0] ?? 0,
      };
      await feed.push('setWeather', weather);
    } catch {
      // Offline or the service is down: the tile keeps its last reading for up to three hours, then goes.
    }
  };
  push();
  refreshers.push(push);
  return setInterval(push, 20 * 60000);
}

/** Hand the page today's calendar from CALENDAR_FILE every minute. No file means no calendar view. */
function startCalendar(feed) {
  // With config.calendar.apple (a list of calendar names, see `swift calendar.swift --list`) the Mac's own Calendar is read
  // every 5 minutes into CALENDAR_FILE. It is local, so it costs nothing and has no rate limit.
  // A CALENDAR_FILE set by hand (to try the view with made-up days) is never overwritten.
  const apple = process.env.CALENDAR_FILE ? null : config.calendar?.apple;
  const binary = path.join(os.homedir(), '.cache', 'tabby-pro', 'calendar-bin');
  let ready = false;
  const refresh = async () => {
    if (!Array.isArray(apple) || apple.length === 0) return;
    try {
      if (!ready) {
        await run('swiftc', ['-O', path.join(__dirname, 'calendar.swift'), '-o', binary], { timeout: 120000 });
        ready = true;
      }
      const { stdout } = await run(binary, apple, { timeout: 30000 });
      JSON.parse(stdout);
      await fs.writeFile(CALENDAR_FILE, stdout);
    } catch (error) {
      log('calendar refresh failed:', String(error.message ?? error).split('\n')[0]);
    }
  };
  const push = async () => {
    try {
      const data = JSON.parse(await fs.readFile(CALENDAR_FILE, 'utf8'));
      if (!CALENDAR_TITLES) data.events = (data.events ?? []).map((event) => ({ ...event, title: 'Meeting' }));
      await feed.push('setCalendar', data);
    } catch {
      // No file yet, or not valid JSON: there is no calendar view until there is.
    }
  };
  let tick = 0;
  const step = async () => {
    if (tick % 5 === 0) await refresh();
    tick += 1;
    await push();
  };
  step();
  refreshers.push(async () => {
    await refresh();
    await push();
  });
  return setInterval(step, 60000);
}

/** Tell the page every two seconds whether the Mac's screen is locked, so it can show the flip clock. Mac only. */
function startLockWatch(feed) {
  const binary = path.join(os.homedir(), '.cache', 'tabby-pro', 'locked-bin');
  let ready = false;
  let last = null;
  const check = async () => {
    try {
      if (!ready) {
        await run('swiftc', ['-O', path.join(__dirname, 'locked.swift'), '-o', binary], { timeout: 120000 });
        ready = true;
      }
      const { stdout } = await run(binary, [], { timeout: 5000 });
      const locked = stdout.trim() === '1';
      if (locked !== last) {
        last = locked;
        await feed.push('setLocked', locked);
      }
    } catch {
      // Not a Mac, or the check failed: the screen behaves as if unlocked.
    }
  };
  check();
  return setInterval(check, 2000);
}

/**
 * What to show on the screen, chosen in the Tabby Pro menu and kept in ~/.config/tabby-pro/show.json. Read every 3 seconds and
 * handed to the page when it changes. No file means everything is shown.
 */
function startShow(feed) {
  const file = process.env.SHOW_FILE ?? path.join(os.homedir(), '.config', 'tabby-pro', 'show.json');
  let last = null;
  const push = async () => {
    let text = '';
    try {
      text = await fs.readFile(file, 'utf8');
    } catch {
      // No file: everything is shown.
    }
    if (text === last) return;
    last = text;
    let data = {};
    try {
      data = text ? JSON.parse(text) : {};
    } catch {
      return; // half written: try again in 3 seconds
    }
    await feed.push('setShow', data);
  };
  push();
  return setInterval(push, 3000);
}

/** Send the page fresh numbers every two seconds. */
function startSensors(feed) {
  const push = async () => {
    try {
      const sensors = await readSensors();
      if (sensors.cpu !== null) await feed.push('setSensors', sensors);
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
  await feed.replayTo(page);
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
function startStatusReceiver(feed) {
  const server = http.createServer((req, res) => {
    // GET /sessions: which sessions have posted status lately, and how many seconds ago (to see what is really open).
    // GET /phones: whether the phone page is on and how many phones have it open (for the menu bar app).
    if (req.method === 'GET' && req.url === '/phones') {
      res.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify({ on: !!feed.phoneCount, phones: feed.phoneCount?.() ?? 0 }));
      return;
    }
    if (req.method === 'GET' && req.url === '/sessions') {
      const rows = [...lastPost].map(([id, at]) => ({ id, ageSec: Math.round((Date.now() - at) / 1000) }));
      res.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify(rows));
      return;
    }
    // POST /refresh: pull GitHub, Notion, calendar and weather now ("Refresh now" in the menu, `tabby-pro refresh`).
    if (req.method === 'POST' && req.url === '/refresh') {
      refreshAll().then(() => res.writeHead(204).end(), () => res.writeHead(500).end());
      return;
    }
    // POST /ended with { "session_id": "..." }: a Claude Code session has closed, so it leaves the board at once (hooks/session-end.sh).
    if (req.method === 'POST' && req.url === '/ended') {
      let ended = '';
      req.on('data', (chunk) => {
        ended += chunk;
        if (ended.length > 10_000) req.destroy();
      });
      req.on('end', async () => {
        try {
          const id = JSON.parse(ended).session_id;
          if (id) {
            statusCache.delete(id);
            lastPost.delete(id);
            // The work map server keeps every session in memory and sends them all to a page that loads, so it must forget this one too.
            // It tells open pages itself; a session that is still working comes back with its next event.
            await fetch(`${WORK_MAP_URL}/close?session=${encodeURIComponent(id)}`, { method: 'POST', signal: AbortSignal.timeout(2000) }).catch(() => {});
            await feed.push('endSession', id);
          }
          res.writeHead(204).end();
        } catch {
          res.writeHead(400).end();
        }
      });
      return;
    }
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
        if (picked.session_id) {
          statusCache.set(picked.session_id, picked);
          lastPost.set(picked.session_id, Date.now());
        }
        if (process.env.DEBUG_LIMITS && picked.limits) {
          log('limits', String(picked.session_id).slice(0, 8), '5h', picked.limits.five?.pct, picked.limits.five?.resetsAt, '7d', picked.limits.seven?.pct, picked.limits.seven?.resetsAt);
        }
        if (picked.session_id) await feed.push('setStatus', picked);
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

/** The phone page (phone/server.cjs) on PHONE_PORT, for phones on this network. PHONE=0 or "phone": false in config.local.json turns it off. */
function startPhone() {
  if (process.env.PHONE === '0' || config.phone === false) return null;
  const { startPhoneServer } = require('./phone/server.cjs');
  return startPhoneServer({ feed, workMapUrl: WORK_MAP_URL, assetDir: ASSET_DIR, root: __dirname, log });
}

/** With --no-screen: no bar screen, no browser, no trcc. Only the data, for the phone page. */
async function mainNoScreen() {
  const receiver = startStatusReceiver(feed);
  const timers = [startSensors(feed), startPulls(feed), startSprint(feed), startCalendar(feed), startWeather(feed), startLockWatch(feed), startShow(feed)];
  const phone = startPhone();
  if (!phone) log('the phone page is turned off (PHONE=0 or "phone": false), so nothing would be shown: set it back on');
  // The phone's board comes from the work map server: bring it back if it goes down.
  timers.push(setInterval(() => ensureWorkMap().catch(() => {}), 30000));
  const shutdown = () => {
    receiver.close();
    phone?.close();
    for (const timer of timers) if (timer) clearInterval(timer);
    process.exit(0);
  };
  process.on('SIGINT', shutdown);
  process.on('SIGTERM', shutdown);
  log('running with no bar screen. Ctrl+C to stop.');
}

async function main() {
  const preview = process.argv.includes('--preview');
  const noScreen = process.argv.includes('--no-screen') || process.env.SCREEN === '0';
  await fs.mkdir(OUT_DIR, { recursive: true });
  await ensureWorkMap(); // before the page opens: the page loads its map script from this server
  if (noScreen && !preview) return mainNoScreen();
  const { chromium } = require('playwright'); // only for the bar screen: --no-screen needs no npm install
  const browser = await chromium.launch();
  const page = await openPage(browser);
  feed.page = page;
  page.on('pageerror', (error) => log('page error:', error.message));

  if (preview) {
    const previewSensors = startSensors(feed);
    const previewPulls = startPulls(feed);
    const previewOthers = [startSprint(feed), startCalendar(feed), startWeather(feed), startShow(feed)];
    await page.waitForTimeout(Number(process.env.PREVIEW_WAIT_MS || 2000));
    if (process.env.DEBUG_PAGE) console.log('page:', JSON.stringify(await page.evaluate(() => ({ body: document.body.className, setShow: typeof window.setShow, titleFilter: getComputedStyle(document.getElementById('title')).filter }))));
    clearInterval(previewSensors);
    for (const timer of previewOthers) if (timer) clearInterval(timer);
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

  const receiver = startStatusReceiver(feed);
  const sensorTimer = startSensors(feed);
  const pullsTimer = startPulls(feed);
  const otherTimers = [startSprint(feed), startCalendar(feed), startWeather(feed), startLockWatch(feed), startShow(feed)];
  const phone = startPhone();
  let stopping = false;
  const shutdown = async () => {
    stopping = true;
    receiver.close();
    phone?.close();
    clearInterval(sensorTimer);
    if (pullsTimer) clearInterval(pullsTimer);
    for (const timer of otherTimers) if (timer) clearInterval(timer);
    // Leave the screen black. The screen keeps showing its last picture otherwise, so stopping would look as if nothing happened.
    try {
      await sleep(400); // let a picture that is on its way land first
      await page.setContent('<body style="margin:0;background:#000"></body>');
      await sendPicture(await page.screenshot({ type: 'jpeg', quality: 80 }));
    } catch {
      // The screen is gone or the API is down: nothing to blank.
    }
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
  // The page is a module that imports /map.js from the work map server. If that failed (server down while the page loaded), nothing
  // in the page runs and the screen stays empty for good. Every 15 seconds check that the page's script ran; twice in a row
  // without it, bring the server back if needed, load the page again and refill it.
  let lastHealth = Date.now();
  let unhealthy = 0;
  let failures = 0; // refused pictures in a row
  let stalledSince = 0; // when the screen stopped answering, or 0
  let lastJpeg = null; // the picture the screen shows now
  while (!stopping) {
    if (Date.now() - lastHealth >= 15000) {
      lastHealth = Date.now();
      const ok = await page.evaluate(() => typeof window.setStatus === 'function').catch(() => false);
      unhealthy = ok ? 0 : unhealthy + 1;
      if (unhealthy >= 2) {
        unhealthy = 0;
        log('the page did not start: loading it again');
        try {
          await ensureWorkMap();
          await gotoDesign(page, DESIGN, DESIGN_TOUR > 0);
          await refreshAll();
        } catch (error) {
          log('reload failed:', error.message.split('\n')[0]);
        }
      }
    }
    // The screen's firmware can hang (trcc then logs "USB write ... timed out" and every picture is refused). Only a replug clears
    // it, and a stream of refused pictures does not help, so after a minute of refusals stop sending, say so, and every 30 seconds
    // restart the driver and try one picture. A replugged cable is picked up that way without anyone touching the Mac.
    if (stalledSince) {
      await sleep(30000);
      try {
        await restartDriver();
        await sendPicture(await page.screenshot({ type: 'jpeg', quality: JPEG_QUALITY }));
        log(`the screen answers again after ${Math.round((Date.now() - stalledSince) / 60000)} minutes`);
        notify('The screen is back.');
        stalledSince = 0;
        failures = 0;
        lastJpeg = null;
      } catch {
        // Still stuck: try again in 30 seconds.
      }
      continue;
    }
    const started = Date.now();
    try {
      const jpeg = await page.screenshot({ type: 'jpeg', quality: JPEG_QUALITY });
      // A picture identical to the one on the screen is not sent again: fewer writes to hardware that can hang.
      if (!lastJpeg || !jpeg.equals(lastJpeg)) {
        lastJpeg = null;
        await sendPicture(jpeg);
        lastJpeg = jpeg;
        sent += 1;
      }
      failures = 0;
    } catch (error) {
      log(error.message.split('\n')[0]);
      failures += 1;
      if (failures >= 8) {
        stalledSince = Date.now();
        log('the screen stopped answering: pausing. Unplug and replug its USB cable; the feed notices and carries on.');
        notify('The screen stopped answering. Unplug and replug its USB cable.');
      }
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
