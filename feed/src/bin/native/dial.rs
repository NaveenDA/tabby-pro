//! The dial view: the CPU and memory dial on the left (a third party's looping artwork, kept outside the repo in
//! ~/.cache/tabby-pro), and a column on the right with the time, the weather, the next meeting, reviews and the sprint.

use std::path::Path;

use chrono::Local;
use serde_json::Value;
use tiny_skia::Pixmap;

use crate::gfx::{load_png, svg_icon, Canvas, Rgba};
use crate::look::*;
use crate::state::{now_ms, State};
use crate::text::{Align, Style, Text};
use crate::views::{calendar_fresh, clock_of, todays_events};

/// The art is drawn for a screen centred on it, so it moves left by 340 pixels; the black margin on the right holds the column.
const SHIFT: f32 = 340.0;
const NUM: Rgba = Rgba::hex(0x6a82c4);

pub struct Dial {
    /// The loop's frames as JPEGs (about 150 of them), decoded one at a time.
    frames: Vec<Vec<u8>>,
    mask: Option<Pixmap>,
    current: Option<(usize, Pixmap)>,
}

impl Dial {
    /// Load dial.webm's frames (cut once with ffmpeg into dial-frames/) and dial-mask.png. Missing artwork: no dial view.
    pub fn load(cache: &Path) -> Dial {
        let dir = cache.join("dial-frames");
        let video = cache.join("dial.webm");
        if !dir.join("001.jpg").exists() && video.exists() {
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::process::Command::new("ffmpeg")
                .args(["-v", "error", "-y", "-i"])
                .arg(&video)
                .args(["-vf", "crop=1580:462:340:0", "-q:v", "3"])
                .arg(dir.join("%03d.jpg"))
                .status();
        }
        let mut names: Vec<_> = std::fs::read_dir(&dir).map(|d| d.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "jpg")).collect()).unwrap_or_default();
        names.sort();
        let frames = names.iter().filter_map(|p| std::fs::read(p).ok()).collect();
        Dial { frames, mask: load_png(&cache.join("dial-mask.png").to_string_lossy()), current: None }
    }

    pub fn ok(&self) -> bool {
        !self.frames.is_empty() && self.mask.is_some()
    }

    /// The frame for this moment of the 15 frames a second loop, decoded (and kept until the next one is due).
    fn frame(&mut self, secs: f64) -> Option<&Pixmap> {
        if self.frames.is_empty() {
            return None;
        }
        let i = ((secs * 15.0) as usize) % self.frames.len();
        if self.current.as_ref().map(|c| c.0) != Some(i) {
            let mut decoder = jpeg_decoder::Decoder::new(&self.frames[i][..]);
            let rgb = decoder.decode().ok()?;
            let info = decoder.info()?;
            let mut pm = Pixmap::new(info.width as u32, info.height as u32)?;
            for (d, s) in pm.data_mut().chunks_exact_mut(4).zip(rgb.chunks_exact(3)) {
                d[..3].copy_from_slice(s);
                d[3] = 255;
            }
            self.current = Some((i, pm));
        }
        self.current.as_ref().map(|c| &c.1)
    }
}

fn weather_name(code: i64) -> (&'static str, &'static str) {
    match code {
        0 => ("CLEAR", "sun"),
        1..=2 => ("PART CLOUD", "part"),
        3 => ("CLOUDY", "cloud"),
        45 | 48 => ("FOG", "cloud"),
        51..=67 => ("RAIN", "rain"),
        71..=77 => ("SNOW", "snow"),
        80..=82 => ("SHOWERS", "rain"),
        85..=86 => ("SNOW", "snow"),
        c if c >= 95 => ("STORM", "rain"),
        _ => ("WEATHER", "cloud"),
    }
}

