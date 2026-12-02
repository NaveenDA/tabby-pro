//! The Trofeo Vision 9.16 (USB 0416:5408) driven directly, without trcc. The protocol is trcc's LyLcd
//! (trcc/adapters/device/ly_lcd.py, read from the vendor's USBLCDNEW.dll):
//!
//! - Handshake: write 2048 bytes (02 FF 00 00 00 00 00 00 01, then zeros) to the bulk OUT endpoint, read 512 from 0x81;
//!   the reply starts 03 FF and has 1 at byte 8.
//! - A frame: the JPEG cut into 512-byte chunks, each a 16-byte header (01 FF, total size u32, chunk length u16,
//!   01, chunk count u16, chunk index u16) and 496 bytes of data; the chunk count padded to a multiple of 4; written
//!   in 4096-byte transfers; then a 512-byte ACK read.
//! - The panel shows its logo again 2 to 3 seconds after the last frame, so the last frame is resent every 150 ms.
//! - A JPEG must stay under 450,000 bytes (the vendor's ceiling; bigger ones are ignored).
//!
//! One thread owns the device. The screen hands it the newest picture; the thread writes it, and resends it as the
//! keepalive. A failed transfer closes the device and the thread opens it again (a replug, or a panel that froze).

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use nusb::transfer::{Buffer, Bulk, In, Out};
use nusb::MaybeFuture;

use crate::log;

const VID: u16 = 0x0416;
const PID: u16 = 0x5408;
const EP_OUT: u8 = 0x01;
const EP_IN: u8 = 0x81;
const CHUNK: usize = 512;
const HEADER: usize = 16;
const DATA: usize = CHUNK - HEADER;
const USB_WRITE: usize = 4096;
pub const MAX_FRAME: usize = 450_000;
const KEEPALIVE: Duration = Duration::from_millis(150);
/// The vendor's app re-handshakes when an ACK takes longer than this.
const ACK_SLOW: Duration = Duration::from_millis(100);

/// The frame as the panel wants it: chunks with headers, padded to a multiple of four chunks.
pub fn chunks(jpeg: &[u8]) -> Vec<u8> {
    let total = jpeg.len();
    let count = total / DATA + 1;
    let last = total % DATA;
    let padded = count.div_ceil(4) * 4;
    let mut out = vec![0u8; padded * CHUNK];
    for i in 0..count {
        let at = i * CHUNK;
        let len = if i == count - 1 { last } else { DATA };
        out[at] = 0x01;
        out[at + 1] = 0xFF;
        out[at + 2..at + 6].copy_from_slice(&(total as u32).to_le_bytes());
        out[at + 6..at + 8].copy_from_slice(&(len as u16).to_le_bytes());
        out[at + 8] = 0x01;
        out[at + 9..at + 11].copy_from_slice(&(count as u16).to_le_bytes());
        out[at + 11..at + 13].copy_from_slice(&(i as u16).to_le_bytes());
        out[at + HEADER..at + HEADER + len].copy_from_slice(&jpeg[i * DATA..i * DATA + len]);
    }
    out
}

struct Open {
    out: nusb::Endpoint<Bulk, Out>,
    inp: nusb::Endpoint<Bulk, In>,
    // Kept so the interface stays claimed.
    _iface: nusb::Interface,
}

