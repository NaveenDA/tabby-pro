// Tabby Pro on an iPhone: serves phone/index.html to phones on the same network, with everything the board needs.
// Started by lcd.cjs (with or without the bar screen; `node lcd.cjs --no-screen` for the phone alone).
//
//   /                 the phone page (phone/index.html)
//   /feed             a stream of everything lcd.cjs tells the board (setStatus, setPulls, setCalendar, ...), the latest first
//   /lcd              the board itself (lcd.html), which the phone page shows in a frame, a part at a time
//   /runner/, /asset/ the cat frames and the dial artwork, as lcd.cjs serves them to its own page
//   anything else     passed on to the work map server (its map.js and its live /stream), which only listens on this Mac
//
// The page is open to this network, so it needs a pairing key: the address printed at start carries it (?k=...). The first page
// load with it sets a cookie, so the board's own requests pass too. The key is made on first run and kept in
// ~/.config/tabby-pro/phone-key; delete that file to make a new one (every phone then needs the new address). Requests from this
// Mac itself need no key, so it can be previewed in a browser here.
//
// Environment: PHONE_PORT (default 47324), PHONE_KEY_FILE.

const http = require('node:http');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const crypto = require('node:crypto');

const KEY_FILE = process.env.PHONE_KEY_FILE ?? path.join(os.homedir(), '.config', 'tabby-pro', 'phone-key');
const COOKIE = 'tabby_k';

/** The pairing key: read it, or make one the first time. Only this user can read the file. */
function pairingKey() {
  try {
    const key = fs.readFileSync(KEY_FILE, 'utf8').trim();
    if (key.length >= 16) return key;
  } catch {
    // Not made yet.
  }
  const key = crypto.randomBytes(12).toString('base64url');
  fs.mkdirSync(path.dirname(KEY_FILE), { recursive: true, mode: 0o700 });
  fs.writeFileSync(KEY_FILE, key + '\n', { mode: 0o600 });
  return key;
}

function same(given, key) {
  const a = Buffer.from(String(given ?? ''));
  const b = Buffer.from(key);
  return a.length === b.length && crypto.timingSafeEqual(a, b);
}

function cookieOf(req, name) {
  for (const part of (req.headers.cookie ?? '').split(';')) {
    const [k, ...v] = part.trim().split('=');
    if (k === name) {
      try {
        return decodeURIComponent(v.join('='));
      } catch {
        return null;
      }
    }
  }
  return null;
}

function isLocal(req) {
  const a = req.socket.remoteAddress ?? '';
  return a === '127.0.0.1' || a === '::1' || a === '::ffff:127.0.0.1';
}

function sendFile(res, file, type, extra = {}) {
  fs.readFile(file, (error, body) => {
    if (error) res.writeHead(404).end();
    else res.writeHead(200, { 'content-type': type, ...extra }).end(body);
  });
}

/**
 * Start the phone page's server. Returns the http server (close() it to stop).
 * feed: lcd.cjs's Feed (snapshot() and listeners). workMapUrl: the work map server. assetDir: the dial artwork. root: the repo.
 */
