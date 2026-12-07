//! Which view is up. Most of the time the board. Every viewEvery seconds one extra view comes up for
//! viewFor seconds, in turn, skipping any with nothing to show. A waiting question always brings the board back. A locked
//! Mac shows the flip clock. A meeting alert beats everything. With no session open, the screen rests on a home view.
//! Times are in milliseconds; the host calls `tick` often.

use std::collections::HashSet;

use crate::views::Event;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum View {
    Dial,
    Flip,
    Review,
    Sprint,
    Calendar,
    Meet,
    Top3,
    Usage,
    Uptime,
}

impl View {
    pub fn parse(s: &str) -> Option<View> {
        match s {
            "dial" => Some(View::Dial),
            "flip" => Some(View::Flip),
            "review" => Some(View::Review),
            "sprint" => Some(View::Sprint),
            "calendar" => Some(View::Calendar),
            "meet" => Some(View::Meet),
            "top3" => Some(View::Top3),
            "usage" => Some(View::Usage),
            "uptime" => Some(View::Uptime),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            View::Dial => "dial",
            View::Flip => "flip",
            View::Review => "review",
            View::Sprint => "sprint",
            View::Calendar => "calendar",
            View::Meet => "meet",
            View::Top3 => "top3",
            View::Usage => "usage",
            View::Uptime => "uptime",
        }
    }
}

/// What the rules need to know at this moment.
pub struct Facts<'a> {
    pub now: f64,
    pub waiting: bool,
    pub no_sessions: bool,
    pub locked: bool,
    /// Ready to show, per view (data present and fresh).
    pub ready: &'a dyn Fn(View) -> bool,
    pub view_on: &'a dyn Fn(View) -> bool,
    pub only: Option<String>,
    pub meeting_alert: bool,
    pub events: &'a [Event],
    pub calendar_fresh: bool,
    /// A monitor on the status page is down (fresh data, latest heartbeat down).
    pub down: bool,
}

pub struct Rotation {
    pub shown: Option<View>,
    resting: bool,
    pub alert_until: f64,
    pub alert_for: Option<Event>,
    fired: HashSet<String>,
    turn: usize,
    views: Vec<View>,
    every: f64,
    hold: f64,
    /// When the next rotation step is due, and whether an extra view is up for the rotation.
    next: f64,
    up: bool,
    locked: bool,
    /// SHOW: one view kept up, to look at it.
    fixed: Option<View>,
    /// The uptime view is up because something is down.
    outage: bool,
    /// A view chosen with the next or previous key stays up until then (0: none chosen).
    stepped_until: f64,
}

/// How long a view chosen with the next or previous key stays up before the board comes back.
const STEP_HOLD: f64 = 120_000.0;

impl Rotation {
    pub fn new(views: &[String], every_secs: f64, for_secs: f64, now: f64, fixed: Option<View>) -> Rotation {
        Rotation {
            shown: None,
            resting: false,
            alert_until: 0.0,
            alert_for: None,
            fired: HashSet::new(),
            turn: 0,
            views: views.iter().filter_map(|v| View::parse(v)).collect(),
            every: every_secs * 1000.0,
            hold: for_secs * 1000.0,
            next: now + (every_secs * 1000.0 - for_secs * 1000.0).max(1000.0),
            up: false,
            locked: false,
            fixed,
            outage: false,
            stepped_until: 0.0,
        }
    }

    /// The next (+1) or previous (-1) key: the board, then each view that is switched on and has something to show, in
    /// the rotation's order, round again. A chosen view stays up for STEP_HOLD; back on the board, the rotation goes on.
    pub fn step(&mut self, by: i32, f: &Facts) {
        if self.fixed.is_some() || f.locked || f.now < self.alert_until {
            return;
        }
        // With no session open the board's place is taken by the home view, which is in the list already.
        let mut list: Vec<Option<View>> = if self.home(f).is_some() { vec![] } else { vec![None] };
        // The rotation may name a view more than once (dial between each of the others); step through each once.
        for v in self.views.iter().copied().filter(|v| (f.view_on)(*v) && (f.ready)(*v)) {
            if !list.contains(&Some(v)) {
                list.push(Some(v));
            }
        }
        if list.is_empty() {
            return;
        }
        let at = list.iter().position(|v| *v == self.shown).unwrap_or(0) as i32;
        let pick = list[(at + by).rem_euclid(list.len() as i32) as usize];
        self.up = false;
        self.outage = false;
        self.show_view(pick, f);
        if pick.is_some() {
            self.stepped_until = f.now + STEP_HOLD;
        } else {
            self.stepped_until = 0.0;
            self.next = f.now + (self.every - self.hold).max(1000.0);
        }
    }