fn open() -> Result<Open, String> {
    let info = nusb::list_devices()
        .wait()
        .map_err(|e| e.to_string())?
        .find(|d| d.vendor_id() == VID && d.product_id() == PID)
        .ok_or("the screen is not plugged in")?;
    let device = info.open().wait().map_err(|e| format!("open: {e}"))?;
    let iface = device.detach_and_claim_interface(0).wait().map_err(|e| format!("claim (is another program holding the screen?): {e}"))?;
    // The OUT endpoint is the interface's own bulk OUT one (0x09 on this panel), as trcc finds it; 0x01 if none is listed.
    let ep_out = iface
        .descriptor()
        .and_then(|d| d.endpoints().map(|e| e.address()).find(|a| a & 0x80 == 0))
        .unwrap_or(EP_OUT);
    let out = iface.endpoint::<Bulk, Out>(ep_out).map_err(|e| format!("endpoint out {ep_out:#04x}: {e}"))?;
    let inp = iface.endpoint::<Bulk, In>(EP_IN).map_err(|e| format!("endpoint in: {e}"))?;
    let mut open = Open { out, inp, _iface: iface };
    // The handshake.
    let mut hello = vec![0u8; 2048];
    hello[..9].copy_from_slice(&[0x02, 0xFF, 0, 0, 0, 0, 0, 0, 0x01]);
    write(&mut open, hello)?;
    let reply = read(&mut open, Duration::from_millis(1000))?;
    if reply.len() < 37 || reply[0] != 3 || reply[1] != 0xFF || reply[8] != 1 {
        return Err(format!("handshake: unexpected reply {:02x?}", &reply[..reply.len().min(12)]));
    }
    let pm = 64 + if reply[20] <= 3 { 1 } else { reply[20] as u32 };
    log(format!("screen open: PM {pm}, SUB {}", reply[22] as u32 + 1));
    Ok(open)
}

fn write(open: &mut Open, data: Vec<u8>) -> Result<(), String> {
    let c = open.out.transfer_blocking(Buffer::from(data), Duration::from_secs(5));
    c.status.map_err(|e| format!("write: {e}"))
}

fn read(open: &mut Open, timeout: Duration) -> Result<Vec<u8>, String> {
    let mut buf = Buffer::new(512);
    buf.set_requested_len(512);
    let c = open.inp.transfer_blocking(buf, timeout);
    c.status.map_err(|e| format!("read: {e}"))?;
    let mut v = c.buffer.into_vec();
    v.truncate(c.actual_len);
    Ok(v)
}

/// Send one frame: the chunks in 4096-byte writes (the last one 2048, as the padding leaves it), then the ACK.
fn send(open: &mut Open, frame: &[u8]) -> Result<Duration, String> {
    let mut pos = 0;
    while pos < frame.len() {
        let size = (frame.len() - pos).min(USB_WRITE);
        write(open, frame[pos..pos + size].to_vec())?;
        pos += size;
    }
    let started = Instant::now();
    read(open, Duration::from_millis(1000))?;
    Ok(started.elapsed())
}

#[derive(Default)]
struct Slot {
    /// The newest frame, already chunked, and a number that goes up with each one.
    frame: Option<Arc<Vec<u8>>>,
    serial: u64,
    stop: bool,
}

#[derive(Default, Clone, Copy)]
pub struct UsbStats {
    pub new: u64,
    pub repeats: u64,
    pub bytes: u64,
    pub slow_acks: u64,
    pub ack_ms_max: f64,
    pub reopens: u64,
}

