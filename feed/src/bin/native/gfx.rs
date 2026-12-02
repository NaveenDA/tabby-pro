//! Drawing: a canvas over tiny-skia with the few things the page uses (rounded boxes, rings, dashed lines, arcs, gradients),
//! CSS-style glows (a blurred copy of a shape under it), blur for the private mode, and images.

use tiny_skia::{
    Color, FillRule, GradientStop, LineCap, LinearGradient, Paint, PathBuilder, Pixmap, PixmapPaint, Point, Rect, SpreadMode, Stroke,
    StrokeDash, Transform,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const fn hex(v: u32) -> Self {
        Rgba { r: ((v >> 16) & 255) as f32 / 255.0, g: ((v >> 8) & 255) as f32 / 255.0, b: (v & 255) as f32 / 255.0, a: 1.0 }
    }
    pub const fn rgba(r: u8, g: u8, b: u8, a: f32) -> Self {
        Rgba { r: r as f32 / 255.0, g: g as f32 / 255.0, b: b as f32 / 255.0, a }
    }
    pub fn alpha(self, a: f32) -> Self {
        Rgba { a: self.a * a, ..self }
    }
    /// "#rrggbb" or "#rgb", as config.local.json writes colours.
    pub fn parse(s: &str) -> Option<Self> {
        let h = s.trim().trim_start_matches('#');
        match h.len() {
            6 => u32::from_str_radix(h, 16).ok().map(Rgba::hex),
            3 => {
                let v = u32::from_str_radix(h, 16).ok()?;
                let (r, g, b) = ((v >> 8) & 15, (v >> 4) & 15, v & 15);
                Some(Rgba::hex((r * 17) << 16 | (g * 17) << 8 | b * 17))
            }
            _ => None,
        }
    }
    fn skia(self) -> Color {
        Color::from_rgba(self.r.clamp(0.0, 1.0), self.g.clamp(0.0, 1.0), self.b.clamp(0.0, 1.0), self.a.clamp(0.0, 1.0)).unwrap_or(Color::BLACK)
    }
}

pub struct Canvas {
    pub pm: Pixmap,
    /// Added to every coordinate: a layer for a glow is a small canvas placed somewhere on the screen.
    ox: f32,
    oy: f32,
}

fn paint(c: Rgba) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(c.skia());
    p.anti_alias = true;
    p
}

pub fn rrect_path(x: f32, y: f32, w: f32, h: f32, r: [f32; 4]) -> Option<tiny_skia::Path> {
    // Corners: top left, top right, bottom right, bottom left. 0.5523 places a quarter circle's handles.
    let k = 0.5523;
    let max = (w / 2.0).min(h / 2.0);
    let [tl, tr, br, bl] = r.map(|v| v.min(max).max(0.0));
    let mut pb = PathBuilder::new();
    pb.move_to(x + tl, y);
    pb.line_to(x + w - tr, y);
    pb.cubic_to(x + w - tr + tr * k, y, x + w, y + tr - tr * k, x + w, y + tr);
    pb.line_to(x + w, y + h - br);
    pb.cubic_to(x + w, y + h - br + br * k, x + w - br + br * k, y + h, x + w - br, y + h);
    pb.line_to(x + bl, y + h);
    pb.cubic_to(x + bl - bl * k, y + h, x, y + h - bl + bl * k, x, y + h - bl);
    pb.line_to(x, y + tl);
    pb.cubic_to(x, y + tl - tl * k, x + tl - tl * k, y, x + tl, y);
    pb.close();
    pb.finish()
}

impl Canvas {
    pub fn new(w: u32, h: u32) -> Self {
        Canvas { pm: Pixmap::new(w, h).expect("canvas size"), ox: 0.0, oy: 0.0 }
    }

    /// A clear layer covering (x, y, w, h) of the screen, drawn on in screen coordinates.
    pub fn layer(x: f32, y: f32, w: u32, h: u32) -> Self {
        Canvas { pm: Pixmap::new(w.max(1), h.max(1)).expect("layer size"), ox: -x, oy: -y }
    }

    fn t(&self) -> Transform {
        Transform::from_translate(self.ox, self.oy)
    }

