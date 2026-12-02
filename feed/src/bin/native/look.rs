//! The page's colours (the "hud" theme), its animation timings, and the HUD frame the board and the side views share.

use chrono::{Local, Timelike};

use crate::gfx::{Canvas, Rgba};
use crate::text::{Align, Style, Text};

pub const INK: Rgba = Rgba::hex(0xe8f1ff);
pub const BLUE: Rgba = Rgba::hex(0x8fbfff);
pub const GLOW: Rgba = Rgba::hex(0x4a8cff);
pub const FAINT: Rgba = Rgba::hex(0x5b6f94);
pub const AMBER: Rgba = Rgba::hex(0xffb224);
pub const TEAL: Rgba = Rgba::hex(0x6fdc8c);
pub const RED: Rgba = Rgba::hex(0xe8654f);
pub const RING: Rgba = Rgba::hex(0x27497f);
pub const RING_ALERT: Rgba = Rgba::hex(0xa8751c);
pub const BG: Rgba = Rgba::hex(0x02040a);
pub const TRACK: Rgba = Rgba::hex(0x0e1a33);
pub const FOCUS: Rgba = Rgba::rgba(74, 140, 255, 0.16);
pub const ASK_SOFT: Rgba = Rgba::rgba(255, 178, 36, 0.2);
pub const DONE_SOFT: Rgba = Rgba::rgba(111, 220, 140, 0.14);
pub const LABEL: Rgba = Rgba::hex(0x7488ad);
pub const SOFT: Rgba = Rgba::hex(0x9db4dc);
pub const DARK: Rgba = Rgba::hex(0x56627a);
pub const DEEP: Rgba = Rgba::hex(0x3d4d6d);
pub const WHITE: Rgba = Rgba::hex(0xf2f6ff);

/// CSS cubic-bezier timing: the progress at time fraction `x`.
pub fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    let bez = |a: f32, b: f32, t: f32| 3.0 * a * t * (1.0 - t).powi(2) + 3.0 * b * t * t * (1.0 - t) + t * t * t;
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..24 {
        let mid = (lo + hi) / 2.0;
        if bez(x1, x2, mid) < x { lo = mid } else { hi = mid }
    }
    bez(y1, y2, (lo + hi) / 2.0)
}

pub fn ease_in_out(x: f32) -> f32 {
    cubic_bezier(0.42, 0.0, 0.58, 1.0, x)
}

pub fn ease_out(x: f32) -> f32 {
    cubic_bezier(0.0, 0.0, 0.58, 1.0, x)
}

/// CSS `ease`.
pub fn ease(x: f32) -> f32 {
    cubic_bezier(0.25, 0.1, 0.25, 1.0, x)
}

/// The page's `pulse`: opacity 1, down to 0.3 halfway through, back to 1, ease-in-out each way.
pub fn pulse(secs: f64, period: f64) -> f32 {
    let p = (secs.rem_euclid(period) / period) as f32;
    let k = if p < 0.5 { ease_in_out(p * 2.0) } else { 1.0 - ease_in_out((p - 0.5) * 2.0) };
    1.0 - 0.7 * k
}

/// Blue while there is room, amber when it is filling, red when it is nearly full.
pub fn level(pct: f64) -> Rgba {
    if pct >= 90.0 {
        RED
    } else if pct >= 70.0 {
        AMBER
    } else {
        BLUE
    }
}

/// "17:05 / WED 02 DEC", as the frame's top line.
pub fn clock_line() -> String {
    let t = Local::now();
    format!("{:02}:{:02} / {}", t.hour(), t.minute(), t.format("%a %d %b").to_string().to_uppercase())
}

/// The frame around the board and the side views: rules with dots, corner marks, the little minute dial, the time at the top,
/// and (with `centre`) one bracket with ticks down the middle.
pub fn hud_frame(c: &mut Canvas, text: &mut Text, ring: Rgba, centre: bool) {
    let w = 2.0;
    c.line(64.0, 16.0, 836.0, 16.0, w, ring);
    c.line(1084.0, 16.0, 1856.0, 16.0, w, ring);
    c.line(64.0, 446.0, 1856.0, 446.0, w, ring);
    c.circle(64.0, 16.0, 4.0, BLUE);
    c.circle(1856.0, 16.0, 4.0, BLUE);
    for pts in [
        [(24.0, 46.0), (24.0, 24.0), (46.0, 24.0)],
        [(1896.0, 46.0), (1896.0, 24.0), (1874.0, 24.0)],
        [(24.0, 416.0), (24.0, 438.0), (46.0, 438.0)],
        [(1896.0, 416.0), (1896.0, 438.0), (1874.0, 438.0)],
    ] {
        c.polyline(&pts, w, ring, None, false);
    }
    if centre {
        c.line(960.0, 44.0, 960.0, 418.0, w, ring);
        for y in [90.0, 140.0, 190.0, 231.0, 272.0, 322.0, 372.0] {
            c.line(948.0, y, 972.0, y, w, ring);
        }
        c.circle(960.0, 44.0, 4.0, BLUE);
        c.circle(960.0, 418.0, 4.0, BLUE);
    }
    // The minute dial: a dashed ring with the minutes swept in blue.
    c.ring(1822.0, 52.0, 22.0, w, ring, Some((3.0, 5.0)));
    let t = Local::now();
    let minutes = t.minute() as f32 + t.second() as f32 / 60.0;
    if minutes > 0.0 {
        c.arc(1822.0, 52.0, 22.0, -90.0, -90.0 + minutes / 60.0 * 359.5, 3.0, BLUE);
    }
    c.circle(1822.0, 52.0, 3.5, BLUE);
    text.draw(c, &Style::mono(14.0, FAINT).spacing(3.0), 960.0, 22.0, &clock_line(), Align::Center);
}

/// The line at the foot of a side view: "UPDATED 4 MIN AGO", amber when stale.
pub fn foot(c: &mut Canvas, text: &mut Text, line: &str, stale: bool) {
    let style = Style::mono(14.0, if stale { AMBER } else { DEEP }).spacing(5.0);
    text.draw_box(c, &style, 960.0, 424.0, None, line, Align::Center);
}

/// A dot with a CSS glow (box-shadow 0 0 `blur`px) in its own colour or another.
pub fn glow_dot(c: &mut Canvas, x: f32, y: f32, r: f32, fill: Rgba, glow: Option<(Rgba, f32)>) {
    if let Some((g, blur)) = glow {
        c.glow(x - r, y - r, 2.0 * r, 2.0 * r, blur, g.alpha(fill.a), |l| l.circle(x, y, r, Rgba::hex(0xffffff)));
    }
    c.circle(x, y, r, fill);
}

/// Text with a CSS text-shadow glow under it.
pub fn glow_text(c: &mut Canvas, text: &mut Text, style: &Style, x: f32, baseline: f32, s: &str, align: Align, glow: Rgba, blur: f32) {
    let w = text.width(style, s);
    let left = match align {
        Align::Left => x,
        Align::Center => x - w / 2.0,
        Align::Right => x - w,
    };
    let (ascent, descent, _) = text.metrics(style);
    let white = Style { color: Rgba::hex(0xffffff), ..*style };
    c.glow(left, baseline - ascent, w, ascent + descent, blur, glow, |l| {
        text.draw(l, &white, x, baseline, s, align);
    });
    text.draw(c, style, x, baseline, s, align);
}
