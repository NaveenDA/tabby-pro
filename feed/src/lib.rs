//! What every Tabby Pro sender shares: plain HTTP, sending a picture to the screen through trcc, and what to do when the
//! screen stops answering.

pub mod usb;

use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

pub const W: u32 = 1920;
pub const H: u32 = 462;
const BOUNDARY: &str = "----tabbypro7f3a9c";
/// Refused pictures in a row before the screen counts as stuck.
const STALL_AFTER: u32 = 8;

pub fn env_or(name: &str, default: &str) -> String {
    std::env::var(name).ok().filter(|v| !v.is_empty()).unwrap_or_else(|| default.to_string())
}

pub fn log(message: impl AsRef<str>) {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let (h, m, s) = ((secs / 3600) % 24, (secs / 60) % 60, secs % 60);
    println!("{h:02}:{m:02}:{s:02} UTC {}", message.as_ref());
}

/// Where pictures go. From the environment:
///   API_PORT (8765), TRCC_DEVICE (0416:5408), TRCC_BIN (~/.local/bin/trcc), and SEND_TO (host:port/path) for tests.
pub struct Target {
    pub api_port: u16,
    pub host: String,
    pub path: String,
    pub trcc_bin: String,
    /// SEND_TO is set: pictures go somewhere other than the screen, so trcc is never restarted.
    pub testing: bool,
}

impl Target {
    pub fn from_env() -> Self {
        let api_port: u16 = env_or("API_PORT", "8765").parse().unwrap_or(8765);
        let device = env_or("TRCC_DEVICE", "0416:5408");
        let default_send = format!("127.0.0.1:{api_port}/devices/{device}/display/send-image");
        let send_to = env_or("SEND_TO", &default_send);
        let (host, path) = match send_to.find('/') {
            Some(i) => (send_to[..i].to_string(), send_to[i..].to_string()),
            None => (send_to.clone(), "/".to_string()),
        };
        let home = std::env::var("HOME").unwrap_or_default();
        Target {
            api_port,
            host,
            path,
            trcc_bin: env_or("TRCC_BIN", &format!("{home}/.local/bin/trcc")),
            testing: std::env::var("SEND_TO").is_ok_and(|v| !v.is_empty()),
        }
    }
}

/// One plain HTTP/1.1 request on a fresh connection. Returns the status code and the body.
pub async fn http(host: &str, method: &str, path: &str, content_type: Option<&str>, body: &[u8]) -> std::io::Result<(u16, Vec<u8>)> {
    let mut stream = tokio::time::timeout(Duration::from_secs(3), TcpStream::connect(host))
        .await
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "connect timed out"))??;
    stream.set_nodelay(true)?;
    let mut head = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
    if let Some(kind) = content_type {
        head.push_str(&format!("Content-Type: {kind}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body).await?;
    // Read until the body is complete. Some servers (Chromium's debugging port) keep the connection open despite
    // "Connection: close", so waiting for the end of the stream would wait for the timeout.
    tokio::time::timeout(Duration::from_secs(10), read_response(&mut stream))
        .await
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "no answer in 10 seconds"))?
}

async fn read_response(stream: &mut TcpStream) -> std::io::Result<(u16, Vec<u8>)> {
    let mut response = Vec::with_capacity(1024);
    let mut chunk = [0u8; 16384];
    loop {
        let n = stream.read(&mut chunk).await?;
        response.extend_from_slice(&chunk[..n]);
        let Some(split) = response.windows(4).position(|w| w == b"\r\n\r\n") else {
            if n == 0 {
                return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "closed before the headers"));
            }
            continue;
        };
        let head = String::from_utf8_lossy(&response[..split]).to_ascii_lowercase();
        let status = head.split_whitespace().nth(1).and_then(|code| code.parse().ok()).unwrap_or(0);
        let length = head
            .lines()
            .find_map(|line| line.strip_prefix("content-length:"))
            .and_then(|v| v.trim().parse::<usize>().ok());
        let body_len = response.len() - (split + 4);
        let done = match length {
            Some(length) => body_len >= length,
            None => n == 0,
        };
        if done || n == 0 {
            let end = length.map_or(response.len(), |l| (split + 4 + l).min(response.len()));
            return Ok((status, response[split + 4..end].to_vec()));
        }
    }
}

/// Send one picture as the multipart form trcc expects. A plain buffer: nothing is kept after it is sent.
pub async fn send_picture(target: &Target, jpeg: &[u8]) -> Result<(), String> {
    let mut body = Vec::with_capacity(jpeg.len() + 256);
    body.extend_from_slice(
        format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"image\"; filename=\"frame.jpg\"\r\nContent-Type: image/jpeg\r\n\r\n")
            .as_bytes(),
    );
    body.extend_from_slice(jpeg);
    body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    let kind = format!("multipart/form-data; boundary={BOUNDARY}");
    let (status, _) = http(&target.host, "POST", &target.path, Some(&kind), &body).await.map_err(|e| format!("send-image: {e}"))?;
    if (200..300).contains(&status) { Ok(()) } else { Err(format!("send-image: HTTP {status}")) }
}