fn weather_icon(kind: &str) -> Option<Pixmap> {
    let cloud = r##"<path d="M14 34h22a8 8 0 0 0 .6-16 11 11 0 0 0-21-2.5A9 9 0 0 0 14 34z" fill="none" stroke="#9db4dc" stroke-width="2.5" stroke-linejoin="round"/>"##;
    let sun = r##"<circle cx="24" cy="24" r="8" fill="none" stroke="#ffb224" stroke-width="2.5"/><g stroke="#ffb224" stroke-width="2.5" stroke-linecap="round"><path d="M24 7v5M24 36v5M7 24h5M36 24h5M12 12l3.5 3.5M32.5 32.5L36 36M36 12l-3.5 3.5M15.5 32.5L12 36"/></g>"##;
    let body = match kind {
        "sun" => sun.to_string(),
        "part" => format!(r#"<g transform="translate(-6 -8) scale(.7)">{sun}</g><g transform="translate(6 4)">{cloud}</g>"#),
        "rain" => format!(r##"{cloud}<path d="M17 38l-2 5M25 38l-2 5M33 38l-2 5" stroke="#6aa8ff" stroke-width="2.5" stroke-linecap="round"/>"##),
        "snow" => format!(r##"{cloud}<path d="M17 40h.1M25 42h.1M33 40h.1" stroke="#e8f1ff" stroke-width="4" stroke-linecap="round"/>"##),
        _ => cloud.to_string(),
    };
    svg_icon(&format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48" viewBox="0 0 48 48">{body}</svg>"#), 48, 48)
}

/// One tile of the column: a label and a big value on the left, details on the right, a coloured edge.
struct Tile {
    label: String,
    value: String,
    detail: String,
    small: String,
    tone: Option<Rgba>,
    bar: Option<f32>,
    icon: Option<Pixmap>,
}

const TILE_H: f32 = 67.0;

fn draw_tile(c: &mut Canvas, text: &mut Text, t: &Tile, x: f32, top: f32) {
    let w = 560.0;
    c.fill_rect(x, top, 3.0, TILE_H, t.tone.unwrap_or(RING));
    let mut lx = x + 18.0;
    let il = Style::mono(12.0, LABEL).spacing(4.0);
    let iv = Style::din(36.0, if t.tone == Some(AMBER) { AMBER } else { INK });
    let block = text.normal_line(&il) + 3.0 + 36.0;
    if let Some(icon) = &t.icon {
        c.image(icon, lx, top + (TILE_H - 48.0) / 2.0, 48.0, 48.0, 1.0);
        lx += 48.0 + 14.0;
    }
    let by = top + (TILE_H - block) / 2.0;
    text.draw_box(c, &il, lx, by, None, &t.label, Align::Left);
    let baseline = by + text.normal_line(&il) + 3.0 + text.baseline(&iv, Some(36.0));
    if t.tone == Some(AMBER) {
        glow_text(c, text, &iv, lx, baseline, &t.value, Align::Left, Rgba::rgba(255, 178, 36, 0.45), 14.0);
    } else {
        text.draw(c, &iv, lx, baseline, &t.value, Align::Left);
    }
    let id = Style::mono(15.0, SOFT);
    let small = Style::mono(13.0, DARK).spacing(2.0);
    let lines = if t.small.is_empty() { 20.25 } else { 20.25 + 17.55 };
    let dy = top + (TILE_H - lines) / 2.0;
    let room = w - 18.0 - 200.0;
    let detail = text.fit(&id, &t.detail, room);
    text.draw_box(c, &id, x + w, dy, Some(20.25), &detail, Align::Right);
    if !t.small.is_empty() {
        let s = text.fit(&small, &t.small, room);
        text.draw_box(c, &small, x + w, dy + 20.25, Some(17.55), &s, Align::Right);
    }
    if let Some(p) = t.bar {
        c.fill_rect(x + 18.0, top + TILE_H - 3.0, w - 18.0, 3.0, TRACK);
        c.fill_rect(x + 18.0, top + TILE_H - 3.0, (w - 18.0) * p, 3.0, BLUE);
    }
}

/// The right-hand column: time, weather, meeting, reviews, sprint. A tile whose data is missing is left out.
fn column(st: &State) -> (Option<(String, String)>, Vec<Tile>) {
    let now = now_ms();
    let show = &st.show;
    let clock = show.tile_on("clock").then(|| (Local::now().format("%a %-d %b").to_string().to_uppercase(), clock_of(now)));
    let mut tiles = Vec::new();
    if let Some(w) = st.weather.as_ref().filter(|w| show.tile_on("weather") && now - w["at"].as_f64().unwrap_or(0.0) < 3.0 * 3_600_000.0) {
        let (name, kind) = weather_name(w["code"].as_i64().unwrap_or(-1));
        let r = |k: &str| w[k].as_f64().unwrap_or(0.0).round();
        let place = w["name"].as_str().filter(|s| !s.is_empty()).unwrap_or("WEATHER").to_string();
        tiles.push(Tile {
            label: place,
            value: format!("{}°", r("temp")),
            detail: name.into(),
            small: format!("H {}° · L {}° · RAIN {}%", r("high"), r("low"), r("rain")),
            tone: None,
            bar: None,
            icon: weather_icon(kind),
        });
    }
    if show.tile_on("meeting") && calendar_fresh(&st.calendar) {
        let events = todays_events(&st.calendar);
        let mins = |ms: f64| (ms / 60000.0).ceil().max(0.0) as i64;
        let cut = |s: &str| s.chars().take(26).collect::<String>();
        let tile = if let Some(e) = events.iter().find(|e| e.s <= now && now < e.e) {
            Tile { label: "IN A MEETING".into(), value: format!("{} MIN", mins(e.e - now)), detail: cut(&e.title), small: format!("UNTIL {}", clock_of(e.e)), tone: Some(AMBER), bar: None, icon: None }
        } else if let Some(e) = events.iter().find(|e| e.s > now) {
            let m = mins(e.s - now);
            let people = if e.people > 0 { format!(" · {} PEOPLE", e.people) } else { String::new() };
            Tile {
                label: "NEXT MEETING".into(),
                value: if m >= 120 { format!("{} H", (m as f64 / 60.0).round()) } else { format!("{m} MIN") },
                detail: cut(&e.title),
                small: format!("AT {}{people}", clock_of(e.s)),
                tone: (m <= 10).then_some(AMBER),
                bar: None,
                icon: None,
            }
        } else {
            Tile { label: "MEETINGS".into(), value: "NONE LEFT".into(), detail: "nothing more today".into(), small: String::new(), tone: Some(TEAL), bar: None, icon: None }
        };
        tiles.push(tile);
    }
    if let Some(p) = st.pulls.as_ref().filter(|_| show.tile_on("review")) {
        let (review, open, drafts) = (p["review"].as_i64().unwrap_or(0), p["open"].as_i64().unwrap_or(0), p["drafts"].as_i64().unwrap_or(0));
        tiles.push(Tile {
            label: "TO REVIEW".into(),
            value: review.to_string(),
            detail: format!("{open} of yours open"),
            small: format!("{drafts} {}", if drafts == 1 { "DRAFT" } else { "DRAFTS" }),
            tone: Some(if review > 0 { AMBER } else { TEAL }),
            bar: None,
            icon: None,
        });
    }
    if let Some(s) = st.sprint.as_ref().filter(|s| show.tile_on("sprint") && s.get("none").and_then(Value::as_bool) != Some(true) && s.get("sprint").is_some()) {
        let sp = &s["sprint"];
        let end = sp["end"].as_str().and_then(|d| chrono::NaiveDate::parse_from_str(d.get(..10)?, "%Y-%m-%d").ok()).and_then(|d| d.and_hms_opt(23, 59, 59)).and_then(|d| d.and_local_timezone(Local).single());
        let left = end.map(|e| ((e.timestamp_millis() as f64 - now) / 86_400_000.0).ceil().max(0.0) as i64);
        let own = s.get("mine").filter(|m| !m.is_null());
        let (done, n) = match own {
            Some(m) => (m["done"].as_f64().unwrap_or(0.0), m["n"].as_f64().unwrap_or(0.0)),
            None => (s["done"].as_f64().unwrap_or(0.0), s["total"].as_f64().unwrap_or(0.0)),
        };
        tiles.push(Tile {
            label: "SPRINT".into(),
            value: left.map_or("--".into(), |l| format!("{l} {}", if l == 1 { "DAY" } else { "DAYS" })),
            detail: format!("{} of {} done", done, n),
            small: format!("{}{}", sp["name"].as_str().unwrap_or(""), if own.is_some() { " · MINE" } else { "" }),
            tone: None,
            bar: Some(if n > 0.0 { (done / n) as f32 } else { 0.0 }),
            icon: None,
        });
    }
    (clock, tiles)
}

/// `since` is how long the dial has been up, for the soft bloom on its numbers as it arrives.
pub fn draw(c: &mut Canvas, text: &mut Text, dial: &mut Dial, st: &State, secs: f64, since: f64) {
    c.fill(Rgba::hex(0x000000));
    if let Some(frame) = dial.frame(secs) {
        c.image(frame, 0.0, 0.0, 1580.0, 462.0, 1.0);
    }
    if let Some(mask) = &dial.mask {
        c.image(mask, 320.0 - SHIFT, 0.0, 1261.0, 480.0, 1.0);
    }
    if let Some((cpu, mem)) = st.sensors {
        // The bloom: a bright glow that settles over 2.6 seconds.
        let k = 1.0 - ease_out((since / 2.6) as f32);
        let num = Style::din(78.0, NUM).spacing(3.0);
        for (value, top, pct_top) in [(mem, 131.0, 143.0), (cpu, 273.0, 287.0)] {
            let s = format!("{value}");
            let baseline = top + text.baseline(&num, Some(78.0));
            let glow = Rgba::rgba(110, 150, 255, 0.55 + 0.45 * k);
            glow_text(c, text, &num, 960.0 - SHIFT, baseline, &s, Align::Center, glow, 18.0 + 28.0 * k);
            let pct = Style::din(30.0, NUM);
            glow_text(c, text, &pct, 1030.0 - SHIFT, pct_top + text.baseline(&pct, Some(30.0)), "%", Align::Center, Rgba::rgba(110, 150, 255, 0.5), 10.0);
        }
    }
    let (clock, tiles) = column(st);
    let x = 1290.0;
    let clock_h = 44.0 + 2.0;
    let total = clock.as_ref().map_or(0.0, |_| clock_h + 9.0) + tiles.len() as f32 * TILE_H + (tiles.len().max(1) - 1) as f32 * 9.0;
    let mut y = (462.0 - total) / 2.0;
    if let Some((day, time)) = clock {
        let big = Style::din(44.0, INK).spacing(3.0);
        let baseline = y + text.baseline(&big, Some(44.0));
        text.draw(c, &Style::mono(14.0, DARK).spacing(5.0), x + 21.0, baseline, &day, Align::Left);
        text.draw(c, &big, x + 560.0, baseline, &time, Align::Right);
        y += clock_h + 9.0;
    }
    for t in &tiles {
        draw_tile(c, text, t, x, y);
        y += TILE_H + 9.0;
    }
}
