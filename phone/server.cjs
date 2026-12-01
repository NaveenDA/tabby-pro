#!/usr/bin/env node
// Tabby Pro on an iPhone: serves phone/index.html to phones on the same network and streams the data it shows.
//
//   node phone/server.cjs        then open the address it prints in Safari on the phone
//
// The page is open to this network, so it asks for a pairing key: the address printed at start carries it (?k=...). The key
// is made on first run and kept in ~/.config/tabby-pro/phone-key. Delete that file to make a new one (every phone then needs
// the new address). Requests from this Mac itself need no key, so it can be previewed in a browser here.
//
// Environment: PHONE_PORT (default 47324), PHONE_KEY_FILE, CALENDAR_FILE (default ~/.cache/tabby-pro/calendar.json, written by lcd.cjs).

const http = require('node:http');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const crypto = require('node:crypto');

const PORT = Number(process.env.PHONE_PORT ?? 47324);
const CALENDAR_FILE = process.env.CALENDAR_FILE ?? path.join(os.homedir(), '.cache', 'tabby-pro', 'calendar.json');
const KEY_FILE = process.env.PHONE_KEY_FILE ?? path.join(os.homedir(), '.config', 'tabby-pro', 'phone-key');
const PAGE = path.join(__dirname, 'index.html');
const ICON = path.join(__dirname, 'icon.png');

let config = {};
try {
  config = JSON.parse(fs.readFileSync(path.join(__dirname, '..', 'config.local.json'), 'utf8'));
} catch {
  // No config file: the defaults apply.
}
const CALENDAR_TITLES = config.calendar?.showTitles !== false;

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
const KEY = pairingKey();

function isLocal(req) {
  const a = req.socket.remoteAddress ?? '';
  return a === '127.0.0.1' || a === '::1' || a === '::ffff:127.0.0.1';
}

function allowed(req, url) {
  if (isLocal(req)) return true;
  const given = url.searchParams.get('k') ?? '';
  const a = Buffer.from(given);
  const b = Buffer.from(KEY);
  return a.length === b.length && crypto.timingSafeEqual(a, b);
}

/** Today's calendar, as lcd.cjs writes it, or null. Titles become "Meeting" when config.calendar.showTitles is false. */
function readCalendar() {
  try {
    const data = JSON.parse(fs.readFileSync(CALENDAR_FILE, 'utf8'));
    if (!CALENDAR_TITLES) data.events = (data.events ?? []).map((event) => ({ ...event, title: 'Meeting' }));
    return data;
  } catch {
    return null;
  }
}

// Every open page, to send it what changed.
const clients = new Set();
function send(res, event, data) {
  res.write(`event: ${event}\ndata: ${JSON.stringify(data)}\n\n`);
}
function broadcast(event, data) {
  for (const res of clients) send(res, event, data);
}

// The calendar file changes at most every few minutes: look at it every 20 seconds and send it on when it did.
let calendarStamp = '';
setInterval(() => {
  let stamp = '';
  try {
    const s = fs.statSync(CALENDAR_FILE);
    stamp = `${s.mtimeMs}:${s.size}`;
  } catch {
    // No file.
  }
  if (stamp !== calendarStamp) {
    calendarStamp = stamp;
    broadcast('calendar', readCalendar());
  }
}, 20000);

// A ping every 15 seconds keeps the stream open through Wi-Fi power saving and tells the page the Mac is still there.
setInterval(() => broadcast('ping', Date.now()), 15000);

const server = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://phone');
  if (req.method !== 'GET') {
    res.writeHead(405).end();
    return;
  }
  // The icon and the web app manifest hold nothing private, and iOS fetches them on its own when the page is added to the
  // Home Screen, so they need no key. The manifest has no start_url: the Home Screen keeps the address it was added from, key and all.
  if (url.pathname === '/icon.png') {
    fs.readFile(ICON, (error, body) => {
      if (error) res.writeHead(404).end();
      else res.writeHead(200, { 'content-type': 'image/png', 'cache-control': 'max-age=86400' }).end(body);
    });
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
  if (!allowed(req, url)) {
    res.writeHead(403, { 'content-type': 'text/plain; charset=utf-8' });
    res.end('Open the address that `node phone/server.cjs` printed on the Mac (it carries the pairing key).\n');
    return;
  }
  if (url.pathname === '/') {
    fs.readFile(PAGE, (error, body) => {
      if (error) {
        res.writeHead(500).end();
        return;
      }
      res.writeHead(200, { 'content-type': 'text/html; charset=utf-8', 'cache-control': 'no-store' });
      res.end(body);
    });
    return;
  }
  if (url.pathname === '/stream') {
    res.writeHead(200, { 'content-type': 'text/event-stream', 'cache-control': 'no-store', connection: 'keep-alive' });
    res.write('retry: 3000\n\n');
    send(res, 'hello', { at: Date.now(), host: os.hostname() });
    send(res, 'calendar', readCalendar());
    clients.add(res);
    req.on('close', () => clients.delete(res));
    return;
  }
  res.writeHead(404).end();
});

server.listen(PORT, '0.0.0.0', () => {
  const addresses = Object.values(os.networkInterfaces())
    .flat()
    .filter((i) => i && i.family === 'IPv4' && !i.internal)
    .map((i) => i.address);
  const host = os.hostname().replace(/\.local$/, '') + '.local';
  console.log(`Tabby Pro phone page on port ${PORT}. On the phone (same network), open in Safari:`);
  for (const h of [host, ...addresses]) console.log(`  http://${h}:${PORT}/?k=${KEY}`);
  console.log('Then Share > Add to Home Screen, and open it from there for a full screen.');
  console.log(`On this Mac: http://127.0.0.1:${PORT}/`);
});