/// Plain pictures only: no video, no theme artwork, no number overlay on top.
pub async fn prepare_screen(target: &Target) {
    if target.testing {
        return;
    }
    let api = format!("127.0.0.1:{}", target.api_port);
    let base = target.path.trim_end_matches("/send-image").to_string();
    let json_type = Some("application/json");
    let _ = http(&api, "POST", &format!("{base}/stop-video"), json_type, b"").await;
    let _ = http(&api, "POST", &format!("{base}/mask-visible"), json_type, br#"{"visible":false}"#).await;
    let _ = http(&api, "POST", &format!("{base}/overlay"), json_type, br#"{"enabled":false}"#).await;
}

async fn api_is_up(target: &Target) -> bool {
    matches!(http(&format!("127.0.0.1:{}", target.api_port), "GET", "/health", None, b"").await, Ok((200, _)))
}

/// Start the trcc API if nobody has. It is left running: lcd.cjs and the menu bar app use it too.
pub async fn ensure_api(target: &Target) -> Result<(), String> {
    if target.testing || api_is_up(target).await {
        return Ok(());
    }
    log(format!("starting the trcc API on port {}", target.api_port));
    std::process::Command::new(&target.trcc_bin)
        .args(["api", "--port", &target.api_port.to_string()])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("trcc: {e}"))?;
    for _ in 0..30 {
        if api_is_up(target).await {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    Err("the trcc API did not start".into())
}

/// A fresh hold on the USB device, which a replugged cable needs: kill trcc outright and start its API again.
/// SIGKILL, as in lcd.cjs: a trcc told to quit while it retries a hung screen can crash in libusb.
async fn restart_driver(target: &Target) {
    for pattern in ["trcc api", "trcc daemon"] {
        let _ = tokio::process::Command::new("/usr/bin/pkill").args(["-9", "-f", pattern]).status().await;
    }
    tokio::time::sleep(Duration::from_secs(3)).await;
    let _ = ensure_api(target).await;
    prepare_screen(target).await;
}

pub async fn notify(message: &str) {
    let script = format!("display notification {message:?} with title \"Tabby Pro\"");
    let _ = tokio::process::Command::new("/usr/bin/osascript").args(["-e", &script]).status().await;
}

/// The screen as a sender sees it: what it shows, whether it answers, and counts for the log.
pub struct Screen {
    pub target: Target,
    on_screen: Option<Arc<Vec<u8>>>,
    failures: u32,
    stalled_since: Option<Instant>,
    last_try: Instant,
    pub sent: u64,
    pub bytes: u64,
    pub send_ms: f64,
    pub slowest_ms: f64,
}

impl Screen {
    pub fn new(target: Target) -> Self {
        Screen {
            target,
            on_screen: None,
            failures: 0,
            stalled_since: None,
            last_try: Instant::now(),
            sent: 0,
            bytes: 0,
            send_ms: 0.0,
            slowest_ms: 0.0,
        }
    }

    /// Show a picture. One the screen already shows is not sent again. While the screen is stuck, only one try every 30
    /// seconds, after restarting the driver, since only a replug clears it and a stream of refused pictures does not help.
    pub async fn show(&mut self, picture: Arc<Vec<u8>>) {
        if let Some(since) = self.stalled_since {
            if self.last_try.elapsed() < Duration::from_secs(30) {
                return;
            }
            self.last_try = Instant::now();
            if !self.target.testing {
                restart_driver(&self.target).await;
            }
            if send_picture(&self.target, &picture).await.is_ok() {
                log(format!("the screen answers again after {} minutes", since.elapsed().as_secs() / 60));
                notify("The screen is back.").await;
                self.stalled_since = None;
                self.failures = 0;
                self.on_screen = Some(picture);
            }
            return;
        }
        if self.on_screen.as_ref().is_some_and(|shown| Arc::ptr_eq(shown, &picture) || shown[..] == picture[..]) {
            return;
        }
        let started = Instant::now();
        match send_picture(&self.target, &picture).await {
            Ok(()) => {
                let ms = started.elapsed().as_secs_f64() * 1000.0;
                self.sent += 1;
                self.bytes += picture.len() as u64;
                self.send_ms += ms;
                self.slowest_ms = self.slowest_ms.max(ms);
                self.on_screen = Some(picture);
                self.failures = 0;
            }
            Err(error) => {
                log(&error);
                self.on_screen = None;
                self.failures += 1;
                if self.failures >= STALL_AFTER {
                    self.stalled_since = Some(Instant::now());
                    self.last_try = Instant::now();
                    log("the screen stopped answering: pausing. Unplug and replug its USB cable; the feed notices and carries on.");
                    notify("The screen stopped answering. Unplug and replug its USB cable.").await;
                } else {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
            }
        }
    }

    /// "N sent, KB/s, send times" for the last `secs` seconds, and start counting again.
    pub fn take_stats(&mut self, secs: f64) -> String {
        let average = if self.sent > 0 { self.send_ms / self.sent as f64 } else { 0.0 };
        let line = format!(
            "{:.1} sent a second, {:.0} KB/s, send {:.0} ms average, {:.0} ms slowest",
            self.sent as f64 / secs,
            self.bytes as f64 / 1024.0 / secs,
            average,
            self.slowest_ms
        );
        (self.sent, self.bytes, self.send_ms, self.slowest_ms) = (0, 0, 0.0, 0.0);
        line
    }
}
