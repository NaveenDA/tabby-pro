//! The flip clock: six split-flap tiles (hours, minutes, seconds), two pairs of dots and the date. A digit that changes flips: the old top half falls (0.3 s, ease-in),
//! then the new bottom half drops into place (0.3 s, ease-out), seen through a 1100 px perspective.

use std::time::Instant;

use chrono::{Datelike, Local, Timelike};
use tabby_feed::{H, W};
use tiny_skia::{Color, FillRule, GradientStop, LinearGradient, Paint, PathBuilder, Pixmap, PixmapPaint, Point, Rect, SpreadMode, Transform};

// ---- the look ----------------------------------------------------------------------------------
const TILE_W: u32 = 200;
const TILE_H: u32 = 330;
const HALF_H: u32 = TILE_H / 2;
const RADIUS: f32 = 16.0;
const GAP: f32 = 12.0;
const COLON_W: f32 = 56.0;
const ROW_TOP: f32 = 34.0;
const PERSPECTIVE: f32 = 1100.0;
const FLAP_SECS: f32 = 0.3;
const DIGIT_PX: f32 = 320.0;
const DIGIT_LINE: f32 = 330.0;
const DIGIT_INK: [u8; 3] = [0xec, 0xe8, 0xde];
const TOP_GRADIENT: ([u8; 3], [u8; 3]) = ([0x22, 0x25, 0x2d], [0x16, 0x18, 0x1e]);
const BOTTOM_GRADIENT: ([u8; 3], [u8; 3]) = ([0x13, 0x15, 0x1a], [0x1b, 0x1e, 0x25]);
const SEAM: [u8; 3] = [0x05, 0x06, 0x07];
const SEAM_H: f32 = 6.0;
const DOT: [u8; 3] = [0xd9, 0xd4, 0xc8];
const DOT_ALPHA: f32 = 0.85;
const DOT_SIZE: f32 = 22.0;
const DOT_GAP: f32 = 70.0;
const DATE_TOP: f32 = 392.0;
const DATE_PX: f32 = 26.0;
const DATE_LINE: f32 = 30.0;
const DATE_SPACING: f32 = 12.0;
const DATE_INK: [u8; 3] = [0x6f, 0x70, 0x78];
const BG_INNER: [u8; 3] = [0x12, 0x14, 0x1a];
const BG_OUTER: [u8; 3] = [0x07, 0x08, 0x0b];

const DIN: &str = "/System/Library/Fonts/Supplemental/DIN Alternate Bold.ttf";
const HELVETICA_NEUE: &str = "/System/Library/Fonts/HelveticaNeue.ttc";
const HELVETICA_NEUE_MEDIUM: u32 = 10; // the face's place in the collection

fn color(rgb: [u8; 3]) -> Color {
    Color::from_rgba8(rgb[0], rgb[1], rgb[2], 255)
}

