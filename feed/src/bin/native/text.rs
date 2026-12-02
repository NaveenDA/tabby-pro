//! Text, drawn the way Chrome lays out the page: the Mac's own fonts, CSS line boxes, letter spacing, and "…" when a line is
//! too long. Glyphs come from swash, which also handles SF Mono's weight axis, and are kept once drawn.

use std::collections::HashMap;

use swash::scale::{Render, ScaleContext, Source};
use swash::zeno::{Format, Vector};
use swash::FontRef;

use crate::gfx::{Canvas, Rgba};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Face {
    /// The page's ui-monospace. Headless Chrome cannot resolve that name or SFMono-Regular, so it falls to Menlo: Menlo it is.
    /// A weight of 600 or more takes Menlo Bold, as Chrome does.
    Mono,
    MonoBold,
    /// "DIN Alternate": bold only.
    Din,
    /// "Helvetica Neue", regular weight.
    Helvetica,
    /// "Helvetica Neue" Medium.
    HelveticaMedium,
    /// "Helvetica Neue" Bold.
    HelveticaBold,
}

/// How a piece of text looks. `weight` matters only for SF Mono.
#[derive(Clone, Copy, Debug)]
pub struct Style {
    pub face: Face,
    pub weight: f32,
    pub px: f32,
    pub spacing: f32,
    pub color: Rgba,
}

impl Style {
    pub fn mono(px: f32, color: Rgba) -> Self {
        Style { face: Face::Mono, weight: 400.0, px, spacing: 0.0, color }
    }
    pub fn din(px: f32, color: Rgba) -> Self {
        Style { face: Face::Din, weight: 700.0, px, spacing: 0.0, color }
    }
    pub fn bold(mut self) -> Self {
        self.weight = 700.0;
        self
    }
    pub fn weight(mut self, w: f32) -> Self {
        self.weight = w;
        self
    }
    pub fn spacing(mut self, s: f32) -> Self {
        self.spacing = s;
        self
    }
    pub fn color(mut self, c: Rgba) -> Self {
        self.color = c;
        self
    }
}

fn face_of(style: &Style) -> Face {
    if style.face == Face::Mono && style.weight >= 600.0 { Face::MonoBold } else { style.face }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

struct Font {
    font: FontRef<'static>,
    variable: bool,
}

#[derive(PartialEq, Eq, Hash)]
struct GlyphKey {
    face: Face,
    weight: u16,
    px: u32,
    glyph: u16,
    sub: u8,
}

struct Glyph {
    left: i32,
    top: i32,
    width: u32,
    height: u32,
    alpha: Vec<u8>,
}

pub struct Text {
    fonts: HashMap<Face, Font>,
    context: ScaleContext,
    cache: HashMap<GlyphKey, Glyph>,
}

const MONO: &str = "/System/Library/Fonts/Menlo.ttc";
const DIN: &str = "/System/Library/Fonts/Supplemental/DIN Alternate Bold.ttf";
const HELVETICA_NEUE: &str = "/System/Library/Fonts/HelveticaNeue.ttc";

fn load(path: &str, index: usize) -> FontRef<'static> {
    let bytes: &'static [u8] = Box::leak(std::fs::read(path).unwrap_or_else(|e| panic!("{path}: {e}")).into_boxed_slice());
    FontRef::from_index(bytes, index).unwrap_or_else(|| panic!("{path}: no face {index}"))
}

impl Text {
    pub fn new() -> Self {
        let mut fonts = HashMap::new();
        fonts.insert(Face::Mono, Font { font: load(MONO, 0), variable: false });
        fonts.insert(Face::MonoBold, Font { font: load(MONO, 1), variable: false });
        fonts.insert(Face::Din, Font { font: load(DIN, 0), variable: false });
        fonts.insert(Face::Helvetica, Font { font: load(HELVETICA_NEUE, 0), variable: false });
        fonts.insert(Face::HelveticaMedium, Font { font: load(HELVETICA_NEUE, 10), variable: false });
        fonts.insert(Face::HelveticaBold, Font { font: load(HELVETICA_NEUE, 1), variable: false });
        Text { fonts, context: ScaleContext::new(), cache: HashMap::new() }
    }

    fn coords(&self, face: Face, weight: f32) -> Vec<i16> {
        let f = &self.fonts[&face];
        if !f.variable {
            return Vec::new();
        }
        f.font.variations().normalized_coords([("wght", weight)]).collect()
    }

    /// Ascent and descent in pixels (hhea, as Chrome on a Mac uses them), and the line gap.
    pub fn metrics(&self, style: &Style) -> (f32, f32, f32) {
        let face = face_of(style);
        let coords = self.coords(face, style.weight);
        let m = self.fonts[&face].font.metrics(&coords).scale(style.px);
        (m.ascent, m.descent, m.leading)
    }

    /// Where the baseline sits below the top of a CSS line box of `line` pixels (None: line-height normal).
    pub fn baseline(&self, style: &Style, line: Option<f32>) -> f32 {
        let (ascent, descent, gap) = self.metrics(style);
        let line = line.unwrap_or(ascent + descent + gap);
        (line - (ascent + descent)) / 2.0 + ascent
    }

