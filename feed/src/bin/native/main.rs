//! tabby-native: the whole Tabby Pro screen drawn in Rust, with no Chromium and no Node. Run it instead of lcd.cjs, never
//! with it: both talk to the same screen and listen on the same port.
//!
//! Usage:
//!   tabby-native                          show the screen
//!   tabby-native --preview VIEW OUT.png   gather data for a few seconds, draw one view (board, flip, dial, review, sprint,
//!                                         calendar, meet) and exit
//!
//! Environment (all optional), besides lib.rs's screen settings and sources.rs's:
//!   FPS           pictures a second while something moves (a fade, a flip)        (default 20)
//!   AMBIENT_FPS   pictures a second for small motion (the pet, pulsing dots)      (default 8)
//!   MAX_KBPS      most kilobytes a second sent to the screen; frames over it wait  (default 700)
//!   JPEG_QUALITY  picture quality, 1 to 100                                        (default 70)
//!   SHOW          keep one view up (board, flip, dial, review, sprint, calendar)
//!   PIN           show one session, by part of its name

mod board;
#[path = "../clock.rs"]
#[allow(dead_code)]
mod clock;
mod dial;
mod gfx;
mod look;
mod pet;
mod rotation;
mod sources;
mod state;
mod text;
mod views;

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gfx::{Canvas, Rgba};
use rotation::{Facts, Rotation, View};
use sources::{Config, Shared};
use state::{now_ms, Kind, State};
use tabby_feed::{env_or, log, Screen, Target, H, W};
use text::Text;
use tokio::sync::Notify;

/// Front to back as the page stacks them; the meeting alert is always on top.
const LAYERS: [View; 6] = [View::Flip, View::Review, View::Sprint, View::Calendar, View::Dial, View::Meet];

struct Fade {
    from: f32,
    to: f32,
    start: f64,
    secs: f64,
}

impl Fade {
    fn at(&self, t: f64) -> f32 {
        let p = if self.secs <= 0.0 { 1.0 } else { ((t - self.start) / self.secs).clamp(0.0, 1.0) as f32 };
        self.from + (self.to - self.from) * look::ease_in_out(p)
    }
    fn moving(&self, t: f64) -> bool {
        t - self.start < self.secs && self.from != self.to
    }
}

struct Screenful {
    text: Text,
    icons: views::Icons,
    clock: clock::Clock,
    dial: dial::Dial,
    pet: pet::Pet,
    pin: String,
    fades: HashMap<View, Fade>,
    dial_since: f64,
    flip_live: bool,
    canvas: Canvas,
    layer: Canvas,
}

impl Screenful {
    fn new(cfg: &Config, quality: u8) -> Self {
        Screenful {
            text: Text::new(),
            icons: views::Icons::new(),
            clock: clock::Clock::new(quality),
            dial: dial::Dial::load(&cfg.cache),
            pet: pet::Pet::load(&cfg.dir.join("assets").join("runner")),
            pin: std::env::var("PIN").unwrap_or_default().to_lowercase(),
            fades: HashMap::new(),
            dial_since: 0.0,
            flip_live: false,
            canvas: Canvas::new(W, H),
            layer: Canvas::new(W, H),
        }
    }

    fn opacity(&self, v: View, t: f64) -> f32 {
        self.fades.get(&v).map_or(0.0, |f| f.at(t))
    }

    /// Point every layer at its target: the shown view fades in, the rest fade out.
    fn follow(&mut self, shown: Option<View>, t: f64) {
        for v in LAYERS {
            let to = if Some(v) == shown { 1.0 } else { 0.0 };
            let current = self.opacity(v, t);
            let fade = self.fades.entry(v).or_insert(Fade { from: 0.0, to: 0.0, start: 0.0, secs: 0.0 });
            if fade.to != to {
                if v == View::Dial && to == 1.0 {
                    self.dial_since = t;
                }
                *fade = Fade { from: current, to, start: t, secs: if v == View::Meet { 0.4 } else { 1.6 } };
            }
        }
    }