/// The screen over USB, owned by one thread.
pub struct Direct {
    slot: Arc<(Mutex<Slot>, Condvar)>,
    stats: Arc<Mutex<UsbStats>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Direct {
    pub fn start() -> Direct {
        let slot: Arc<(Mutex<Slot>, Condvar)> = Arc::default();
        let stats: Arc<Mutex<UsbStats>> = Arc::default();
        let (s, st) = (slot.clone(), stats.clone());
        let thread = std::thread::Builder::new().name("usb".into()).spawn(move || run(s, st)).expect("usb thread");
        Direct { slot, stats, thread: Some(thread) }
    }

    /// Show a JPEG (already turned the way the panel is mounted). Too big a frame is refused: the panel would ignore it.
    pub fn show(&self, jpeg: &[u8]) -> bool {
        if jpeg.len() >= MAX_FRAME {
            return false;
        }
        let (lock, cv) = &*self.slot;
        let mut s = lock.lock().expect("usb slot");
        s.frame = Some(Arc::new(chunks(jpeg)));
        s.serial += 1;
        cv.notify_one();
        true
    }

    pub fn take_stats(&self) -> UsbStats {
        std::mem::take(&mut *self.stats.lock().expect("usb stats"))
    }

    /// Send what is queued (a black frame), then let go of the device.
    pub fn finish(mut self) {
        std::thread::sleep(Duration::from_millis(300));
        {
            let (lock, cv) = &*self.slot;
            lock.lock().expect("usb slot").stop = true;
            cv.notify_one();
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn run(slot: Arc<(Mutex<Slot>, Condvar)>, stats: Arc<Mutex<UsbStats>>) {
    let (lock, cv) = &*slot;
    let mut device: Option<Open> = None;
    let mut last_error = String::new();
    let mut sent_serial = 0u64;
    let mut slow = false;
    loop {
        // Wait for a new frame, or for the keepalive.
        let (frame, serial, stop) = {
            let s = lock.lock().expect("usb slot");
            let (s, _) = cv.wait_timeout_while(s, KEEPALIVE, |s| s.serial == sent_serial && !s.stop).expect("usb slot");
            (s.frame.clone(), s.serial, s.stop)
        };
        if device.is_none() {
            match open() {
                Ok(d) => {
                    device = Some(d);
                    last_error.clear();
                    stats.lock().expect("usb stats").reopens += 1;
                }
                Err(e) => {
                    if e != last_error {
                        log(format!("screen: {e}"));
                        last_error = e;
                    }
                    if stop {
                        return;
                    }
                    std::thread::sleep(Duration::from_secs(2));
                    continue;
                }
            }
        }
        let Some(frame) = frame else {
            if stop {
                return;
            }
            continue;
        };
        let d = device.as_mut().expect("open device");
        match send(d, &frame) {
            Ok(ack) => {
                let mut st = stats.lock().expect("usb stats");
                if serial != sent_serial { st.new += 1 } else { st.repeats += 1 }
                st.bytes += frame.len() as u64;
                st.ack_ms_max = st.ack_ms_max.max(ack.as_secs_f64() * 1000.0);
                let is_slow = ack > ACK_SLOW;
                if is_slow {
                    st.slow_acks += 1;
                }
                if is_slow != slow {
                    slow = is_slow;
                    log(format!("screen: ACKs {} ({:.0} ms)", if is_slow { "slow" } else { "quick again" }, ack.as_secs_f64() * 1000.0));
                }
                sent_serial = serial;
            }
            Err(e) => {
                log(format!("screen: {e}; opening it again"));
                device = None;
                std::thread::sleep(Duration::from_millis(500));
            }
        }
        if stop {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_is_cut_into_padded_chunks_with_headers() {
        let jpeg: Vec<u8> = (0..1000u32).map(|i| i as u8).collect();
        let out = chunks(&jpeg);
        // 1000 bytes: 3 chunks (496 + 496 + 8), padded to 4.
        assert_eq!(out.len(), 4 * CHUNK);
        assert_eq!(&out[0..2], &[0x01, 0xFF]);
        assert_eq!(u32::from_le_bytes(out[2..6].try_into().unwrap()), 1000);
        assert_eq!(u16::from_le_bytes(out[6..8].try_into().unwrap()), 496);
        assert_eq!(out[8], 1);
        assert_eq!(u16::from_le_bytes(out[9..11].try_into().unwrap()), 3);
        let last = 2 * CHUNK;
        assert_eq!(u16::from_le_bytes(out[last + 6..last + 8].try_into().unwrap()), 8);
        assert_eq!(u16::from_le_bytes(out[last + 11..last + 13].try_into().unwrap()), 2);
        assert_eq!(&out[last + HEADER..last + HEADER + 8], &jpeg[992..1000]);
        assert!(out[3 * CHUNK..].iter().all(|&b| b == 0));
    }
}