    pub fn width(&self) -> u32 {
        self.pm.width()
    }

    pub fn height(&self) -> u32 {
        self.pm.height()
    }

    pub fn fill(&mut self, c: Rgba) {
        self.pm.fill(c.skia());
    }

    pub fn copy_from(&mut self, other: &Canvas) {
        self.pm.data_mut().copy_from_slice(other.pm.data());
    }

    pub fn fill_rect(&mut self, x: f32, y: f32, w: f32, h: f32, c: Rgba) {
        if let Some(r) = Rect::from_xywh(x, y, w, h) {
            let t = self.t();
            self.pm.fill_rect(r, &paint(c), t, None);
        }
    }

    pub fn fill_rrect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Rgba) {
        self.fill_rrect4(x, y, w, h, [r; 4], c);
    }

    pub fn fill_rrect4(&mut self, x: f32, y: f32, w: f32, h: f32, r: [f32; 4], c: Rgba) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        if let Some(path) = rrect_path(x, y, w, h, r) {
            let t = self.t();
            self.pm.fill_path(&path, &paint(c), FillRule::Winding, t, None);
        }
    }

    /// A rounded box with a gradient from `from` to `to`, left to right (horizontal) or top to bottom.
    pub fn fill_rrect_gradient(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, from: Rgba, to: Rgba, horizontal: bool) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let end = if horizontal { Point::from_xy(x + w, y) } else { Point::from_xy(x, y + h) };
        let Some(shader) = LinearGradient::new(
            Point::from_xy(x, y),
            end,
            vec![GradientStop::new(0.0, from.skia()), GradientStop::new(1.0, to.skia())],
            SpreadMode::Pad,
            Transform::identity(),
        ) else {
            return self.fill_rrect(x, y, w, h, r, from);
        };
        if let Some(path) = rrect_path(x, y, w, h, [r; 4]) {
            let p = Paint { shader, anti_alias: true, ..Default::default() };
            let t = self.t();
            self.pm.fill_path(&path, &p, FillRule::Winding, t, None);
        }
    }

    pub fn circle(&mut self, cx: f32, cy: f32, r: f32, c: Rgba) {
        if let Some(path) = PathBuilder::from_circle(cx, cy, r.max(0.1)) {
            let t = self.t();
            self.pm.fill_path(&path, &paint(c), FillRule::Winding, t, None);
        }
    }

    fn stroke_path(&mut self, path: &tiny_skia::Path, width: f32, c: Rgba, dash: Option<(f32, f32)>, round: bool) {
        let mut stroke = Stroke { width, ..Default::default() };
        if round {
            stroke.line_cap = LineCap::Round;
        }
        if let Some((on, off)) = dash {
            stroke.dash = StrokeDash::new(vec![on, off], 0.0);
        }
        let t = self.t();
        self.pm.stroke_path(path, &paint(c), &stroke, t, None);
    }

    /// The outline of a rounded box.
    pub fn ring_rrect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, width: f32, c: Rgba) {
        if let Some(path) = rrect_path(x, y, w, h, [r; 4]) {
            self.stroke_path(&path, width, c, None, false);
        }
    }

    pub fn ring(&mut self, cx: f32, cy: f32, r: f32, width: f32, c: Rgba, dash: Option<(f32, f32)>) {
        if let Some(path) = PathBuilder::from_circle(cx, cy, r.max(0.1)) {
            self.stroke_path(&path, width, c, dash, false);
        }
    }

    pub fn line(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, width: f32, c: Rgba) {
        self.polyline(&[(x1, y1), (x2, y2)], width, c, None, false);
    }

    pub fn line_round(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, width: f32, c: Rgba) {
        self.polyline(&[(x1, y1), (x2, y2)], width, c, None, true);
    }

    pub fn polyline(&mut self, points: &[(f32, f32)], width: f32, c: Rgba, dash: Option<(f32, f32)>, round: bool) {
        let mut pb = PathBuilder::new();
        for (i, &(x, y)) in points.iter().enumerate() {
            if i == 0 { pb.move_to(x, y) } else { pb.line_to(x, y) }
        }
        if let Some(path) = pb.finish() {
            self.stroke_path(&path, width, c, dash, round);
        }
    }

    pub fn polygon(&mut self, points: &[(f32, f32)], c: Rgba) {
        let mut pb = PathBuilder::new();
        for (i, &(x, y)) in points.iter().enumerate() {
            if i == 0 { pb.move_to(x, y) } else { pb.line_to(x, y) }
        }
        pb.close();
        if let Some(path) = pb.finish() {
            let t = self.t();
            self.pm.fill_path(&path, &paint(c), FillRule::Winding, t, None);
        }
    }

    /// A polygon filled with diagonal stripes: `c` with `dark` bands over it (the striped "in review" segments).
    pub fn polygon_striped(&mut self, points: &[(f32, f32)], c: Rgba, dark: Rgba, period: f32) {
        self.polygon(points, c);
        let (minx, maxx) = points.iter().fold((f32::MAX, f32::MIN), |(a, b), p| (a.min(p.0), b.max(p.0)));
        let (miny, maxy) = points.iter().fold((f32::MAX, f32::MIN), |(a, b), p| (a.min(p.1), b.max(p.1)));
        let mut mask = Canvas::layer(minx.floor(), miny.floor(), (maxx - minx).ceil() as u32 + 2, (maxy - miny).ceil() as u32 + 2);
        mask.polygon(points, Rgba::hex(0xffffff));
        let (lx, ly) = (minx.floor() as i32, miny.floor() as i32);
        let (w, h) = (mask.pm.width() as i32, mask.pm.height() as i32);
        let alpha: Vec<u8> = (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .map(|(x, y)| {
                // 45 degree bands, half the period wide.
                let d = ((x + lx + y + ly) as f32 / std::f32::consts::SQRT_2).rem_euclid(period);
                if d < period / 2.0 { 255 } else { 0 }
            })
            .zip(mask.pm.data().chunks_exact(4).map(|p| p[3]))
            .map(|(band, shape)| ((band as u32 * shape as u32) / 255) as u8)
            .collect();
        self.blend_alpha(lx, ly, w as u32, h as u32, &alpha, dark);
    }

    /// An arc from angle `a` to `b` in degrees, clockwise from three o'clock (SVG's convention).
    pub fn arc(&mut self, cx: f32, cy: f32, r: f32, a: f32, b: f32, width: f32, c: Rgba) {
        let steps = (((b - a).abs() / 4.0).ceil() as usize).max(2);
        let pts: Vec<(f32, f32)> = (0..=steps)
            .map(|i| {
                let d = (a + (b - a) * i as f32 / steps as f32).to_radians();
                (cx + r * d.cos(), cy + r * d.sin())
            })
            .collect();
        self.polyline(&pts, width, c, None, false);
    }

    /// Paint a coverage mask in one colour at (x, y): text glyphs and blurred glows.
    pub fn blend_alpha(&mut self, x: i32, y: i32, w: u32, h: u32, alpha: &[u8], c: Rgba) {
        let (x, y) = (x + self.ox as i32, y + self.oy as i32);
        let (cw, ch) = (self.pm.width() as i32, self.pm.height() as i32);
        let data = self.pm.data_mut();
        let (sr, sg, sb) = (c.r * 255.0, c.g * 255.0, c.b * 255.0);
        for gy in 0..h as i32 {
            let py = y + gy;
            if py < 0 || py >= ch {
                continue;
            }
            for gx in 0..w as i32 {
                let px = x + gx;
                if px < 0 || px >= cw {
                    continue;
                }
                let a = alpha[(gy * w as i32 + gx) as usize] as f32 / 255.0 * c.a;
                if a <= 0.0 {
                    continue;
                }
                let i = ((py * cw + px) * 4) as usize;
                // Premultiplied: source over.
                data[i] = (sr * a + data[i] as f32 * (1.0 - a)).round() as u8;
                data[i + 1] = (sg * a + data[i + 1] as f32 * (1.0 - a)).round() as u8;
                data[i + 2] = (sb * a + data[i + 2] as f32 * (1.0 - a)).round() as u8;
                data[i + 3] = (255.0 * a + data[i + 3] as f32 * (1.0 - a)).round() as u8;
            }
        }
    }

    /// A CSS glow (box-shadow 0 0 `blur`px, or text-shadow): `draw` paints the shape in screen coordinates on a layer
    /// around (x, y, w, h); its blurred shape is painted here in `c`. Draw the shape itself afterwards.
    pub fn glow(&mut self, x: f32, y: f32, w: f32, h: f32, blur: f32, c: Rgba, draw: impl FnOnce(&mut Canvas)) {
        let pad = (blur * 1.5).ceil();
        let (lx, ly) = ((x - pad).floor(), (y - pad).floor());
        let (lw, lh) = ((w + 2.0 * pad).ceil() as u32 + 1, (h + 2.0 * pad).ceil() as u32 + 1);
        let mut layer = Canvas::layer(lx, ly, lw, lh);
        draw(&mut layer);
        let mut alpha: Vec<f32> = layer.pm.data().chunks_exact(4).map(|p| p[3] as f32).collect();
        gaussian(&mut alpha, lw as usize, lh as usize, blur / 2.0);
        let bytes: Vec<u8> = alpha.iter().map(|v| v.round().clamp(0.0, 255.0) as u8).collect();
        self.blend_alpha(lx as i32, ly as i32, lw, lh, &bytes, c);
    }

    /// Blur a region in place (CSS filter: blur), for words hidden in the private mode.
    pub fn blur_region(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32) {
        let (cw, ch) = (self.pm.width() as i32, self.pm.height() as i32);
        let x0 = ((x + self.ox).floor() as i32).clamp(0, cw);
        let y0 = ((y + self.oy).floor() as i32).clamp(0, ch);
        let x1 = ((x + self.ox + w).ceil() as i32).clamp(0, cw);
        let y1 = ((y + self.oy + h).ceil() as i32).clamp(0, ch);
        let (rw, rh) = ((x1 - x0) as usize, (y1 - y0) as usize);
        if rw == 0 || rh == 0 {
            return;
        }
        let data = self.pm.data_mut();
        // Colour only: the screen is opaque, and a blurred alpha would brighten the edges when the picture is un-premultiplied.
        for c in 0..3 {
            let mut plane: Vec<f32> =
                (0..rh).flat_map(|yy| (0..rw).map(move |xx| (xx, yy))).map(|(xx, yy)| data[(((y0 as usize + yy) * cw as usize) + x0 as usize + xx) * 4 + c] as f32).collect();
            gaussian(&mut plane, rw, rh, radius);
            for yy in 0..rh {
                for xx in 0..rw {
                    data[(((y0 as usize + yy) * cw as usize) + x0 as usize + xx) * 4 + c] = plane[yy * rw + xx].round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    }

    /// Draw a premultiplied RGBA image at (x, y), scaled to (w, h), with an opacity.
    pub fn image(&mut self, img: &Pixmap, x: f32, y: f32, w: f32, h: f32, opacity: f32) {
        let sx = w / img.width() as f32;
        let sy = h / img.height() as f32;
        let t = Transform::from_row(sx, 0.0, 0.0, sy, x + self.ox, y + self.oy);
        let p = PixmapPaint { opacity: opacity.clamp(0.0, 1.0), quality: tiny_skia::FilterQuality::Bilinear, ..Default::default() };
        self.pm.draw_pixmap(0, 0, img.as_ref(), &p, t, None);
    }

    /// Paint `c` through an image's alpha (the pet: its frames are masks that take the colour of its state).
    /// `transform` acts in the image's own box (0..w, 0..h) before it is placed, for a squash or a tilt.
    pub fn mask_image(&mut self, img: &Pixmap, x: f32, y: f32, w: f32, h: f32, c: Rgba, flip: bool, transform: Transform) {
        let pad = (w.max(h) / 2.0).ceil();
        let (lx, ly) = ((x - pad).floor(), (y - pad).floor());
        let (lw, lh) = ((w + 2.0 * pad).ceil() as u32 + 1, (h + 2.0 * pad).ceil() as u32 + 1);
        let mut t = Transform::from_scale(w / img.width() as f32, h / img.height() as f32);
        if flip {
            t = t.post_concat(Transform::from_row(-1.0, 0.0, 0.0, 1.0, w, 0.0));
        }
        t = t.post_concat(transform).post_translate(x - lx, y - ly);
        // The image as a shader over a small layer, then its alpha painted here in `c`.
        let mut layer = Pixmap::new(lw, lh).expect("mask layer");
        let pattern = tiny_skia::Pattern::new(img.as_ref(), SpreadMode::Pad, tiny_skia::FilterQuality::Bilinear, 1.0, t);
        if let Some(rect) = Rect::from_xywh(0.0, 0.0, lw as f32, lh as f32) {
            let p = Paint { shader: pattern, anti_alias: true, ..Default::default() };
            layer.fill_rect(rect, &p, Transform::identity(), None);
        }
        let alpha: Vec<u8> = layer.data().chunks_exact(4).map(|p| p[3]).collect();
        self.blend_alpha(lx as i32, ly as i32, lw, lh, &alpha, c);
    }

    /// Mix another picture over this one: `t` = 0 keeps this, 1 gives the other (a view fading in).
    pub fn mix(&mut self, other: &Canvas, t: f32) {
        let t = t.clamp(0.0, 1.0);
        if t <= 0.0 {
            return;
        }
        let k = (t * 256.0) as u32;
        for (d, s) in self.pm.data_mut().iter_mut().zip(other.pm.data()) {
            *d = ((*d as u32 * (256 - k) + *s as u32 * k) >> 8) as u8;
        }
    }

    /// The picture as RGB bytes, for the JPEG encoder.
    pub fn rgb(&self, out: &mut Vec<u8>) {
        out.clear();
        for p in self.pm.data().chunks_exact(4) {
            out.extend_from_slice(&p[..3]);
        }
    }
}

/// Gaussian blur by three box blurs, each way.
fn gaussian(plane: &mut [f32], w: usize, h: usize, sigma: f32) {
    if sigma < 0.5 || w == 0 || h == 0 {
        return;
    }
    // Box widths for three passes that approximate a gaussian of this sigma.
    let ideal = (12.0 * sigma * sigma / 3.0 + 1.0).sqrt();
    let mut wl = ideal.floor() as i32;
    if wl % 2 == 0 {
        wl -= 1;
    }
    let wu = wl + 2;
    let m = ((12.0 * sigma * sigma - 3.0 * (wl * wl) as f32 - 12.0 * wl as f32 - 9.0) / (-4.0 * wl as f32 - 4.0)).round() as i32;
    let mut tmp = vec![0f32; plane.len()];
    for pass in 0..3 {
        let r = (((if pass < m { wl } else { wu }) - 1) / 2) as usize;
        box_pass(plane, &mut tmp, w, h, r, true);
        box_pass(&tmp, plane, w, h, r, false);
    }
}

fn box_pass(src: &[f32], dst: &mut [f32], w: usize, h: usize, r: usize, horizontal: bool) {
    let (lines, len) = if horizontal { (h, w) } else { (w, h) };
    let at = |line: usize, i: usize| if horizontal { line * w + i } else { i * w + line };
    let scale = 1.0 / (2 * r + 1) as f32;
    for line in 0..lines {
        let mut acc = 0f32;
        // Outside the plane counts as clear.
        for i in 0..=r.min(len - 1) {
            acc += src[at(line, i)];
        }
        for i in 0..len {
            dst[at(line, i)] = acc * scale;
            let add = i + r + 1;
            if add < len {
                acc += src[at(line, add)];
            }
            if i >= r {
                acc -= src[at(line, i - r)];
            }
        }
    }
}

/// Read a PNG into a premultiplied pixmap.
pub fn load_png(path: &str) -> Option<Pixmap> {
    Pixmap::load_png(path).ok()
}

/// Draw a small SVG (an icon) at `w` x `h`.
pub fn svg_icon(svg: &str, w: u32, h: u32) -> Option<Pixmap> {
    let tree = resvg::usvg::Tree::from_str(svg, &resvg::usvg::Options::default()).ok()?;
    let mut pm = Pixmap::new(w, h)?;
    let size = tree.size();
    resvg::render(&tree, Transform::from_scale(w as f32 / size.width(), h as f32 / size.height()), &mut pm.as_mut());
    Some(pm)
}