    fn home(&self, f: &Facts) -> Option<View> {
        if !f.no_sessions {
            return None;
        }
        if (f.view_on)(View::Dial) && (f.ready)(View::Dial) {
            return Some(View::Dial);
        }
        if (f.view_on)(View::Flip) {
            return Some(View::Flip);
        }
        None
    }

    fn show_view(&mut self, name: Option<View>, f: &Facts) {
        self.resting = false;
        let mut name = name;
        if f.now < self.alert_until {
            name = Some(View::Meet);
        } else if f.locked {
            name = Some(View::Flip);
        } else if name.is_none() {
            if let Some(h) = self.home(f) {
                name = Some(h);
                self.resting = true;
            }
        }
        self.shown = name;
    }

    /// True in the ten minutes before the next meeting, so the calendar takes the slot.
    fn meeting_soon(f: &Facts) -> bool {
        f.events.iter().find(|e| e.s > f.now).is_some_and(|e| e.s - f.now <= 10.0 * 60000.0)
    }

    pub fn tick(&mut self, f: &Facts) {
        let now = f.now;
        if let Some(v) = self.fixed {
            self.shown = Some(v);
            return;
        }
        // The lock: on, the flip clock; off, back to the board.
        if f.locked != self.locked {
            self.locked = f.locked;
            self.stepped_until = 0.0;
            self.show_view(if f.locked { Some(View::Flip) } else { None }, f);
        }
        self.meet_tick(f);
        // A question arriving while an extra view is up brings the board back.
        // A held view ("only") gives way too; it comes back once the question is answered.
        if f.waiting && self.shown.is_some() && !f.locked && now >= self.alert_until {
            self.stepped_until = 0.0;
            self.show_view(None, f);
        }
        // A view chosen with the next or previous key holds the screen (above it only a question, the lock and a meeting
        // alert), then the board comes back and the rotation goes on.
        if self.stepped_until > 0.0 {
            if now < self.stepped_until {
                return;
            }
            self.stepped_until = 0.0;
            self.next = now + (self.every - self.hold).max(1000.0);
            self.show_view(None, f);
        }
        // Something down: the uptime view stays up until it is back (a question, the lock and a meeting alert still win).
        let outage = f.down && (f.view_on)(View::Uptime);
        if outage && !f.waiting && !f.locked && now >= self.alert_until {
            if self.shown != Some(View::Uptime) {
                self.show_view(Some(View::Uptime), f);
            }
            self.outage = true;
            return;
        }
        if self.outage && !outage {
            self.outage = false;
            if self.shown == Some(View::Uptime) {
                self.show_view(None, f);
            }
        }
        // "only": hold that view up (a question still wins, above).
        if let Some(only) = &f.only {
            if !f.waiting {
                let want = if only == "board" { None } else { View::parse(only) };
                if self.shown != want && now >= self.alert_until {
                    self.show_view(want, f);
                }
            }
        }
        // Rest on the home view when the last session ends; leave it when one starts.
        if now >= self.alert_until && !f.locked {
            if self.shown.is_none() && self.home(f).is_some() {
                self.show_view(None, f);
            } else if self.resting && self.home(f) != self.shown {
                self.show_view(None, f);
            }
        }
        // The rotation.
        if now < self.next || self.every <= 0.0 || self.hold <= 0.0 {
            return;
        }
        if self.up {
            self.up = false;
            self.next = now + (self.every - self.hold).max(1000.0);
            self.show_view(None, f);
            return;
        }
        if f.waiting {
            self.next = now + 3000.0;
            return;
        }
        self.next = now + (self.every - self.hold).max(1000.0);
        if f.only.is_some() {
            return;
        }
        let list: Vec<View> = self.views.iter().copied().filter(|v| (f.view_on)(*v)).collect();
        if list.is_empty() {
            return;
        }
        let mut pick = None;
        if (f.view_on)(View::Calendar) && self.views.contains(&View::Calendar) && (f.ready)(View::Calendar) && Self::meeting_soon(f) {
            pick = Some(View::Calendar);
        } else {
            for i in 0..list.len() {
                let candidate = list[(self.turn + i) % list.len()];
                if (f.ready)(candidate) {
                    pick = Some(candidate);
                    self.turn += i + 1;
                    break;
                }
            }
        }
        if let Some(v) = pick {
            self.show_view(Some(v), f);
            self.up = true;
            self.next = now + self.hold;
        }
    }

