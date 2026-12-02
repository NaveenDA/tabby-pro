# tabby-feed (Rust)

Takes the bar screen's pictures from Chromium's screencast and sends them to the screen. lcd.cjs still owns the page and
its data (GitHub, Notion, calendar, sensors, status lines); started with `CAPTURE=rust` it opens Chromium's debugging port
and stops sending pictures itself.

```
cd feed && cargo build --release
feed/run.sh                      # both halves, 6 pictures a second
FPS=10 JPEG_QUALITY=65 feed/run.sh
```

## How it works

- Finds the page on `http://127.0.0.1:$CDP_PORT/json/list` and attaches over its WebSocket.
- `Page.startScreencast` makes Chromium push a JPEG whenever the page changes, instead of being asked for a screenshot.
  Every frame is acknowledged, or Chromium stops sending. `everyNthFrame` stays 1: with 5, a still page never sent its
  first picture and a single change was lost.
- Only the newest picture is kept. At most `FPS` times a second, a picture that differs from the one on the screen is sent
  to trcc's `send-image` as a hand-built multipart body.
- Eight refused pictures in a row: the screen counts as stuck. Every 30 seconds the feed kills trcc, starts its API again
  and resends the last picture, as lcd.cjs does.
- Every 30 seconds it logs pictures a second from Chromium, pictures sent, KB/s and how long each send took. If sends take
  80 ms or more, trcc is the limit, not the capture.

## Measured (2026-12-02, offline, against a dummy trcc)

| Cap | From Chromium | Sent | Feed memory | Feed CPU |
|-----|---------------|------|-------------|----------|
| 6   | 93 a second   | 6.0  | 3 MB        | under 1% |
| 12  | 93 a second   | 11.8 | 3 MB        |          |
| 30  | 93 a second   | 29.5 | 2 MB        |          |

The page above animated all the time. Also tested: a still page sends its first picture, a single change is sent, and
a page reload carries on without re-attaching. With `SEND_TO` set, a stuck sink never restarts trcc.

The screen's firmware hung at about 1 MB/s (12 a second, quality 85). Raise `FPS` a step at a time and leave each step
running for an hour or more before the next.

## tabby-clock: the flip clock without Chromium

`tabby-clock` draws the flip view natively (tiny-skia, fontdue, jpeg-encoder) to the same measurements as lcd.html:
DIN Alternate 320 px digits, 200x330 tiles, 1100 px perspective, 0.3 s ease-in fall and 0.3 s ease-out rise, dots and the
date in Helvetica Neue Medium. It draws and sends only while a digit flips (0.6 s of every second).

```
target/release/tabby-clock                     # on the screen (stop the menu bar feed first)
target/release/tabby-clock --preview /tmp/c    # pictures of one flip
target/release/tabby-clock --bench 300         # draw and encode times
```

Measured 2026-12-02 against a dummy trcc: 4 ms to draw and 6.4 ms to encode a frame with all six tiles flipping. Running,
18 MB and 12 to 16% CPU at FPS=20 (12 pictures a second, 440 KB/s), 16 to 20% at FPS=30 (18 a second, 670 KB/s). The page in
Chromium with Node used about 590 MB and 50% CPU at the same time.

## tabby-native: the whole screen without Chromium or Node

`tabby-native` draws every view in Rust and replaces `node lcd.cjs` (run one or the other, never both; it refuses to start
while lcd.cjs runs). It gathers the same data (work map stream, status lines on port 47323, CPU and memory, gh, Notion or
sprint.json, Open-Meteo, the Mac's calendar, the lock state, show.json) and follows lcd.html's rotation rules.

```
cargo build --release
target/release/tabby-native                           # stop the menu bar feed first
target/release/tabby-native --preview sprint /tmp/s.png   # board, flip, dial, review, sprint, calendar, meet
```

- The board has no work map graph: the session in focus on the left, you and every session on the right, both wider.
- Text is Menlo, as the HTML screen really draws it (headless Chrome cannot resolve ui-monospace and falls back to Menlo).
- Frames: up to `FPS` (20) a second during fades and flips, `AMBIENT_FPS` (8) for the pet and pulsing dots, one a
  second otherwise. `MAX_KBPS` (700) holds frames back so the screen never gets more than that.
- Left out: the rain, the five other themes, the theme and design tours. The work map server is still Node.

Measured 2026-12-02, one after the other against the same dummy trcc, same sessions, views rotating every 20 s:

| | Memory (top, compressed included) | CPU | Pictures | Sent |
|---|---|---|---|---|
| HTML (Node + headless Chromium) | 301 to 326 MB, climbing | 46 to 70% | 5.5 a second | 396 KB/s |
| tabby-native | 58 to 65 MB, flat | 6 to 15% | 8.1 a second | 525 KB/s |

## Environment

`CDP_PORT` (9333), `API_PORT` (8765), `TRCC_DEVICE` (0416:5408), `TRCC_BIN` (~/.local/bin/trcc), `FPS` (6),
`JPEG_QUALITY` (70), and `SEND_TO` (host:port/path) to send pictures somewhere else for tests.