fn load_font(path: &str, index: u32) -> fontdue::Font {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let settings = fontdue::FontSettings { collection_index: index, ..Default::default() };
    fontdue::Font::from_bytes(bytes, settings).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// Where the baseline sits in a CSS line box: half the leading, then the font's ascent (hhea metrics, as Chrome on a Mac).
fn baseline_in_line(font: &fontdue::Font, px: f32, line: f32) -> f32 {
    let m = font.horizontal_line_metrics(px).expect("font has horizontal metrics");
    (line - (m.ascent - m.descent)) / 2.0 + m.ascent
}

/// Paint text coverage onto a pixmap in one colour. `x` is the pen position, `baseline` the baseline, both in pixmap pixels.
fn draw_glyph(pixmap: &mut Pixmap, font: &fontdue::Font, ch: char, px: f32, x: f32, baseline: f32, ink: [u8; 3]) {
    let (m, coverage) = font.rasterize(ch, px);
    let left = (x + m.xmin as f32).round() as i32;
    let top = (baseline - (m.height as f32 + m.ymin as f32)).round() as i32;
    let (pw, ph) = (pixmap.width() as i32, pixmap.height() as i32);
    let data = pixmap.data_mut();
    for gy in 0..m.height as i32 {
        let y = top + gy;
        if y < 0 || y >= ph {
            continue;
        }
        for gx in 0..m.width as i32 {
            let x = left + gx;
            if x < 0 || x >= pw {
                continue;
            }
            let a = coverage[(gy * m.width as i32 + gx) as usize] as u32;
            if a == 0 {
                continue;
            }
            let i = ((y * pw + x) * 4) as usize;
            for c in 0..3 {
                data[i + c] = ((ink[c] as u32 * a + data[i + c] as u32 * (255 - a)) / 255) as u8;
            }
            data[i + 3] = (a + data[i + 3] as u32 * (255 - a) / 255) as u8;
        }
    }
}

/// One half of a tile showing a digit: rounded on its outer corners, its own gradient, and the part of the digit that falls in it.
fn draw_half(din: &fontdue::Font, digit: char, top: bool) -> Pixmap {
    let mut pixmap = Pixmap::new(TILE_W, HALF_H).expect("half size");
    let (w, h, r) = (TILE_W as f32, HALF_H as f32, RADIUS);
    // A rounded rectangle with only the outer two corners rounded. 0.5523 places the curve's handles for a quarter circle.
    let k = r * 0.5523;
    let mut pb = PathBuilder::new();
    if top {
        pb.move_to(0.0, h);
        pb.line_to(0.0, r);
        pb.cubic_to(0.0, r - k, r - k, 0.0, r, 0.0);
        pb.line_to(w - r, 0.0);
        pb.cubic_to(w - r + k, 0.0, w, r - k, w, r);
        pb.line_to(w, h);
    } else {
        pb.move_to(0.0, 0.0);
        pb.line_to(w, 0.0);
        pb.line_to(w, h - r);
        pb.cubic_to(w, h - r + k, w - r + k, h, w - r, h);
        pb.line_to(r, h);
        pb.cubic_to(r - k, h, 0.0, h - r + k, 0.0, h - r);
    }
    pb.close();
    let path = pb.finish().expect("half path");
    let (from, to) = if top { TOP_GRADIENT } else { BOTTOM_GRADIENT };
    let shader = LinearGradient::new(
        Point::from_xy(0.0, 0.0),
        Point::from_xy(0.0, h),
        vec![GradientStop::new(0.0, color(from)), GradientStop::new(1.0, color(to))],
        SpreadMode::Pad,
        Transform::identity(),
    )
    .expect("gradient");
    let paint = Paint { shader, anti_alias: true, ..Default::default() };
    pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
    // The digit is centred on its advance in a 330 px line box; the bottom half shows the same digit moved up by half a tile.
    let advance = din.metrics(digit, DIGIT_PX).advance_width;
    let x = (w - advance) / 2.0;
    let baseline = baseline_in_line(din, DIGIT_PX, DIGIT_LINE) - if top { 0.0 } else { h };
    draw_glyph(&mut pixmap, din, digit, DIGIT_PX, x, baseline, DIGIT_INK);
    pixmap
}

/// Background, dots and date: everything that does not move within a day.
fn draw_base(helvetica: &fontdue::Font, date: &str) -> Pixmap {
    let mut pixmap = Pixmap::new(W, H).expect("screen size");
    // radial-gradient(ellipse at 50% 45%, #12141a 0, #07080b 70%): CSS's farthest-corner ellipse.
    let (cx, cy) = (W as f32 * 0.5, H as f32 * 0.45);
    let (side_x, side_y) = (cx.max(W as f32 - cx), cy.max(H as f32 - cy));
    let (rx, ry) = (side_x * std::f32::consts::SQRT_2, side_y * std::f32::consts::SQRT_2);
    let data = pixmap.data_mut();
    for y in 0..H {
        for x in 0..W {
            let (dx, dy) = ((x as f32 + 0.5 - cx) / rx, (y as f32 + 0.5 - cy) / ry);
            let t = ((dx * dx + dy * dy).sqrt() / 0.7).min(1.0);
            let i = ((y * W + x) * 4) as usize;
            for c in 0..3 {
                data[i + c] = (BG_INNER[c] as f32 + (BG_OUTER[c] as f32 - BG_INNER[c] as f32) * t).round() as u8;
            }
            data[i + 3] = 255;
        }
    }
    // The two pairs of dots, between hours and minutes and between minutes and seconds.
    let mut dot_paint = Paint::default();
    dot_paint.set_color(Color::from_rgba(DOT[0] as f32 / 255.0, DOT[1] as f32 / 255.0, DOT[2] as f32 / 255.0, DOT_ALPHA).expect("dot colour"));
    dot_paint.anti_alias = true;
    for colon in [1, 2] {
        let left = row_left() + colon as f32 * 2.0 * (TILE_W as f32 + GAP) + (colon - 1) as f32 * (COLON_W + GAP);
        let centre_x = left + COLON_W / 2.0;
        let first = ROW_TOP + (TILE_H as f32 - (2.0 * DOT_SIZE + DOT_GAP)) / 2.0 + DOT_SIZE / 2.0;
        for centre_y in [first, first + DOT_SIZE + DOT_GAP] {
            if let Some(circle) = PathBuilder::from_circle(centre_x, centre_y, DOT_SIZE / 2.0) {
                pixmap.fill_path(&circle, &dot_paint, FillRule::Winding, Transform::identity(), None);
            }
        }
    }
    // The date, centred, with 12 px after every letter as CSS letter-spacing adds it (the last one included).
    let advances: Vec<f32> = date.chars().map(|c| helvetica.metrics(c, DATE_PX).advance_width + DATE_SPACING).collect();
    let mut x = (W as f32 - advances.iter().sum::<f32>()) / 2.0;
    let baseline = DATE_TOP + baseline_in_line(helvetica, DATE_PX, DATE_LINE);
    for (c, advance) in date.chars().zip(advances) {
        draw_glyph(&mut pixmap, helvetica, c, DATE_PX, x, baseline, DATE_INK);
        x += advance;
    }
    pixmap
}

fn row_width() -> f32 {
    6.0 * TILE_W as f32 + 2.0 * COLON_W + 7.0 * GAP
}

fn row_left() -> f32 {
    (W as f32 - row_width()) / 2.0
}

/// Left edge of tile `i` (0 to 5): a colon sits before tiles 2 and 4.
fn tile_left(i: usize) -> f32 {
    let colons = (i / 2) as f32;
    row_left() + i as f32 * (TILE_W as f32 + GAP) + colons * (COLON_W + GAP)
}

/// CSS cubic-bezier timing: the progress at time fraction `x`.
fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, x: f32) -> f32 {
    let bez = |a: f32, b: f32, t: f32| 3.0 * a * t * (1.0 - t).powi(2) + 3.0 * b * t * t * (1.0 - t) + t * t * t;
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..30 {
        let mid = (lo + hi) / 2.0;
        if bez(x1, x2, mid) < x { lo = mid } else { hi = mid }
    }
    bez(y1, y2, (lo + hi) / 2.0)
}

