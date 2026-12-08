# Tabby Pro

Tabby Pro is a live attention board for Claude Code, shown on a small USB bar screen on your desk. The screen program (`tabby-native`, written in Rust) and the menu bar app are both called Tabby Pro.

It answers one question at a glance: **what is Claude Code doing, and does any session need me?**

![Tabby Pro on the desk](docs/desk-close.jpg)

![The bar screen beside a laptop and two monitors](docs/desk-wide.jpg)

![The board and the views that take turns on it (made-up data)](docs/views.png)

- The **left** side is for the agent: the session in focus, its state, what it is doing right now, its last actions, and its cost and running time.
- The **right** side is for you: how many sessions wait on you, the context window, your 5 hour and 7 day usage, and every session with a coloured state.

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

- A Thermalright Trofeo Vision 9.16 LCD (1920 x 462 over USB-C). It is not a monitor, so it needs no video port. Tabby Pro talks to it over USB itself; no vendor app or driver is needed.
- Rust (to build), `gh` (for the review view), and `ffmpeg` (once, for the dial's artwork).
- The work map server, which you start with `/lot` in a Claude Code session (the `work-map-live` plugin, port 47321). Tabby Pro starts it with Node if it is not running.

## Set up

```bash
cd feed && cargo build --release
menubar/build.sh            # the menu bar app, in /Applications
```

Then add the status line, so each session reports its cost, context and usage. In `~/.claude/settings.json`:

```json
"statusLine": {
  "type": "command",
  "command": "/full/path/to/tabby-pro/statusline.sh",
  "refreshInterval": 5
}
```

The script posts each session's data to this machine only (port 47323) and prints a short line in the terminal. To remove it, delete that one entry.

## Run

Start it from the menu bar app, or by hand:

```bash
feed/target/release/tabby-native                               # keep the screen up to date
feed/target/release/tabby-native --preview review /tmp/r.png   # draw one view to a picture and exit
```

`--preview` takes `board`, `flip`, `dial`, `review`, `sprint`, `calendar`, `meet`, `top3`, `usage` or `uptime`. `PREVIEW_WAIT` is how many seconds it gathers data first (4). To draw made-up data: `PREVIEW_PULLS` and `PREVIEW_UPTIME` (files in the screen's own shape), `SPRINT_FILE` (wins over Notion), `USAGE_FILE` and `TOP3_FILE`.

Options (environment variables):

| Variable | What it does | Default |
| --- | --- | --- |
| `PIN` | Show one session, by part of its name, instead of choosing | none |
| `FPS` | Pictures a second while something moves (a fade, a flip) | 20 |
| `AMBIENT_FPS` | Pictures a second for small motion (pulsing dots, the dial) | 8 |
| `MAX_KBPS` | Most kilobytes a second sent to the screen; the menu bar app uses 450 | 700 |
| `JPEG_QUALITY` | Picture quality, 1 to 100 | 70 |
| `VIEWS` | The extra views that fade in over the board, in turn | `dial,flip,calendar,review,sprint,top3,usage,uptime` |
| `VIEW_EVERY` | Seconds from one extra view to the next; `0` turns them all off | 60 |
| `VIEW_FOR` | Seconds each extra view stays up before it fades back to the board | 10 |
| `SHOW` | Keep one view up, to look at it | off |
| `PR_OWNER` | The GitHub organisation or user whose pull requests the review view counts | `prOwner` in `config.local.json` |
| `STATUS_PORT` | Port that `statusline.sh` posts to | 47323 |
| `WORK_MAP_URL` | The work map server | `http://127.0.0.1:47321` |

What the screen shows can also be changed while it runs, from the menu bar app, which writes `~/.config/tabby-pro/show.json`.

## The extra views

Most of the time the screen shows the board. Every minute it fades to one extra view for ten seconds and fades back, taking them in turn. A question waiting on you always wins: an extra view never covers one, and it fades out if one arrives. While the Mac is locked, the flip clock stays up.

With no Claude Code session running, the board has nothing to show, so the screen rests on the CPU and memory dial instead (the flip clock if the dial's artwork is missing). The other views still take their turns over it, and the board comes back the moment a session starts.

- **Flip clock:** hours, minutes and seconds on split-flap tiles, with the date.
- **Review queue:** how many pull requests wait for your review (amber when above zero), and your own open ones. Up to 12 open, they form a ring: each spoke is one pull request, as long as it has been open (square root of the days), oldest first from the top. Above 12, a strip by age replaces the ring (today to three months and more; the columns from two weeks on turn amber), with one bar per repository split by stage. The mark is the stage: filled is approved, a ring is waiting for review, half filled is changes requested, a dashed ring is a draft, and a red badge means failing checks. Colour is the repository: name up to a few in `config.local.json` as `"prRepos": { "my-backend": { "label": "BACKEND", "colour": "#a98bff" } }`, or the two with the most open get violet and pink; the rest are grey. Never titles. When nobody waits on your review, your own open pull requests take the whole width. Needs `gh` logged in and your organisation in `config.local.json`: `{ "prOwner": "your-org" }`. That file stays out of git. Without it this view is skipped.
- **Calendar:** the next meeting with a countdown (amber in the last ten minutes and while you are in one), who and how many, what comes after it, and today as a strip with a marker for now, plus the agenda. Before a meeting an alert takes the screen at 10, 5 and 2 minutes and at the start. It reads `~/.cache/tabby-pro/calendar.json`: `{ "at": <ms since 1970>, "events": [ { "title": "Daily Huddle", "start": "2026-11-26T10:00:00Z", "end": "2026-11-26T10:30:00Z", "allDay": false, "people": 8, "video": true } ] }`. With `"calendar": { "apple": ["Work calendar name"] }` in `config.local.json`, those calendars in the Mac's Calendar are read into that file every 5 minutes (`calendar.swift`). A file not refreshed for 12 hours is ignored. On a screen others can see, set `"calendar": { "showTitles": false }` to show "Meeting" instead of titles.
- **Sprint:** the current Notion sprint: days left, how far through it you are, tasks done, points, urgent and bug tasks not done, the tasks counted per status, and one small bar per sprint day for the tasks added that day. It finds the sprint whose "Sprint status" is Current, so it follows the board week to week. Needs a read-only Notion integration shared with the board: its token in `~/.config/tabby-pro/notion-token` (or `NOTION_TOKEN`), and the two database ids under `notion` in `config.local.json`: `{ "notion": { "sprintsId": "...", "tasksId": "...", "userId": "optional, to count your own tasks" } }`. Without a token it shows `~/.cache/tabby-pro/sprint.json` as it is.
- **Today's top 3:** your tasks in Notion's "Today's Top 3 Priority", one card each, with the stage, type, priority and when it is due. A task that leaves the column during the day stays on the view, ticked when it is done (remembered in `~/.cache/tabby-pro/top3.json`). Shown only with sprint data read today, from Notion or `sprint.json`, so an old file never passes for today.
- **Claude Code today:** what today's sessions cost (as Claude Code reports it, at list price), how many and how many lines they changed, the 5 hour and 7 day limits now and as a line since midnight, and the five costliest sessions. Kept in `~/.cache/tabby-pro/usage.json`, so a restart loses nothing. A session started before midnight counts from its first status line today. The line through the day starts when the screen first runs.
- **Status page:** the monitors on an Uptime Kuma status page, one row each: a light, the last 100 heartbeats (bar height is the response time, red when down), the 24 hour uptime and the latest response time. Set `"uptime": { "url": "https://status.example.com", "slug": "your-page" }` in `config.local.json`. While a monitor is down, this view stays up until it is back; a waiting question, the lock and a meeting alert still come first. If the page does not answer, the view says so and nothing counts as down. Only the monitors on the public page show.
- **CPU and memory dial** (below).

GitHub and Notion are fetched every 10 minutes (`pullsEvery`, `notion.every` in minutes). A GitHub or Notion mark in the bottom right corner says where each view's numbers come from.

## The CPU and memory dial (optional)

A dial with this Mac's CPU and memory use. Its artwork is a theme shared by someone else, so it is not in this repo. To turn it on, put two files in `~/.cache/tabby-pro/`:

- `dial.webm`: the theme's video, 1920 x 462. Tabby Pro cuts it into pictures once with ffmpeg (`dial-frames/`).
- `dial-mask.png`: the theme's overlay picture (the lines and the CPU and MEM words), drawn from the left edge plus 320 pixels.

Without them there is no dial, and nothing else changes.

**Weather.** `config.local.json` takes `"weather": { "lat": 51.5, "lon": -0.12, "name": "London", "auto": true }`. With `auto` the city is found from this Mac's network address on every pull (every 20 minutes), and the configured place is the fallback. The readings come from Open-Meteo.

## How it works

1. `tabby-native` gathers the data: the work map's live stream, the status lines on port 47323, CPU and memory from macOS, `gh`, Notion, Open-Meteo, the calendar file and the lock state.
2. It draws each view in Rust (tiny-skia, with Menlo, DIN Alternate and Helvetica Neue from macOS), up to 20 pictures a second during fades and flips, 8 for small motion and one a second otherwise.
3. It sends each picture to the screen over USB (`feed/src/usb.rs`): a handshake, then the JPEG in 512-byte chunks and an acknowledgement. The last picture is resent every 150 ms, or the screen goes back to its logo. Pictures are turned 180 degrees, as the panel is mounted.

Measured on a Mac with the real screen: about 70 MB of memory and 7% CPU, acknowledgements within a few milliseconds. The screen's firmware hung at about 1 MB/s with the vendor's driver, so `MAX_KBPS` keeps it under that.

## Day to day

- **Menu bar app (`menubar/build.sh`, installs `/Applications/Tabby Pro.app`):** it watches for the screen on USB: with none plugged in it stops the screen program, and starts it again when the screen comes back (unless you stopped it yourself). **Quit and stop the screen** (⌘Q) ends everything; **Quit, keep the screen showing** appears only while a screen is plugged in and running. Start, stop and restart the screen, **Refresh data now**, choose what the screen shows (including "only this one" and **Session titles and file names**, which blurs the words that could name a customer), open at login.
- **`tabby-pro refresh`:** the same as Refresh data now, from a terminal. `tabby-pro status` says whether the screen is running.
- **Hooks (in `~/.claude/settings.json`):** `statusline.sh` (live data), `auto-title.sh` (UserPromptSubmit: names a session from its first words, then a short title, never touching a name you set), `session-end.sh` (SessionEnd: a closed session leaves the board at once).
- **Caches in `~/.cache/tabby-pro/`:** `sprint.json`, `github.json` (the latest pull requests and when they were fetched), `calendar.json`, and `sprint-history.jsonl`.
- **Sessions on a VM:** Claude Code on another machine shows here when your SSH connection to it forwards the work map and status ports back to this Mac (`RemoteForward 47321 127.0.0.1:47321` and `RemoteForward 47323 127.0.0.1:47323` in `~/.ssh/config`), and the VM runs this repo's `statusline.sh`. List the VM's ssh host names in `config.local.json` (`"vms": ["my-vm"]`): when the screen starts (and every five minutes while it runs) it tells each VM to send, and when it stops it tells them to send nothing at all, so a VM never posts to a screen that is off. If the screen stops without saying so (a crash), the VM's first refused post pauses it for 10 minutes, and so do three timeouts in a row (the Mac asleep, a half-dead SSH tab); a single slow post never does.
- **Self-healing:** the screen program starts the work map server if it is down. If a USB transfer fails (a replugged cable, a frozen panel), it opens the screen again. It adds Homebrew's folders to its PATH, so `gh` is found when the menu bar app starts it.

## Limits

- A session counts as "your turn" only when the work map records a question (the question tool). Native permission prompts are not recorded by the plugin, so a session stuck on one looks like it is working.
- The 5 hour usage value only appears once your account reports a five hour window. Each bar keeps its last known value.
- Cost is an estimate at list price, as Claude Code reports it.
- Tested on a Mac only.

## Files

- `feed/`: the screen program in Rust (`src/bin/native/`: the views, data sources and rotation; `src/usb.rs`: the USB driver)
- `statusline.sh`, `auto-title.sh`, `session-end.sh`: the Claude Code hooks
- `tabby-pro`: the command line (`refresh`, `status`)
- `menubar/`: the menu bar app (`TabbyPro.swift`, `build.sh` and the icon)
- `calendar.swift`, `locked.swift`: small Mac helpers for the calendar and the lock state
- `docs/`: the photos and screenshots at the top of this file

## Licence

MIT, see `LICENSE`. The USB protocol follows [trcc-linux](https://pypi.org/project/trcc-linux/)'s reading of the vendor's driver.
