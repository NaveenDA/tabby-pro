# bar-screen

A live attention board for Claude Code, shown on a small USB bar screen on your desk.

It answers one question at a glance: **what is Claude Code doing, and does any session need me?**

- The **left** side is for the agent: the session in focus, its state, what it is doing right now, its last actions, and its cost and running time.
- The **right** side is for you: how many sessions wait on you, the context window, your 5 hour and 7 day usage, and every session with a coloured state.
- The **middle** is the live work map of tool calls, drawn bigger, with a radar sweep that turns while a session is working. The map comes from `work-map-live`, a local copy of [lot-map](https://github.com/alexeyw/lot-map) (MIT) with a small server added.

| Dot | Meaning |
| --- | --- |
| Amber, pulsing | Your turn: Claude asked a question and waits |
| Blue, pulsing | Working |
| Green | Done: the answer is ready, nothing is blocked |
| Red | The last action failed |
| Hollow blue ring | Ready: quiet for now |
| Grey | Idle for five minutes or more |

It switches by itself. A session waiting on you takes the screen. Sessions that wait and sessions that work take turns every 6 seconds. With neither, it shows the most recently active session.

## What you need

- A Thermalright Trofeo Vision 9.16 LCD (1920 x 462 over USB-C). It is not a monitor, so it needs no video port.
- [trcc-linux](https://pypi.org/project/trcc-linux/) (`pipx install trcc-linux`, plus `brew install p7zip ffmpeg` on a Mac). It talks to the screen.
- Node 22 or later.
- The work map server running, which you start with `/lot` in a Claude Code session (the `work-map-live` plugin, port 47321).

## Set up

```bash
npm install
npx playwright install chromium   # only if you have no Playwright browser yet
```

Then add the status line, so each session reports its cost, context and usage. In `~/.claude/settings.json`:

```json
"statusLine": {
  "type": "command",
  "command": "/full/path/to/bar-screen/statusline.sh",
  "refreshInterval": 5
}
```

The script posts each session's data to this machine only (port 47323) and prints a short line in the terminal. To remove it, delete that one entry.

## Run

```bash
node lcd.cjs              # keep the screen up to date
node lcd.cjs --preview    # write a few pictures to the temp folder and exit
```

It starts the local trcc API on port 8765 if that is not running, and sends about 12 pictures a second.

Options (environment variables):

| Variable | What it does | Default |
| --- | --- | --- |
| `PIN` | Show one session, by part of its name, instead of choosing | none |
| `FPS` | Pictures a second | 12 |
| `RAIN` | `1` turns on a falling-code background | off |
| `TRCC_DEVICE` | USB id of the screen | `0416:5408` |
| `API_PORT` | Port of the trcc API | 8765 |
| `STATUS_PORT` | Port that `statusline.sh` posts to | 47323 |
| `WORK_MAP_URL` | The work map server | `http://127.0.0.1:47321` |

## How it works

1. `lcd.cjs` opens `lcd.html` in a headless browser at the work map server's own address. That way the page can use the server's live stream and its `map.js` drawing code, and the work map plugin itself is not changed.
2. About 12 times a second it takes a picture of the page and sends it to the screen through the local trcc API.
3. `statusline.sh` runs inside every Claude Code session. It posts that session's data (cost, context, limits, cache, pull request) to a small receiver in `lcd.cjs`, which hands it to the page.

Measured on a Mac: a picture takes about 22 ms to capture and 61 ms to send, so about 12 a second. The screen shows plain pictures, so there is no touch and nothing to click.

## Limits

- A session counts as "your turn" only when the work map records a question (the question tool). Native permission prompts are not recorded by the plugin, so a session stuck on one looks like it is working.
- The 5 hour usage value only appears once your account reports a five hour window. Each bar keeps its last known value.
- Cost is an estimate at list price, as Claude Code reports it.
- Tested on a Mac only.

## Files

- `lcd.cjs`: the feed that draws the page and sends pictures to the screen
- `lcd.html`: the page, 1920 x 462
- `statusline.sh`: the Claude Code status line script
- `examples/slides.cjs`: an older version that rotates still slides (work map cards, clock, system dial)
