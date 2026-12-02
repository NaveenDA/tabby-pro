//! Tabby Pro feed: takes the bar screen's pictures from Chromium's screencast and sends them to the screen.
//!
//! lcd.cjs, started with CAPTURE=rust, keeps the page and its data up to date and opens Chromium's debugging port.
//! This program attaches to that page, asks Chromium to push a JPEG whenever the page changes, keeps only the newest
//! one, and sends it to the screen through the trcc API at most FPS times a second.
//!
//! Environment (all optional), besides the screen settings in lib.rs:
//!   CDP_PORT      Chromium's debugging port, as lcd.cjs opens it   (default 9333)
//!   FPS           most pictures a second to send                    (default 6)
//!   JPEG_QUALITY  picture quality, 1 to 100                         (default 70)

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tabby_feed::{env_or, http, log, Screen, Target, H, W};
use tokio::sync::watch;
use tokio_tungstenite::tungstenite::Message;

/// The newest picture from Chromium, and a number that goes up with each one.
type Latest = watch::Sender<(u64, Option<Arc<Vec<u8>>>)>;

/// The page lcd.cjs shows: on Chromium's debugging port, the first page with a real address, or else the first page.
async fn find_page(cdp_port: u16) -> Option<String> {
    let (status, body) = http(&format!("127.0.0.1:{cdp_port}"), "GET", "/json/list", None, b"").await.ok()?;
    if status != 200 {
        return None;
    }
    let targets: Value = serde_json::from_slice(&body).ok()?;
    let pages: Vec<&Value> = targets.as_array()?.iter().filter(|t| t["type"] == "page").collect();
    let real = pages.iter().find(|t| !t["url"].as_str().unwrap_or("").starts_with("about:"));
    real.or(pages.first())?["webSocketDebuggerUrl"].as_str().map(str::to_string)
}

/// Attach to the page and keep the newest screencast picture in `latest`. Returns when the page or Chromium goes away.
async fn screencast(ws_url: &str, quality: u8, latest: &Latest, frames: &AtomicU64) -> Result<(), String> {
    let (mut ws, _) = tokio_tungstenite::connect_async(ws_url).await.map_err(|e| e.to_string())?;
    // everyNthFrame must stay 1: with 5, a still page never sent its first picture and a single change was lost (tested 2026-12-02).
    let start = json!({
        "id": 1,
        "method": "Page.startScreencast",
        "params": { "format": "jpeg", "quality": quality, "maxWidth": W, "maxHeight": H, "everyNthFrame": 1 }
    });
    ws.send(Message::text(start.to_string())).await.map_err(|e| e.to_string())?;
    let mut next_id = 2u64;
    let mut checked_size = false;
    while let Some(message) = ws.next().await {
        let text = match message.map_err(|e| e.to_string())? {
            Message::Text(text) => text,
            Message::Close(_) => break,
            _ => continue,
        };
        let event: Value = match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(_) => continue,
        };
        if event.get("error").is_some() {
            return Err(format!("Chromium refused: {}", event["error"]));
        }
        if event["method"] != "Page.screencastFrame" {
            continue;
        }
        let params = &event["params"];
        // Every picture must be acknowledged, kept or not, or Chromium stops sending.
        let ack = json!({ "id": next_id, "method": "Page.screencastFrameAck", "params": { "sessionId": params["sessionId"] } });
        next_id += 1;
        ws.send(Message::text(ack.to_string())).await.map_err(|e| e.to_string())?;
        let Some(data) = params["data"].as_str() else { continue };
        let Ok(jpeg) = base64::engine::general_purpose::STANDARD.decode(data) else { continue };
        if !checked_size {
            checked_size = true;
            match jpeg_size(&jpeg) {
                Some((w, h)) if (w, h) == (W, H) => log(format!("pictures are {w}x{h}")),
                Some((w, h)) => log(format!("warning: pictures are {w}x{h}, the screen is {W}x{H}")),
                None => log("warning: could not read the picture size"),
            }
        }
        frames.fetch_add(1, Ordering::Relaxed);
        latest.send_modify(|(n, picture)| {
            *n += 1;
            *picture = Some(Arc::new(jpeg));
        });
    }
    Ok(())
}

/// Width and height from a JPEG's start-of-frame marker.
fn jpeg_size(jpeg: &[u8]) -> Option<(u32, u32)> {
    let mut i = 2;
    while i + 9 < jpeg.len() {
        if jpeg[i] != 0xFF {
            return None;
        }
        let marker = jpeg[i + 1];
        let len = u16::from_be_bytes([jpeg[i + 2], jpeg[i + 3]]) as usize;
        if (0xC0..=0xCF).contains(&marker) && marker != 0xC4 && marker != 0xC8 && marker != 0xCC {
            let h = u16::from_be_bytes([jpeg[i + 5], jpeg[i + 6]]) as u32;
            let w = u16::from_be_bytes([jpeg[i + 7], jpeg[i + 8]]) as u32;
            return Some((w, h));
        }
        i += 2 + len;
    }
    None
}

/// Send the newest picture at most FPS times a second.
async fn sender(fps: f64, mut latest: watch::Receiver<(u64, Option<Arc<Vec<u8>>>)>, frames: Arc<AtomicU64>) {
    let mut screen = Screen::new(Target::from_env());
    let mut tick = tokio::time::interval(Duration::from_secs_f64(1.0 / fps));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut window = Instant::now();
    loop {
        tick.tick().await;
        if window.elapsed() >= Duration::from_secs(30) {
            let secs = window.elapsed().as_secs_f64();
            let from_chromium = frames.swap(0, Ordering::Relaxed) as f64 / secs;
            log(format!("{from_chromium:.1} pictures a second from Chromium, {}", screen.take_stats(secs)));
            window = Instant::now();
        }
        let picture = latest.borrow_and_update().1.clone();
        if let Some(picture) = picture {
            screen.show(picture).await;
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let cdp_port: u16 = env_or("CDP_PORT", "9333").parse().unwrap_or(9333);
    let fps: f64 = env_or("FPS", "6").parse().unwrap_or(6.0_f64).clamp(0.5, 60.0);
    let quality: u8 = env_or("JPEG_QUALITY", "70").parse().unwrap_or(70).clamp(1, 100);
    let target = Target::from_env();
    log(format!("sending to {}{} at up to {fps} pictures a second, quality {quality}. Ctrl+C to stop.", target.host, target.path));
    let (latest, receiver) = watch::channel((0u64, None));
    let frames = Arc::new(AtomicU64::new(0));
    tokio::spawn(sender(fps, receiver, frames.clone()));
    let capture = async {
        loop {
            let Some(ws_url) = find_page(cdp_port).await else {
                // lcd.cjs is not running with CAPTURE=rust yet, or its page is still loading.
                tokio::time::sleep(Duration::from_secs(2)).await;
                continue;
            };
            log("attached to the page");
            match screencast(&ws_url, quality, &latest, &frames).await {
                Ok(()) => log("the page went away: looking for it again"),
                Err(error) => log(format!("screencast: {error}")),
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    };
    tokio::select! {
        _ = capture => {}
        _ = tokio::signal::ctrl_c() => log("stopping"),
    }
}