    /// The height of line-height normal.
    pub fn normal_line(&self, style: &Style) -> f32 {
        let (ascent, descent, gap) = self.metrics(style);
        ascent + descent + gap
    }

    fn advances(&self, style: &Style, text: &str) -> Vec<(u16, f32)> {
        let face = face_of(style);
        let f = &self.fonts[&face].font;
        let coords = self.coords(face, style.weight);
        let gm = f.glyph_metrics(&coords).scale(style.px);
        let charmap = f.charmap();
        text.chars()
            .map(|c| {
                let mut gid = charmap.map(c);
                if gid == 0 {
                    // A character the font lacks (an arrow, a dash): try SF Mono's, then fall back to a space.
                    gid = charmap.map(' ');
                }
                (gid, gm.advance_width(gid) + style.spacing)
            })
            .collect()
    }

    /// Width of a line, letter spacing included (CSS adds it after every letter, the last one too).
    pub fn width(&self, style: &Style, text: &str) -> f32 {
        self.advances(style, text).iter().map(|(_, a)| a).sum()
    }

    /// The text cut to `max` pixels with "…" at the end, as CSS text-overflow: ellipsis does.
    pub fn fit(&self, style: &Style, text: &str, max: f32) -> String {
        if self.width(style, text) <= max {
            return text.to_string();
        }
        let dots = self.width(style, "…");
        let mut out = String::new();
        let mut used = 0.0;
        for (c, (_, a)) in text.chars().zip(self.advances(style, text)) {
            if used + a + dots > max {
                break;
            }
            used += a;
            out.push(c);
        }
        format!("{}…", out.trim_end())
    }

    /// Draw one line with its baseline at `baseline`. `x` is the left, centre or right edge, by `align`. Returns the width.
    pub fn draw(&mut self, canvas: &mut Canvas, style: &Style, x: f32, baseline: f32, text: &str, align: Align) -> f32 {
        let glyphs = self.advances(style, text);
        let width: f32 = glyphs.iter().map(|(_, a)| a).sum();
        let mut pen = match align {
            Align::Left => x,
            Align::Center => x - width / 2.0,
            Align::Right => x - width,
        };
        let face = face_of(style);
        let coords = self.coords(face, style.weight);
        for (gid, advance) in glyphs {
            let whole = pen.floor();
            let sub = ((pen - whole) * 4.0).round() as u8 % 4;
            let key = GlyphKey { face, weight: style.weight as u16, px: (style.px * 64.0) as u32, glyph: gid, sub };
            let font = self.fonts[&face].font;
            let context = &mut self.context;
            let g = self.cache.entry(key).or_insert_with(|| {
                let mut scaler = context.builder(font).size(style.px).hint(false).normalized_coords(coords.iter()).build();
                let image = Render::new(&[Source::Outline])
                    .format(Format::Alpha)
                    .offset(Vector::new(sub as f32 / 4.0, 0.0))
                    .render(&mut scaler, gid);
                match image {
                    Some(img) => Glyph {
                        left: img.placement.left,
                        top: img.placement.top,
                        width: img.placement.width,
                        height: img.placement.height,
                        alpha: img.data,
                    },
                    None => Glyph { left: 0, top: 0, width: 0, height: 0, alpha: Vec::new() },
                }
            });
            canvas.blend_alpha(
                whole as i32 + g.left,
                baseline.round() as i32 - g.top,
                g.width,
                g.height,
                &g.alpha,
                style.color,
            );
            pen += advance;
        }
        width
    }

    /// Draw a line whose CSS line box starts at `top` (line-height `line`, or normal).
    pub fn draw_box(&mut self, canvas: &mut Canvas, style: &Style, x: f32, top: f32, line: Option<f32>, text: &str, align: Align) -> f32 {
        let baseline = top + self.baseline(style, line);
        self.draw(canvas, style, x, baseline, text, align)
    }

    /// Words wrapped to `max` pixels, at most `lines` lines; the last one ends in "…" when text is left over.
    pub fn wrap(&self, style: &Style, text: &str, max: f32, lines: usize) -> Vec<String> {
        let words: Vec<&str> = text.split_whitespace().collect();
        let mut out: Vec<String> = Vec::new();
        let mut current = String::new();
        for (i, word) in words.iter().enumerate() {
            let candidate = if current.is_empty() { word.to_string() } else { format!("{current} {word}") };
            if current.is_empty() || self.width(style, &candidate) <= max {
                current = candidate;
                continue;
            }
            out.push(std::mem::take(&mut current));
            if out.len() == lines {
                // Text left over: the last line takes the rest and is cut with "…".
                let last = out.pop().unwrap_or_default();
                out.push(self.fit(style, &format!("{last} {}", words[i..].join(" ")), max));
                return out;
            }
            current = word.to_string();
        }
        if !current.is_empty() {
            out.push(current);
        }
        out.into_iter().map(|l| self.fit(style, &l, max)).collect()
    }
}