    /// At 10, 5 and 2 minutes before a meeting, and when it starts, the meeting alert takes the screen for 25 seconds
    /// (45 at 10 minutes). Each moment fires once per meeting.
    fn meet_tick(&mut self, f: &Facts) {
        let now = f.now;
        if f.meeting_alert && f.calendar_fresh && now >= self.alert_until {
            for e in f.events {
                let left = e.s - now;
                let moment = if left <= 0.0 && left > -60000.0 {
                    Some(0)
                } else if left > 0.0 && left <= 120000.0 {
                    Some(2)
                } else if left > 0.0 && left <= 300000.0 {
                    Some(5)
                } else if left > 0.0 && left <= 600000.0 {
                    Some(10)
                } else {
                    None
                };
                let Some(m) = moment else { continue };
                let key = |m: i32| format!("{}-{}-{m}", e.s, e.title);
                if self.fired.contains(&key(m)) {
                    continue;
                }
                // Bigger moments already passed (started late) count as fired.
                for b in [10, 5, 2, 0] {
                    if b >= m {
                        self.fired.insert(key(b));
                    }
                }
                self.alert_for = Some(e.clone());
                self.alert_until = now + if m == 10 { 45000.0 } else { 25000.0 };
                break;
            }
        }
        let active = now < self.alert_until && self.alert_for.is_some();
        if active && self.shown != Some(View::Meet) {
            self.show_view(Some(View::Meet), f);
        } else if !active && self.shown == Some(View::Meet) {
            self.show_view(None, f);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts<'a>(now: f64, ready: &'a dyn Fn(View) -> bool, on: &'a dyn Fn(View) -> bool, events: &'a [Event]) -> Facts<'a> {
        Facts { now, waiting: false, no_sessions: false, locked: false, ready, view_on: on, only: None, meeting_alert: true, events, calendar_fresh: true, down: false }
    }

    #[test]
    fn an_outage_takes_the_screen_below_a_question_and_leaves_when_fixed() {
        let ready = |_: View| true;
        let on = |_: View| true;
        let mut r = Rotation::new(&views(), 60.0, 10.0, 0.0, None);
        let mut f = facts(1000.0, &ready, &on, &[]);
        f.down = true;
        r.tick(&f);
        assert_eq!(r.shown, Some(View::Uptime));
        // The rotation does not move it on.
        f.now = 50_000.0;
        r.tick(&f);
        assert_eq!(r.shown, Some(View::Uptime));
        // A question wins; the outage comes back after it.
        f.now = 51_000.0;
        f.waiting = true;
        r.tick(&f);
        assert_eq!(r.shown, None);
        f.now = 52_000.0;
        f.waiting = false;
        r.tick(&f);
        assert_eq!(r.shown, Some(View::Uptime));
        // Fixed: back to the board.
        f.now = 53_000.0;
        f.down = false;
        r.tick(&f);
        assert_eq!(r.shown, None);
    }

