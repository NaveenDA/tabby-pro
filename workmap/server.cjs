#!/usr/bin/env node
// The work map server: a live map of what each Claude Code session is doing, for the Tabby Pro board (lcd.html).
//
// Claude Code tells it through its settings hooks (work-map.sh posts each hook's JSON here). For every session it keeps a
// board in lot-map's shape (entries per station, counts, faults) and streams it to the board's pages. The drawing code is
// lot-map's own (MIT): built into workmap/vendor/ from the installed lot-map plugin at start, so the map looks as in its pane.
//
//   GET  /map.js, /setup.js, ...   lot-map's drawing code, for the page (import { drawMap, setupFrom } from '/map.js')
//   GET  /stream                   server-sent events: every session's board, then each change ({ closed: true } when one ends)
//   POST /event                    one hook's JSON, as Claude Code hands it to a command hook
//   POST /close?session=<id>       forget a session (lcd.cjs, when a session ends)
//
// It listens on this Mac only (127.0.0.1). Of each call it keeps a short name made by lot-map (the last two parts of a path,
// a host, the description Claude wrote): never a command line, a file's text or a prompt.
//
//   node workmap/server.cjs        lcd.cjs starts it by itself when nothing answers on the port
//
// Environment: WORK_MAP_PORT (default 47321).

const http = require('node:http');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const PORT = Number(process.env.WORK_MAP_PORT ?? 47321);
const VENDOR = path.join(__dirname, 'vendor');
const TITLES = path.join(os.homedir(), '.cache', 'tabby-pro', 'titles'); // the titles auto-title.sh gave sessions
const PROJECTS = path.join(os.homedir(), '.claude', 'projects'); // where Claude Code keeps session transcripts
const KEEP = 80; // entries per board, as lot-map keeps
const CREW = 12; // subagents shown at once
const GONE_MS = 6 * 60 * 60 * 1000; // a session silent this long is dropped

let lot = null; // lot-map's modules, loaded once (they are ES modules)
let setup = null;

const sessions = new Map(); // session id -> { session, at, cwd, title, board, open: Map<tool_use_id, entry id>, thinking }
const clients = new Set();

const newId = (now) => `${now.toString(36)}${Math.random().toString(36).slice(2, 7)}`;
const isFault = (status) => status === 'err' || status === 'block';

function sessionFor(e, now) {
  const id = String(e.session_id ?? '');
  if (!id) return null;
  let s = sessions.get(id);
  if (!s) {
    s = { session: id, at: now, cwd: '', title: '', board: { entries: [], counts: {}, step: 0 }, open: new Map(), thinking: null };
    sessions.set(id, s);
  }
  s.at = now;
  if (typeof e.cwd === 'string' && e.cwd) s.cwd = e.cwd;
  s.title = transcriptTitle(id, e.transcript_path, now) || titleOf(id) || s.title;
  return s;
}

/**
 * The session's title as Claude Code shows it (set by you, by the desktop app, or by a hook): the last "custom-title" line of
 * its transcript. Only the end of the file is read, at most every 30 seconds, and only files under ~/.claude/projects.
 */
const titleCache = new Map(); // session id -> { at, title }
function transcriptTitle(id, file, now) {
  const cached = titleCache.get(id);
  if (cached && now - cached.at < 30000) return cached.title;
  let title = cached?.title ?? '';
  if (typeof file === 'string' && path.resolve(file).startsWith(PROJECTS + path.sep) && file.endsWith('.jsonl')) {
    try {
      const fd = fs.openSync(file, 'r');
      try {
        const size = fs.fstatSync(fd).size;
        // The desktop app writes the title again now and then, so the end of the file nearly always has it; the first look
        // reads more, for a session whose title was set long ago.
        const want = Math.min(size, cached ? 512 * 1024 : 16 * 1024 * 1024);
        const buffer = Buffer.alloc(want);
        fs.readSync(fd, buffer, 0, want, size - want);
        const lines = buffer.toString('utf8').split('\n');
        for (let i = lines.length - 1; i >= 0; i--) {
          if (!lines[i].includes('"custom-title"')) continue;
          try {
            const line = JSON.parse(lines[i]);
            if (line.type === 'custom-title' && typeof line.customTitle === 'string' && line.customTitle.trim()) {
              title = line.customTitle.trim().slice(0, 120);
              break;
            }
          } catch {
            // A line cut at the start of the read: older, skip it.
          }
        }
      } finally {
        fs.closeSync(fd);
      }
    } catch {
      // No such file yet.
    }
  }
  titleCache.set(id, { at: now, title });
  return title;
}

/** The title auto-title.sh gave the session, if it did. */
function titleOf(id) {
  if (!/^[\w-]{1,80}$/.test(id)) return '';
  try {
    return fs.readFileSync(path.join(TITLES, `${id}.ours`), 'utf8').split('\n')[0].trim().slice(0, 120);
  } catch {
    return '';
  }
}