fn ease_in(x: f32) -> f32 {
    cubic_bezier(0.42, 0.0, 1.0, 1.0, x.clamp(0.0, 1.0))
}

fn ease_out(x: f32) -> f32 {
    cubic_bezier(0.0, 0.0, 0.58, 1.0, x.clamp(0.0, 1.0))
}

/// Draw a half tile turned about the tile's middle line by `degrees` (0 = flat on the tile, 90 = edge on), seen through the
/// tile's perspective. The middle line is also the perspective's centre, so each row only moves towards it and widens.
fn draw_flap(canvas: &mut Pixmap, half: &Pixmap, left: f32, top: f32, upper: bool, degrees: f32) {
    let theta = degrees.to_radians();
    let (sin, cos) = (theta.sin(), theta.cos());
    if cos <= 0.001 {
        return; // edge on: nothing to see
    }
    let hinge = top + HALF_H as f32;
    let centre_x = left + TILE_W as f32 / 2.0;
    let p = PERSPECTIVE;
    // The far edge of the flap (h = half height) on screen: how far from the hinge it reaches.
    let reach = |h: f32| h * cos * p / (p - h * sin);
    let extent = reach(HALF_H as f32);
    let (from, to) = if upper { (hinge - extent, hinge) } else { (hinge, hinge + extent) };
    let (cw, ch) = (canvas.width() as i32, canvas.height() as i32);
    let src = half.data();
    let (sw, sh) = (half.width() as i32, half.height() as i32);
    let dst = canvas.data_mut();
    for y in from.floor() as i32..to.ceil() as i32 {
        if y < 0 || y >= ch {
            continue;
        }
        // Undo the projection for this row: how far along the flap (h) it shows, and how much that row is widened (s).
        let u = ((y as f32 + 0.5) - hinge).abs();
        let h = u * p / (p * cos + u * sin);
        if h > HALF_H as f32 {
            continue;
        }
        let s = p / (p - h * sin);
        let src_y = if upper { HALF_H as f32 - h } else { h } - 0.5;
        let half_width = TILE_W as f32 / 2.0 * s;
        for x in (centre_x - half_width).floor() as i32..(centre_x + half_width).ceil() as i32 {
            if x < 0 || x >= cw {
                continue;
            }
            let src_x = TILE_W as f32 / 2.0 + (x as f32 + 0.5 - centre_x) / s - 0.5;
            let px = bilinear(src, sw, sh, src_x, src_y);
            let a = px[3];
            if a <= 0.0 {
                continue;
            }
            let i = ((y * cw + x) * 4) as usize;
            for c in 0..3 {
                dst[i + c] = (px[c] + dst[i + c] as f32 * (1.0 - a / 255.0)).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}

/// A premultiplied pixel between four, outside the half counting as clear.
fn bilinear(src: &[u8], w: i32, h: i32, x: f32, y: f32) -> [f32; 4] {
    let (x0, y0) = (x.floor() as i32, y.floor() as i32);
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let mut out = [0.0f32; 4];
    for (dx, dy, weight) in [(0, 0, (1.0 - fx) * (1.0 - fy)), (1, 0, fx * (1.0 - fy)), (0, 1, (1.0 - fx) * fy), (1, 1, fx * fy)] {
        let (sx, sy) = (x0 + dx, y0 + dy);
        if sx < 0 || sy < 0 || sx >= w || sy >= h || weight == 0.0 {
            continue;
        }
        let i = ((sy * w + sx) * 4) as usize;
        for c in 0..4 {
            out[c] += src[i + c] as f32 * weight;
        }
    }
    out
}

/// One tile's flip: from which digit to which, and when it started.
#[derive(Clone, Copy)]
struct Tile {
    shown: u8,
    from: u8,
    started: Option<Instant>,
}

/// The flip clock's drawing.
pub struct Clock {
    tops: Vec<Pixmap>,
    bottoms: Vec<Pixmap>,
    helvetica: fontdue::Font,
    base: Pixmap,
    date: String,
    tiles: [Tile; 6],
    frame: Pixmap,
}

impl Clock {
    /// The picture as last drawn.
    pub fn frame(&self) -> &Pixmap {
        &self.frame
    }

    pub fn new() -> Self {
        let din = load_font(DIN, 0);
        let helvetica = load_font(HELVETICA_NEUE, HELVETICA_NEUE_MEDIUM);
        let digits: Vec<char> = ('0'..='9').collect();
        Clock {
            tops: digits.iter().map(|&d| draw_half(&din, d, true)).collect(),
            bottoms: digits.iter().map(|&d| draw_half(&din, d, false)).collect(),
            base: draw_base(&helvetica, ""),
            helvetica,
            date: String::new(),
            tiles: [Tile { shown: 0, from: 0, started: None }; 6],
            frame: Pixmap::new(W, H).expect("screen size"),
        }
    }

    /// Follow the time: a digit that changed starts flipping. Returns true when the picture changes.
    pub fn set_time(&mut self, digits: [u8; 6], date: String, now: Instant, first: bool) -> bool {
        let mut changed = false;
        if date != self.date {
            self.base = draw_base(&self.helvetica, &date);
            self.date = date;
            changed = true;
        }
        for (tile, &digit) in self.tiles.iter_mut().zip(digits.iter()) {
            if tile.shown != digit || first {
                *tile = Tile { shown: digit, from: if first { digit } else { tile.shown }, started: if first { None } else { Some(now) } };
                changed = true;
            }
        }
        changed
    }

    /// Is a tile still flipping?
    pub fn moving(&self, now: Instant) -> bool {
        self.tiles.iter().any(|t| t.started.is_some_and(|s| now.duration_since(s).as_secs_f32() < 2.0 * FLAP_SECS))
    }

    /// Draw the clock as it looks at `now`.
    pub fn draw(&mut self, now: Instant) {
        self.frame.data_mut().copy_from_slice(self.base.data());
        for (i, tile) in self.tiles.iter().enumerate() {
            let (left, top) = (tile_left(i), ROW_TOP);
            let t = tile.started.map_or(f32::MAX, |s| now.duration_since(s).as_secs_f32());
            let (new, old) = (tile.shown as usize, tile.from as usize);
            let done = t >= 2.0 * FLAP_SECS;
            // The still top already shows the new digit, so the falling flap uncovers it; the still bottom keeps the old one
            // until the new flap lands on it.
            let at = |pixmap: &mut Pixmap, half: &Pixmap, y: f32| {
                pixmap.draw_pixmap(left as i32, y as i32, half.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
            };
            at(&mut self.frame, &self.tops[new], top);
            at(&mut self.frame, &self.bottoms[if done { new } else { old }], top + HALF_H as f32);
            if !done {
                if t < FLAP_SECS {
                    draw_flap(&mut self.frame, &self.tops[old], left, top, true, 90.0 * ease_in(t / FLAP_SECS));
                } else {
                    draw_flap(&mut self.frame, &self.bottoms[new], left, top, false, 90.0 * (1.0 - ease_out((t - FLAP_SECS) / FLAP_SECS)));
                }
            }
            // The seam across the middle of the tile, over everything.
            let mut seam = Paint::default();
            seam.set_color(color(SEAM));
            if let Some(rect) = Rect::from_xywh(left, top + HALF_H as f32 - SEAM_H / 2.0, TILE_W as f32, SEAM_H) {
                self.frame.fill_rect(rect, &seam, Transform::identity(), None);
            }
        }
    }
}

pub fn now_digits() -> ([u8; 6], String) {
    let t = Local::now();
    let (h, m, s) = (t.hour() as u8, t.minute() as u8, t.second() as u8);
    let date = format!("{} {} {}", t.format("%A"), t.day(), t.format("%B")).to_uppercase();
    ([h / 10, h % 10, m / 10, m % 10, s / 10, s % 10], date)
}