    fn fading(&self, t: f64) -> bool {
        self.fades.values().any(|f| f.moving(t))
    }

    /// Draw one view onto `c`.
    fn draw_view(&mut self, c: &mut Canvas, v: Option<View>, st: &State, sum: &board::Summary, rot: &Rotation, t: f64) {
        let now = now_ms();
        let ring = if sum.waiting > 0 { look::RING_ALERT } else { look::RING };
        match v {
            None => {
                board::draw(c, &mut self.text, st, sum, now, t);
                if st.show.pet {
                    self.pet.draw(c, &mut self.text, t);
                }
            }
            Some(View::Flip) => {
                self.clock.draw(Instant::now());
                c.pm.data_mut().copy_from_slice(self.clock.frame().data());
            }
            Some(View::Dial) => dial::draw(c, &mut self.text, &mut self.dial, st, t, t - self.dial_since),
            Some(View::Review) => match &st.pulls {
                Some(p) => views::review(c, &mut self.text, &self.icons, p, ring),
                None => c.fill(look::BG),
            },
            Some(View::Sprint) => match &st.sprint {
                Some(s) => views::sprint(c, &mut self.text, &self.icons, s, ring),
                None => c.fill(look::BG),
            },
            Some(View::Calendar) => match &st.calendar {
                Some(cal) => views::calendar(c, &mut self.text, cal, ring),
                None => c.fill(look::BG),
            },
            Some(View::Meet) => match &rot.alert_for {
                Some(e) => views::meeting(c, &mut self.text, e, t),
                None => c.fill(look::BG),
            },
        }
    }

    /// The whole picture: the board, and over it every layer that is (partly) up.
    fn compose(&mut self, st: &State, sum: &board::Summary, rot: &Rotation, t: f64) {
        let ops: Vec<(View, f32)> = LAYERS.iter().map(|&v| (v, self.opacity(v, t))).collect();
        // Start from the topmost layer that covers everything; nothing under it shows.
        let base = ops.iter().rposition(|(_, o)| *o >= 0.999);
        let mut canvas = std::mem::replace(&mut self.canvas, Canvas::new(1, 1));
        let mut layer = std::mem::replace(&mut self.layer, Canvas::new(1, 1));
        match base {
            Some(i) => self.draw_view(&mut canvas, Some(ops[i].0), st, sum, rot, t),
            None => self.draw_view(&mut canvas, None, st, sum, rot, t),
        }
        let from = base.map_or(0, |i| i + 1);
        for &(v, o) in &ops[from..] {
            if o > 0.001 {
                self.draw_view(&mut layer, Some(v), st, sum, rot, t);
                canvas.mix(&layer, o);
            }
        }
        self.canvas = canvas;
        self.layer = layer;
    }
}

/// The picture as a JPEG. `turn`: upside down, as the panel is mounted (over USB nobody else turns it; trcc did).
fn encode(c: &Canvas, rgb: &mut Vec<u8>, quality: u8, turn: bool) -> Vec<u8> {
    c.rgb(rgb);
    if turn {
        // 180 degrees: the pixels in reverse order.
        let px: &mut [[u8; 3]] = bytemuck_rgb(rgb);
        px.reverse();
    }
    let mut jpeg = Vec::with_capacity(96 * 1024);
    let encoder = jpeg_encoder::Encoder::new(&mut jpeg, quality);
    encoder.encode(rgb, W as u16, H as u16, jpeg_encoder::ColorType::Rgb).expect("jpeg");
    jpeg
}

/// RGB bytes as pixels.
fn bytemuck_rgb(rgb: &mut [u8]) -> &mut [[u8; 3]] {
    let (pixels, rest) = rgb.as_chunks_mut::<3>();
    debug_assert!(rest.is_empty());
    pixels
}