function begin(s, start, now) {
  const b = s.board;
  const entry = {
    id: newId(now),
    station: start.station,
    label: lot.clean(start.label ?? ''),
    from: start.from ?? 'core',
    startedAt: now,
    status: start.status ?? 'run',
    ...(start.status !== undefined && start.status !== 'run' ? { endedAt: now } : {}),
    ...(start.agentId ? { agentId: start.agentId } : {}),
    ...(start.mark ? { mark: start.mark } : {}),
  };
  b.entries = [...b.entries, entry].slice(-KEEP);
  if (!start.uncounted) b.counts = { ...b.counts, [entry.station]: (b.counts[entry.station] ?? 0) + 1 };
  if (isFault(entry.status) && entry.station !== 'you') b.faults = { ...b.faults, [entry.station]: (b.faults?.[entry.station] ?? 0) + 1 };
  if (entry.agentId && !(b.agents ?? []).includes(entry.agentId)) b.agents = [...(b.agents ?? []), entry.agentId].slice(-CREW);
  return entry.id;
}

function finish(s, id, status, now) {
  if (!id) return;
  const b = s.board;
  const open = b.entries.find((x) => x.id === id && x.status === 'run');
  if (!open) return;
  b.entries = b.entries.map((x) => (x === open ? { ...x, status, endedAt: now } : x));
  if (isFault(status) && open.station !== 'you') b.faults = { ...b.faults, [open.station]: (b.faults?.[open.station] ?? 0) + 1 };
}

/** Close whatever is still running that matches, e.g. every open row of the main loop when the turn ends. */
function settle(s, match, status, now) {
  s.board.entries = s.board.entries.map((x) => (x.status === 'run' && match(x) ? { ...x, status, endedAt: now } : x));
}

/** The model thinking between calls: one open row on the model station while no tool runs. */
function think(s, now) {
  if (s.thinking) return;
  s.board.step = (s.board.step ?? 0) + 1;
  s.thinking = begin(s, { station: 'model', label: setup.t.step(s.board.step), uncounted: false }, now);
}
function stopThinking(s, now) {
  finish(s, s.thinking, 'ok', now);
  s.thinking = null;
}

/** A question waiting for you (a permission prompt) is answered by whatever comes next. */
function answered(s, now) {
  settle(s, (x) => x.station === 'you' && x.from === 'core' && x.label !== setup.t.questionForYou, 'ok', now);
}

/** Apply one hook's JSON to its session's board. Returns the session, or null when nothing changed. */
function apply(e) {
  const now = Date.now();
  const event = String(e.hook_event_name ?? '');
  if (event === 'SessionEnd') {
    close(String(e.session_id ?? ''));
    return null;
  }
  const s = sessionFor(e, now);
  if (!s) return null;
  const agentId = typeof e.agent_id === 'string' && e.agent_id ? e.agent_id : undefined;
  const from = agentId ? 'agents' : 'core';
  const t = setup.t;
  switch (event) {
    case 'SessionStart':
      break;
    case 'UserPromptSubmit':
      answered(s, now);
      s.board.faults = {};
      begin(s, { station: 'you', label: t.newMessage, from: 'inbound', status: 'ok' }, now);
      think(s, now);
      break;
    case 'PreToolUse': {
      answered(s, now);
      if (!agentId) stopThinking(s, now);
      const seen = lot.classify(String(e.tool_name ?? ''), e.tool_input && typeof e.tool_input === 'object' ? e.tool_input : {}, setup);
      const id = begin(s, { ...seen, from, agentId }, now);
      if (e.tool_use_id) s.open.set(String(e.tool_use_id), id);
      break;
    }
    case 'PostToolUse':
    case 'PostToolUseFailure': {
      answered(s, now);
      const key = String(e.tool_use_id ?? '');
      const failed = event === 'PostToolUseFailure' || e.tool_response?.is_error === true;
      finish(s, s.open.get(key), failed ? 'err' : 'ok', now);
      s.open.delete(key);
      if (!agentId && s.open.size === 0) think(s, now);
      break;
    }
    case 'Notification':
      // A permission prompt holds the session until you answer: show it as a question for you, like lot-map's own.
      if (e.notification_type === 'permission_prompt' || /permission/i.test(String(e.message ?? ''))) {
        stopThinking(s, now);
        const tool = String(e.tool_name ?? '').trim() || (/\buse (\S+)/.exec(String(e.message ?? ''))?.[1] ?? 'tool');
        begin(s, { station: 'you', label: t.askedPermission(tool), uncounted: true }, now);
      } else return null;
      break;
    case 'Stop':
      stopThinking(s, now);
      settle(s, (x) => x.from === 'core', 'ok', now);
      s.open.clear();
      begin(s, { station: 'you', label: t.answerReady, status: 'ok', mark: 'done' }, now);
      break;
    case 'SubagentStop':
      if (agentId) {
        s.board.agents = (s.board.agents ?? []).filter((x) => x !== agentId);
        settle(s, (x) => x.agentId === agentId, 'ok', now);
      }
      break;
    case 'PreCompact':
      begin(s, { station: 'model', label: t.compacting, status: 'ok', uncounted: true }, now);
      break;
    default:
      return null;
  }
  return s;
}

