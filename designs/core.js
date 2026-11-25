// Shared by every design page: the live session data, the state of each session, and small formatters.
// A design page imports this, then calls start(draw) and draws however it likes.
import { drawMap, setupFrom, STATIONS } from '/map.js'

export { drawMap, STATIONS }
export const setup = setupFrom({ theme: 'dark', background: 'transparent' })
export const t = setup.t

export const sessions = new Map() // session id -> what the work map sent
export const statuses = new Map() // session id -> what the status line sent (cost, context, ...)
export const lastLimit = { five: null, seven: null } // your usage limits belong to the account; each keeps its last value

// display/lcd.cjs calls this when the status line data arrives.
window.setStatus = s => {
  statuses.set(s.session_id, { ...s, at: Date.now() })
  for (const key of ['five', 'seven']) if (s.limits?.[key]) lastLimit[key] = { ...s.limits[key] }
}

const IDLE_MS = 5 * 60 * 1000
const GONE_MS = 6 * 60 * 60 * 1000

export const COLOUR = { ask: '#e1ac6e', work: '#6aa8ff', done: '#6fdc8c', error: '#e8654f', ready: '#8fbfff', idle: '#5b6f94' }
export const WORD = { ask: 'YOUR TURN', done: 'DONE', work: 'WORKING', error: 'FAILED', idle: 'IDLE', ready: 'READY' }
const ORDER = { ask: 0, work: 1, error: 2, done: 3, ready: 4, idle: 5 }

export const esc = s => String(s).replace(/[&<>"]/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]))
export const trunc = (s, n) => (String(s).length > n ? `${String(s).slice(0, n - 1)}…` : String(s))

export function titleOf(s) {
  if (s.title) return s.title
  const folder = (s.cwd || '').split('/').filter(Boolean).pop() || 'session'
  return `${folder} · ${(s.session || '').slice(0, 4)}`
}

/** One of: ask (a question waits on you), done (answer ready), work, error, ready (quiet), idle. */
export function stateOf(s, now) {
  const entries = s.board.entries
  const last = entries[entries.length - 1]
  const fromModel = !!last && last.station === 'you' && last.from !== 'inbound'
  const ask = fromModel && last.status === 'run'
  const done = fromModel && !ask && last.mark === 'done'
  // A background command (a dev server, a feed) stays "running" for as long as it lives. It is not the session working,
  // so only calls without a background task id count.
  const open = entries.filter(e => e.status === 'run' && e.task === undefined)
  const running = open.filter(e => e.station !== 'model').pop() ?? open.pop()
  const tools = entries.filter(e => e.station !== 'model' && e.station !== 'you')
  const lastTool = tools[tools.length - 1]
  let kind = 'ready'
  if (ask) kind = 'ask'
  else if (done) kind = 'done'
  else if (running) kind = 'work'
  else if (lastTool && lastTool.status === 'err' && now - (lastTool.endedAt ?? 0) < 60_000) kind = 'error'
  else if (now - s.at > IDLE_MS) kind = 'idle'
  return { kind, running, lastTool, turnSince: ask || done ? last.startedAt : 0 }
}

export const hm = ms => { const m = Math.round(ms / 60000); return m < 60 ? `${m}m` : `${Math.floor(m / 60)}h ${m % 60}m` }
export function span(ms) {
  const s = Math.max(0, Math.round(ms / 1000))
  if (s < 60) return `${s}s`
  const m = Math.floor(s / 60)
  return m < 60 ? `${m}m ${s % 60}s` : `${Math.floor(m / 60)}h ${m % 60}m`
}
export const ago = ms => { const s = Math.round(ms / 1000); return s < 60 ? `${s}s ago` : s < 3600 ? `${Math.floor(s / 60)}m ago` : `${Math.floor(s / 3600)}h ago` }
export const until = ms => { const m = Math.max(0, Math.round(ms / 60000)); return m >= 2880 ? `${Math.round(m / 1440)}d` : hm(m * 60000) }
/** Blue while there is room, amber when filling, red when nearly full. */
export const level = pct => (pct >= 90 ? COLOUR.error : pct >= 70 ? COLOUR.ask : COLOUR.work)
export const clamp = (n, a, b) => Math.min(b, Math.max(a, n))

/** What the status line sent for a session (cost, context, cache...), or null if it has not. */
export const infoOf = s => statuses.get(s.session) ?? null

/** Your 5 hour and 7 day usage: [{ key, pct, left }], with null for a window that has not reported yet. */
export function limitsNow(now) {
  const one = (key, w) => {
    if (!w) return { key, pct: null, left: null }
    const over = w.resetsAt && w.resetsAt * 1000 < now
    return { key, pct: over ? 0 : clamp(Math.round(w.pct ?? 0), 0, 100), left: w.resetsAt && !over ? until(w.resetsAt * 1000 - now) : '' }
  }
  return [one('5H', lastLimit.five), one('7D', lastLimit.seven)]
}

/** Every live session with its state, waiting ones first. */
export function items(now) {
  for (const [id, s] of sessions) if (now - s.at > GONE_MS) sessions.delete(id)
  return [...sessions.values()]
    .map(s => ({ s, st: stateOf(s, now), info: infoOf(s), title: titleOf(s) }))
    .sort((a, b) => ORDER[a.st.kind] - ORDER[b.st.kind] || b.s.at - a.s.at)
}

/** The session to look at: whoever waits longest for you, then one at work, then the latest. */
export function focusOf(list) {
  const waiting = list.filter(x => x.st.kind === 'ask').sort((a, b) => a.st.turnSince - b.st.turnSince)
  const working = list.filter(x => x.st.kind === 'work')
  const both = [...waiting, ...working]
  return (both.length > 1 ? both[Math.floor(Date.now() / 6000) % both.length] : both[0]) ?? list[0]
}

/** Read the live stream and call draw(now) on every update and every `every` milliseconds. */
export function start(draw, every = 250) {
  const stream = new EventSource('/stream')
  stream.onmessage = m => {
    const e = JSON.parse(m.data)
    if (e.closed) sessions.delete(e.session)
    else sessions.set(e.session, e)
    draw(Date.now())
  }
  setInterval(() => draw(Date.now()), every)
  draw(Date.now())
}

export const polar = (cx, cy, r, deg) => [cx + r * Math.cos((deg * Math.PI) / 180), cy + r * Math.sin((deg * Math.PI) / 180)]
/** SVG arc path from one angle to another (0 degrees is 3 o'clock, growing clockwise). */
export function arc(cx, cy, r, a, b) {
  const [x0, y0] = polar(cx, cy, r, a)
  const [x1, y1] = polar(cx, cy, r, b)
  return `M${x0.toFixed(1)} ${y0.toFixed(1)} A${r} ${r} 0 ${Math.abs(b - a) > 180 ? 1 : 0} ${b > a ? 1 : 0} ${x1.toFixed(1)} ${y1.toFixed(1)}`
}

/** Clock text for the corner of a design. */
export function clockText(now) {
  const d = new Date(now)
  return `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`
}