fn spawn_sources(state: &Shared, cfg: &Arc<Config>, refresh: &Arc<Notify>, receiver: bool) {
    tokio::spawn(sources::work_map(state.clone(), cfg.clone()));
    if receiver {
        tokio::spawn(sources::status_receiver(state.clone(), cfg.clone(), refresh.clone()));
    }
    tokio::spawn(sources::sensors(state.clone()));
    tokio::spawn(sources::pulls(state.clone(), cfg.clone(), refresh.clone()));
    tokio::spawn(sources::sprint(state.clone(), cfg.clone(), refresh.clone()));
    tokio::spawn(sources::weather(state.clone(), cfg.clone(), refresh.clone()));
    tokio::spawn(sources::calendar(state.clone(), cfg.clone(), refresh.clone()));
    tokio::spawn(sources::lock_watch(state.clone(), cfg.clone()));
    tokio::spawn(sources::show(state.clone()));
}

/// Draw one view to a PNG, for comparing with the HTML screen.
async fn preview(view: &str, out: &str) {
    let cfg = Arc::new(Config::load());
    let state: Shared = Arc::new(Mutex::new(State::new()));
    let refresh = Arc::new(Notify::new());
    spawn_sources(&state, &cfg, &refresh, false);
    let wait: f64 = env_or("PREVIEW_WAIT", "4").parse().unwrap_or(4.0);
    tokio::time::sleep(Duration::from_secs_f64(wait)).await;
    let mut s = Screenful::new(&cfg, 90);
    let mut st = state.lock().expect("state");
    let now = now_ms();
    st.expire(now);
    // PREVIEW_PULLS: a github.json to draw instead of the live pull requests, to see layouts the live data doesn't have.
    if let Some(p) = std::env::var("PREVIEW_PULLS").ok().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| serde_json::from_str(&t).ok()) {
        st.pulls = Some(p);
    }
    let sum = board::summary(&st, now, &s.pin);
    let mut rot = Rotation::new(&[], 0.0, 0.0, now, None);
    let v = View::parse(view);
    if v == Some(View::Meet) {
        let events = views::todays_events(&st.calendar);
        rot.alert_for = events.iter().find(|e| e.s > now).or(events.first()).cloned().or(Some(views::Event {
            title: "Daily Huddle".into(),
            s: now + 300_000.0,
            e: now + 1_200_000.0,
            people: 8,
            video: true,
        }));
    }
    if v == Some(View::Flip) {
        let (digits, date) = clock::now_digits();
        s.clock.set_time(digits, date, Instant::now(), true);
    }
    s.dial_since = -10.0;
    s.pet.step(sum.mood, now, 0.05, 0.0);
    let mut c = Canvas::new(W, H);
    s.draw_view(&mut c, v, &st, &sum, &rot, 10.0);
    std::fs::write(out, c.pm.encode_png().expect("png")).expect("write");
    println!("wrote {out}");
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    sources::widen_path();
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--preview") {
        let view = args.get(2).cloned().unwrap_or_else(|| "board".into());
        let out = args.get(3).cloned().unwrap_or_else(|| format!("/tmp/tabby-{view}.png"));
        return preview(&view, &out).await;
    }
    // One sender at a time: lcd.cjs and this program would fight over the screen and the status port.
    if std::process::Command::new("/usr/bin/pgrep").args(["-f", "node lcd.cjs"]).output().is_ok_and(|o| o.status.success()) {
        eprintln!("The HTML feed is running (node lcd.cjs). Stop it from the menu bar first.");
        std::process::exit(1);
    }
    let fps: f64 = env_or("FPS", "20").parse().unwrap_or(20.0_f64).clamp(1.0, 60.0);
    let ambient: f64 = env_or("AMBIENT_FPS", "8").parse().unwrap_or(8.0_f64).clamp(1.0, fps);
    let max_kbps: f64 = env_or("MAX_KBPS", "700").parse().unwrap_or(700.0);
    let quality: u8 = env_or("JPEG_QUALITY", "70").parse().unwrap_or(70).clamp(1, 100);
    let fixed = std::env::var("SHOW").ok().and_then(|v| View::parse(&v));
    let target = Target::from_env();
    // DIRECT_USB=1: talk to the screen over USB ourselves, without trcc (tabby_feed::usb).
    let usb = if std::env::var("DIRECT_USB").is_ok_and(|v| v == "1") {
        log(format!("tabby-native straight to the screen over USB at up to {fps} pictures a second ({ambient} for small motion), at most {max_kbps} KB/s, quality {quality}"));
        // Only one program can hold the screen: trcc lets go of it (SIGKILL, as lcd.cjs does: trcc can crash quitting politely).
        for pattern in ["trcc api", "trcc daemon"] {
            let _ = std::process::Command::new("/usr/bin/pkill").args(["-9", "-f", pattern]).status();
        }
        std::thread::sleep(Duration::from_millis(500));
        Some(tabby_feed::usb::Direct::start())
    } else {
        log(format!(
            "tabby-native to {}{} at up to {fps} pictures a second ({ambient} for small motion), at most {max_kbps} KB/s, quality {quality}",
            target.host, target.path
        ));
        if let Err(e) = tabby_feed::ensure_api(&target).await {
            log(e);
            std::process::exit(1);
        }
        tabby_feed::prepare_screen(&target).await;
        None
    };
    let turn = usb.is_some();
    let testing = target.testing;
    let mut screen = Screen::new(target);

    let cfg = Arc::new(Config::load());
    let state: Shared = Arc::new(Mutex::new(State::new()));
    let refresh = Arc::new(Notify::new());
    spawn_sources(&state, &cfg, &refresh, true);
    let mut s = Screenful::new(&cfg, quality);
    let mut rot = Rotation::new(&cfg.views(), cfg.view_every(), cfg.view_for(), now_ms(), fixed);
    let started = Instant::now();
    let mut tick = tokio::time::interval(Duration::from_secs_f64(1.0 / fps));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut rgb = Vec::with_capacity((W * H * 3) as usize);
    let mut last_draw = -10.0f64;
    let mut last_t = 0.0f64;
    let mut sent_log: VecDeque<(f64, usize)> = VecDeque::new();
    let (mut drawn, mut draw_ms, mut over_budget, mut window) = (0u64, 0f64, 0u64, Instant::now());
    let mut last_version = u64::MAX;

    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("signal");
    loop {
        tokio::select! {
            _ = tick.tick() => {}
            _ = tokio::signal::ctrl_c() => break,
            _ = term.recv() => break,
        }
        let t = started.elapsed().as_secs_f64();
        let now = now_ms();
        let dt = (t - last_t) as f32;
        last_t = t;
        let mut st = state.lock().expect("state");
        st.expire(now);
        let sum = board::summary(&st, now, &s.pin);
        let events = views::todays_events(&st.calendar);
        let calendar_fresh = views::calendar_fresh(&st.calendar);
        {
            let dial_ok = s.dial.ok();
            let ready = |v: View| match v {
                View::Dial => dial_ok && st.sensors.is_some(),
                View::Flip => true,
                View::Review => st.pulls.as_ref().is_some_and(|p| {
                    p["review"].as_i64().unwrap_or(0) > 0 || p["mine"].as_array().map_or(p["open"].as_i64().unwrap_or(0) > 0, |m| !m.is_empty())
                }),
                View::Sprint => views::sprint_ready(&st.sprint),
                View::Calendar => calendar_fresh && events.iter().any(|e| e.e > now),
                View::Meet => false,
            };
            let show = st.show.clone();
            let view_on = |v: View| show.view_on(v.name());
            let facts = Facts {
                now,
                waiting: sum.waiting > 0,
                no_sessions: sum.items.is_empty(),
                locked: st.locked,
                ready: &ready,
                view_on: &view_on,
                only: show.only.clone(),
                meeting_alert: show.meeting_alert,
                events: &events,
                calendar_fresh,
            };
            rot.tick(&facts);
        }
        s.follow(rot.shown, t);
        let cpu = st.sensors.map_or(0.0, |x| x.0) as f32;
        s.pet.step(sum.mood, now, dt, cpu);
        // The flip clock follows the time; out of sight its digits just change, with no flipping.
        let flip_up = s.opacity(View::Flip, t) > 0.0;
        let (digits, date) = clock::now_digits();
        let flip_changed = s.clock.set_time(digits, date, Instant::now(), !flip_up || !s.flip_live);
        s.flip_live = flip_up;

        // How often to draw: every tick while something moves, a few times a second for small motion, once a second
        // otherwise (times on the board count up).
        let board_up = LAYERS.iter().all(|&v| s.opacity(v, t) < 0.999);
        let pulsing = sum.items.iter().any(|x| matches!(x.st.kind, Kind::Work | Kind::Ask));
        let active = s.fading(t) || (flip_up && (flip_changed || s.clock.moving(Instant::now())));
        let small_motion = (board_up && (pulsing || (st.show.pet && s.pet.animated()))) || s.opacity(View::Dial, t) > 0.0 || s.opacity(View::Meet, t) > 0.0;
        let gap = if active {
            0.0
        } else if small_motion {
            1.0 / ambient
        } else if st.version != last_version {
            0.25
        } else {
            1.0
        };
        if t - last_draw + 1e-3 < gap {
            continue;
        }
        // The byte budget: the screen's firmware hung at about 1 MB/s, so frames over the budget wait.
        while sent_log.front().is_some_and(|(at, _)| t - at > 1.0) {
            sent_log.pop_front();
        }
        let recent: usize = sent_log.iter().map(|(_, b)| b).sum();
        if recent as f64 / 1024.0 > max_kbps {
            over_budget += 1;
            continue;
        }
        last_version = st.version;
        last_draw = t;
        let t0 = Instant::now();
        s.compose(&st, &sum, &rot, t);
        drop(st);
        let jpeg = Arc::new(encode(&s.canvas, &mut rgb, quality, turn));
        draw_ms += t0.elapsed().as_secs_f64() * 1000.0;
        drawn += 1;
        match &usb {
            Some(d) => {
                if d.show(&jpeg) {
                    sent_log.push_back((t, jpeg.len()));
                }
            }
            None => {
                let before = screen.sent;
                screen.show(jpeg.clone()).await;
                if screen.sent > before {
                    sent_log.push_back((t, jpeg.len()));
                }
            }
        }
        if window.elapsed() >= Duration::from_secs(30) {
            let secs = window.elapsed().as_secs_f64();
            let average = if drawn > 0 { draw_ms / drawn as f64 } else { 0.0 };
            let up = rot.shown.map_or("board", View::name);
            let sending = match &usb {
                Some(d) => {
                    let u = d.take_stats();
                    format!(
                        "USB: {:.1} new and {:.1} repeated a second, {:.0} KB/s, ACK at most {:.0} ms, {} slow, {} opens",
                        u.new as f64 / secs,
                        u.repeats as f64 / secs,
                        u.bytes as f64 / 1024.0 / secs,
                        u.ack_ms_max,
                        u.slow_acks,
                        u.reopens
                    )
                }
                None => screen.take_stats(secs),
            };
            log(format!("{up}: {:.1} drawn a second ({average:.1} ms each), {} held for the byte budget, {sending}", drawn as f64 / secs, over_budget));
            (drawn, draw_ms, over_budget, window) = (0, 0.0, 0, Instant::now());
        }
    }
    // Leave the screen black: it keeps its last picture otherwise, so stopping would look as if nothing happened.
    log("stopping");
    let mut black = Canvas::new(W, H);
    black.fill(Rgba::hex(0x000000));
    match usb {
        Some(d) => {
            d.show(&encode(&black, &mut rgb, 80, true));
            d.finish();
        }
        None if !testing || std::env::var("SEND_TO").is_ok() => {
            let _ = tabby_feed::send_picture(&screen.target, &encode(&black, &mut rgb, 80, false)).await;
        }
        None => {}
    }
}
