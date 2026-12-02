//! The pet on the bottom rule: five frames of the RunCat365 cat (Apache 2.0, see NOTICE) used as masks, so it takes the
//! colour of its state. While a session works it runs the rule, faster when the Mac is busier; a question or a failure
//! stops it to jump or wobble; otherwise it walks home past the right edge.

use tiny_skia::{Pixmap, Transform};

use crate::gfx::{load_png, Canvas};
use crate::look::*;
use crate::state::Kind;
use crate::text::{Align, Style, Text};

const HOME: f32 = 1930.0;
const RIGHT: f32 = 1872.0;
const LEFT: f32 = 0.0;
const TOP: f32 = 397.0;

pub struct Pet {
    frames: Vec<Pixmap>,
    x: f32,
    dir: f32,
    clock: f32,
    work_at: f64,
    pub mood: Kind,
    moving: bool,
    frame: usize,
}

impl Pet {
    pub fn load(dir: &std::path::Path) -> Pet {
        let frames = (0..5).filter_map(|i| load_png(&dir.join(format!("cat_{i}.png")).to_string_lossy())).collect();
        Pet { frames, x: HOME, dir: -1.0, clock: 0.0, work_at: 0.0, mood: Kind::Idle, moving: false, frame: 4 }
    }

    /// Move on by `dt` seconds. `busiest` is the busiest state of all sessions; `cpu` the Mac's CPU in percent.
    pub fn step(&mut self, busiest: Kind, now_ms: f64, dt: f32, cpu: f32) {
        // Claude pauses a few seconds between tool calls: the pet keeps walking through a pause of up to 5 seconds.
        if busiest == Kind::Work {
            self.work_at = now_ms;
        }
        let calm = !matches!(busiest, Kind::Work | Kind::Ask | Kind::Error);
        self.mood = if calm && now_ms - self.work_at < 5000.0 { Kind::Work } else { busiest };
        let dt = dt.min(0.1);
        let mut moving = false;
        if self.mood == Kind::Work {
            if self.x > RIGHT {
                self.dir = -1.0;
            } else if self.dir.abs() != 1.0 {
                self.dir = 1.0;
            }
            self.x += (35.0 + 1.85 * cpu) * self.dir * dt;
            if self.x > RIGHT && self.dir == 1.0 {
                self.x = RIGHT;
                self.dir = -1.0;
            }
            if self.x <= LEFT {
                self.x = LEFT;
                self.dir = 1.0;
            }
            moving = true;
        } else if self.mood != Kind::Ask && self.mood != Kind::Error {
            let d = HOME - self.x;
            if d.abs() > 1.0 {
                self.dir = d.signum();
                self.x += self.dir * d.abs().min(90.0 * dt);
                moving = true;
            }
        } else if self.x > RIGHT {
            // A question while he is out of sight: he walks in first, then jumps.
            self.dir = -1.0;
            self.x = RIGHT.max(self.x - 90.0 * dt);
            moving = true;
        }
        self.moving = moving;
        self.frame = if moving {
            self.clock += dt;
            let cycle = if self.mood == Kind::Work { 0.9 - 0.0065 * cpu } else { 0.5 };
            ((self.clock / (cycle / 5.0)) as usize) % 5
        } else {
            match self.mood {
                Kind::Ask => 1,
                Kind::Error => 3,
                Kind::Done => 0,
                _ => 4,
            }
        };
    }

    /// Is anything about the pet changing (walking or one of its loops)? Out of sight at home it is still.
    pub fn animated(&self) -> bool {
        !self.gone()
    }

    fn gone(&self) -> bool {
        !self.moving && self.x >= HOME - 1.0 && self.mood != Kind::Ask && self.mood != Kind::Error
    }

    pub fn draw(&self, c: &mut Canvas, text: &mut Text, secs: f64) {
        if self.gone() || self.frames.is_empty() {
            return;
        }
        let img = &self.frames[self.frame.min(self.frames.len() - 1)];
        let t = secs as f32;
        let (colour, alpha, transform) = match (self.mood, self.moving) {
            (_, true) if self.mood != Kind::Ask && self.mood != Kind::Error => (BLUE, 0.5, Transform::identity()),
            (Kind::Ask, _) => {
                // jump: up 16 px at 40% of 0.7 s, ease-out.
                let p = (t % 0.7) / 0.7;
                let k = if p < 0.4 { ease_out(p / 0.4) } else { 1.0 - ease_out((p - 0.4) / 0.6) };
                (AMBER, 0.85, Transform::from_translate(0.0, -16.0 * k))
            }
            (Kind::Error, _) => {
                let p = (t % 0.5) / 0.5;
                let deg = -4.0 + 8.0 * if p < 0.5 { ease_in_out(p * 2.0) } else { 1.0 - ease_in_out((p - 0.5) * 2.0) };
                (RED, 0.5, Transform::from_rotate_at(deg, 24.0, 24.0))
            }
            (Kind::Idle, _) => {
                // breathe: a 4% stretch from the feet, every 4 seconds.
                let p = (t % 4.0) / 4.0;
                let k = if p < 0.5 { ease_in_out(p * 2.0) } else { 1.0 - ease_in_out((p - 0.5) * 2.0) };
                (BLUE, 0.6, Transform::from_row(1.0, 0.0, 0.0, 1.0 + 0.04 * k, 0.0, -48.0 * 0.04 * k))
            }
            _ => (BLUE, 0.5, Transform::identity()),
        };
        c.mask_image(img, self.x, TOP, 48.0, 48.0, colour.alpha(alpha), self.dir < 0.0, transform);
        // The bubble: "z z" drifting up while asleep, "!" for a question, "?" for a failure.
        let bubble = Style::mono(15.0, AMBER).bold();
        let (bx, by) = (self.x + 38.0, TOP - 12.0);
        match self.mood {
            Kind::Idle if !self.moving => {
                let p = (t % 3.2) / 3.2;
                let a = if p < 0.3 { 0.8 * p / 0.3 } else { 0.8 * (1.0 - (p - 0.3) / 0.7) };
                let (dx, dy) = (10.0 * p, 6.0 - 16.0 * p);
                text.draw_box(c, &bubble.color(FAINT.alpha(a * 0.7)), bx + dx, by + dy, Some(15.0), "z z", Align::Left);
            }
            Kind::Ask => {
                text.draw_box(c, &bubble.color(AMBER.alpha(pulse(secs, 0.7))), bx, by, Some(15.0), "!", Align::Left);
            }
            Kind::Error => {
                text.draw_box(c, &bubble.color(RED), bx, by, Some(15.0), "?", Align::Left);
            }
            _ => {}
        }
    }
}