function view(s) {
  return { session: s.session, at: s.at, cwd: s.cwd, title: s.title, board: s.board };
}

function broadcast(data) {
  const line = `data: ${JSON.stringify(data)}\n\n`;
  for (const res of clients) res.write(line);
}

function close(id) {
  titleCache.delete(id);
  if (!id || !sessions.delete(id)) return;
  broadcast({ closed: true, session: id });
}

// A turn that is interrupted or fails sends no Stop, so its open rows would read as working for ever, and the phone would never go
// back to its clock. A session silent for a while has its open rows closed: the model's after 10 minutes, a tool's after 30 (a long
// build is quiet too). A question waiting for you stays: that one is real.
const STALE_MODEL_MS = 10 * 60000;
const STALE_TOOL_MS = 30 * 60000;
function closeStale(s, now) {
  const quiet = now - s.at;
  if (quiet < STALE_MODEL_MS) return false;
  let changed = false;
  s.board.entries = s.board.entries.map((x) => {
    if (x.status !== 'run' || x.station === 'you') return x;
    if (x.station !== 'model' && quiet < STALE_TOOL_MS) return x;
    changed = true;
    return { ...x, status: 'ok', endedAt: now };
  });
  if (changed) {
    s.thinking = null;
    if (quiet >= STALE_TOOL_MS) s.open.clear();
  }
  return changed;
}

setInterval(() => {
  const now = Date.now();
  for (const [id, s] of sessions) if (now - s.at > GONE_MS) close(id);
  for (const s of sessions.values()) if (closeStale(s, now)) broadcast(view(s));
  for (const res of clients) res.write(': ping\n\n');
}, 30000);

function readBody(req, limit, done) {
  let body = '';
  req.on('data', (chunk) => {
    body += chunk;
    if (body.length > limit) req.destroy();
  });
  req.on('end', () => done(body));
}

async function main() {
  // lot-map's drawing code is built from the installed plugin (workmap/vendor.mjs), and built again when lot-map is updated.
  const vendor = await import(require('node:url').pathToFileURL(path.join(__dirname, 'vendor.mjs')).href);
  const dir = vendor.findLotMap();
  if (dir) {
    const made = vendor.build(dir);
    if (made.built) console.log(`built the map's drawing code from lot-map ${made.version}`);
  } else if (!fs.existsSync(path.join(VENDOR, 'map.js'))) {
    console.error('lot-map was not found, and the map needs its drawing code. Install it: claude plugin install lot-map --marketplace alexeyw/lot-map');
    process.exit(1);
  }
  lot = await import(require('node:url').pathToFileURL(path.join(VENDOR, 'map.js')).href);
  setup = lot.setupFrom({});

  const server = http.createServer((req, res) => {
    const url = new URL(req.url, 'http://map');
    if (req.method === 'GET' && /^\/[a-z]+\.js$/.test(url.pathname)) {
      const file = path.join(VENDOR, path.basename(url.pathname));
      fs.readFile(file, (error, body) => {
        if (error) res.writeHead(404).end();
        else res.writeHead(200, { 'content-type': 'text/javascript; charset=utf-8', 'cache-control': 'no-cache' }).end(body);
      });
      return;
    }
    if (req.method === 'GET' && url.pathname === '/stream') {
      res.writeHead(200, { 'content-type': 'text/event-stream', 'cache-control': 'no-store', connection: 'keep-alive' });
      res.write('retry: 3000\n\n');
      for (const s of sessions.values()) res.write(`data: ${JSON.stringify(view(s))}\n\n`);
      clients.add(res);
      req.on('close', () => clients.delete(res));
      return;
    }
    if (req.method === 'POST' && url.pathname === '/event') {
      // A Write call carries the whole file: allow a few megabytes, of which only a short name is kept.
      readBody(req, 8_000_000, (body) => {
        res.writeHead(204).end();
        try {
          const s = apply(JSON.parse(body));
          if (s) broadcast(view(s));
        } catch {
          // Not JSON, or a shape this version does not know: nothing to draw.
        }
      });
      return;
    }
    if (req.method === 'POST' && url.pathname === '/close') {
      close(url.searchParams.get('session') ?? '');
      res.writeHead(204).end();
      return;
    }
    res.writeHead(404).end();
  });
  server.on('error', (error) => {
    console.error('work map server:', error.message);
    process.exit(1);
  });
  server.listen(PORT, '127.0.0.1', () => console.log(`work map server on http://127.0.0.1:${PORT}`));
}

main().catch((error) => {
  console.error(error);
  process.exit(1);
});