function startPhoneServer({ feed, workMapUrl, assetDir, root, log = console.log, port = Number(process.env.PHONE_PORT ?? 47324) }) {
  const KEY = pairingKey();
  const here = path.join(root, 'phone');
  const workMap = new URL(workMapUrl);

  // Every open phone page, to send it what the board is told. A ping every 15 seconds keeps the stream open through Wi-Fi power
  // saving and tells the page the Mac is still there.
  const clients = new Set();
  const send = (res, event, data) => res.write(`event: ${event}\ndata: ${JSON.stringify(data)}\n\n`);
  const listener = (fn, data) => {
    for (const res of clients) send(res, 'call', { fn, data });
  };
  feed.listeners.add(listener);
  feed.phoneCount = () => clients.size; // for GET /phones in lcd.cjs
  // The version of the pages: when phone/index.html or lcd.html changes, the open pages see it on the next ping and reload. A Home
  // Screen web app is never reloaded by iOS on its own, so without this it would keep the old page until you closed it by hand.
  const version = () => {
    let v = '';
    for (const file of [path.join(here, 'index.html'), path.join(root, 'lcd.html')]) {
      try {
        const s = fs.statSync(file);
        v += `${s.mtimeMs}:${s.size};`;
      } catch {
        // Gone for a moment while it is being saved.
      }
    }
    return v;
  };
  const ping = setInterval(() => {
    const v = version();
    for (const res of clients) send(res, 'ping', { at: Date.now(), version: v });
  }, 15000);

  const server = http.createServer((req, res) => {
    const url = new URL(req.url, 'http://phone');
    if (req.method !== 'GET' && req.method !== 'HEAD') {
      res.writeHead(405).end();
      return;
    }
    // The icon and the web app manifest hold nothing private, and iOS fetches them on its own when the page is added to the
    // Home Screen, so they need no key. The manifest has no start_url: the Home Screen keeps the address it was added from, key and all.
    if (url.pathname === '/icon.png') {
      sendFile(res, path.join(here, 'icon.png'), 'image/png', { 'cache-control': 'max-age=86400' });
      return;
    }
    if (url.pathname === '/manifest.webmanifest') {
      res.writeHead(200, { 'content-type': 'application/manifest+json' });
      res.end(JSON.stringify({
        name: 'Tabby Pro', short_name: 'Tabby Pro', display: 'standalone', orientation: 'landscape',
        background_color: '#000000', theme_color: '#000000', icons: [{ src: '/icon.png', sizes: '180x180', type: 'image/png' }],
      }));
      return;
    }
    const byQuery = same(url.searchParams.get('k'), KEY);
    if (!isLocal(req) && !byQuery && !same(cookieOf(req, COOKIE), KEY)) {
      res.writeHead(403, { 'content-type': 'text/plain; charset=utf-8' });
      res.end('Open the address that Tabby Pro printed on the Mac (it carries the pairing key).\n');
      return;
    }
    const cookie = byQuery ? { 'set-cookie': `${COOKIE}=${encodeURIComponent(KEY)}; Path=/; Max-Age=31536000; HttpOnly; SameSite=Strict` } : {};

    if (url.pathname === '/') {
      sendFile(res, path.join(here, 'index.html'), 'text/html; charset=utf-8', { 'cache-control': 'no-store', ...cookie });
      return;
    }
    if (url.pathname === '/feed') {
      res.writeHead(200, { 'content-type': 'text/event-stream', 'cache-control': 'no-store', connection: 'keep-alive' });
      res.write('retry: 3000\n\n');
      send(res, 'hello', { at: Date.now(), version: version() });
      for (const [fn, data] of feed.snapshot()) send(res, 'call', { fn, data });
      clients.add(res);
      req.on('close', () => clients.delete(res));
      return;
    }
    if (url.pathname === '/lcd') {
      sendFile(res, path.join(root, 'lcd.html'), 'text/html; charset=utf-8', { 'cache-control': 'no-store' });
      return;
    }
    if (url.pathname.startsWith('/runner/')) {
      sendFile(res, path.join(root, 'assets', 'runner', path.basename(url.pathname)), 'image/png', { 'cache-control': 'max-age=86400' });
      return;
    }
    if (url.pathname.startsWith('/asset/')) {
      const name = path.basename(url.pathname);
      sendFile(res, path.join(assetDir, name), name.endsWith('.webm') ? 'video/webm' : 'image/png', { 'cache-control': 'max-age=86400' });
      return;
    }

    // Anything else is the work map server's: its map.js and its live stream. Passed on as it comes, so the stream stays live.
    const upstream = http.request(
      { hostname: workMap.hostname, port: workMap.port, path: url.pathname + url.search, method: req.method, headers: { accept: req.headers.accept ?? '*/*' } },
      (answer) => {
        const headers = {};
        for (const h of ['content-type', 'cache-control', 'content-length']) if (answer.headers[h]) headers[h] = answer.headers[h];
        res.writeHead(answer.statusCode ?? 502, headers);
        answer.pipe(res);
      },
    );
    upstream.on('error', () => {
      if (!res.headersSent) res.writeHead(502).end();
      else res.end();
    });
    res.on('close', () => upstream.destroy());
    upstream.end();
  });

  server.on('error', (error) => log('phone page:', error.message));
  server.on('close', () => {
    clearInterval(ping);
    feed.listeners.delete(listener);
    feed.phoneCount = null;
  });
  server.listen(port, '0.0.0.0', () => {
    const addresses = Object.values(os.networkInterfaces())
      .flat()
      .filter((i) => i && i.family === 'IPv4' && !i.internal)
      .map((i) => i.address);
    const host = os.hostname().replace(/\.local$/, '') + '.local';
    log(`phone page on port ${port}. On the phone (same network), open in Safari, then Share > Add to Home Screen:`);
    for (const h of [host, ...addresses]) log(`  http://${h}:${port}/?k=${KEY}`);
  });
  return server;
}

module.exports = { startPhoneServer };