    fn views() -> Vec<String> {
        ["dial", "flip", "review"].iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn views_take_turns_and_skip_the_unready() {
        let ready = |v: View| v != View::Dial;
        let on = |_: View| true;
        let mut r = Rotation::new(&views(), 60.0, 10.0, 0.0, None);
        r.tick(&facts(1000.0, &ready, &on, &[]));
        assert_eq!(r.shown, None);
        r.tick(&facts(50_000.0, &ready, &on, &[]));
        assert_eq!(r.shown, Some(View::Flip));
        r.tick(&facts(60_000.0, &ready, &on, &[]));
        assert_eq!(r.shown, None);
        r.tick(&facts(110_000.0, &ready, &on, &[]));
        assert_eq!(r.shown, Some(View::Review));
    }

    #[test]
    fn a_question_brings_the_board_back_and_holds_the_rotation() {
        let ready = |_: View| true;
        let on = |_: View| true;
        let mut r = Rotation::new(&views(), 60.0, 10.0, 0.0, None);
        r.tick(&facts(50_000.0, &ready, &on, &[]));
        assert!(r.shown.is_some());
        let mut f = facts(52_000.0, &ready, &on, &[]);
        f.waiting = true;
        r.tick(&f);
        assert_eq!(r.shown, None);
    }

    #[test]
    fn a_question_beats_a_held_view_which_then_comes_back() {
        let ready = |_: View| true;
        let on = |_: View| true;
        let mut r = Rotation::new(&views(), 60.0, 10.0, 0.0, None);
        let mut f = facts(1000.0, &ready, &on, &[]);
        f.only = Some("flip".into());
        r.tick(&f);
        assert_eq!(r.shown, Some(View::Flip));
        f.now = 2000.0;
        f.waiting = true;
        r.tick(&f);
        assert_eq!(r.shown, None);
        f.now = 3000.0;
        f.waiting = false;
        r.tick(&f);
        assert_eq!(r.shown, Some(View::Flip));
    }

    #[test]
    fn next_and_prev_step_through_ready_views_and_hold_them() {
        let ready = |v: View| v != View::Dial;
        let on = |_: View| true;
        let mut r = Rotation::new(&views(), 60.0, 10.0, 0.0, None);
        let f = facts(1000.0, &ready, &on, &[]);
        r.tick(&f);
        // Board, then flip (dial has nothing to show), review, and round to the board.
        r.step(1, &f);
        assert_eq!(r.shown, Some(View::Flip));
        r.step(1, &f);
        assert_eq!(r.shown, Some(View::Review));
        r.step(1, &f);
        assert_eq!(r.shown, None);
        r.step(-1, &f);
        assert_eq!(r.shown, Some(View::Review));
        // The rotation leaves it alone while held...
        r.tick(&facts(100_000.0, &ready, &on, &[]));
        assert_eq!(r.shown, Some(View::Review));
        // ...and the board comes back after the hold.
        r.tick(&facts(1000.0 + STEP_HOLD, &ready, &on, &[]));
        assert_eq!(r.shown, None);
    }

    #[test]
    fn with_no_session_the_home_view_stands_in_for_the_board() {
        let ready = |_: View| true;
        let on = |_: View| true;
        // Named twice, as in a rotation with the dial between each of the others.
        let names: Vec<String> = ["dial", "flip", "dial", "review"].iter().map(|s| s.to_string()).collect();
        let mut r = Rotation::new(&names, 60.0, 10.0, 0.0, None);
        let mut f = facts(1000.0, &ready, &on, &[]);
        f.no_sessions = true;
        r.tick(&f);
        assert_eq!(r.shown, Some(View::Dial));
        for want in [View::Flip, View::Review, View::Dial, View::Flip] {
            r.step(1, &f);
            assert_eq!(r.shown, Some(want));
        }
    }

    #[test]
    fn a_question_ends_a_stepped_view() {
        let ready = |_: View| true;
        let on = |_: View| true;
        let mut r = Rotation::new(&views(), 60.0, 10.0, 0.0, None);
        let mut f = facts(1000.0, &ready, &on, &[]);
        r.step(1, &f);
        assert_eq!(r.shown, Some(View::Dial));
        f.now = 2000.0;
        f.waiting = true;
        r.tick(&f);
        assert_eq!(r.shown, None);
        f.now = 3000.0;
        f.waiting = false;
        r.tick(&f);
        assert_eq!(r.shown, None);
    }

    #[test]
    fn a_locked_mac_shows_the_clock() {
        let ready = |_: View| true;
        let on = |_: View| true;
        let mut r = Rotation::new(&views(), 60.0, 10.0, 0.0, None);
        let mut f = facts(1000.0, &ready, &on, &[]);
        f.locked = true;
        r.tick(&f);
        assert_eq!(r.shown, Some(View::Flip));
    }

    #[test]
    fn no_sessions_rests_on_the_dial() {
        let ready = |_: View| true;
        let on = |_: View| true;
        let mut r = Rotation::new(&views(), 60.0, 10.0, 0.0, None);
        let mut f = facts(1000.0, &ready, &on, &[]);
        f.no_sessions = true;
        r.tick(&f);
        assert_eq!(r.shown, Some(View::Dial));
    }

    #[test]
    fn a_meeting_in_five_minutes_raises_the_alert_once() {
        let ready = |_: View| true;
        let on = |_: View| true;
        let ev = [Event { title: "Daily Huddle".into(), s: 300_000.0 + 1000.0, e: 900_000.0, people: 8, video: true }];
        let mut r = Rotation::new(&views(), 60.0, 10.0, 0.0, None);
        r.tick(&facts(1000.0, &ready, &on, &ev));
        assert_eq!(r.shown, Some(View::Meet));
        r.tick(&facts(30_000.0, &ready, &on, &ev));
        assert_eq!(r.shown, None);
        r.tick(&facts(31_000.0, &ready, &on, &ev));
        assert_ne!(r.shown, Some(View::Meet));
    }
}
