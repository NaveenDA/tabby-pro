//! Three more side views: today's top 3 Notion tasks, Claude Code spend and limits today, and the status page's monitors.

use chrono::{Local, TimeZone};
use serde_json::Value;

use crate::gfx::{Canvas, Rgba};
use crate::look::*;
use crate::sources::{from_today, TOP3};
use crate::state::{now_ms, str_of, State};
use crate::text::{Align, Style, Text};
use crate::usage::midnight_ms;
use crate::views::{label, priority_colour, source_mark, updated, Icons, PANEL_TOP};

/// The board's private-mode blur, for names that could say who a customer is.
const PRIVATE_BLUR: f32 = 9.0;
const VIOLET: Rgba = Rgba::hex(0xa98bff);

fn thousands(n: f64) -> String {
    let s = (n.round() as i64).to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

// ---- today's top 3 --------------------------------------------------------------------------------

/// The tasks for today: everything in "Today's Top 3 Priority" now, and anything that was there earlier today (so a finished
/// one stays, ticked). Open ones first, by priority and due date; done ones after.
fn top3_items(data: &Value) -> Vec<&Value> {
    let tasks: Vec<&Value> = data.pointer("/mine/tasks").and_then(Value::as_array).map(|a| a.iter().collect()).unwrap_or_default();
    let seen: Vec<String> = data.get("top3Seen").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
    let mut items: Vec<&Value> = tasks.iter().copied().filter(|t| str_of(t, "status") == TOP3 || seen.contains(&str_of(t, "name"))).collect();
    let rank = |p: &str| match p {
        "Urgent" => 0,
        "High" => 1,
        "Medium" => 2,
        "Low" => 3,
        _ => 4,
    };
    let due = |t: &Value| Some(str_of(t, "due")).filter(|d| !d.is_empty()).unwrap_or_else(|| "9".into());
    let done = |t: &Value| str_of(t, "status") == "Done";
    items.sort_by(|a, b| done(a).cmp(&done(b)).then(rank(&str_of(a, "priority")).cmp(&rank(&str_of(b, "priority")))).then(due(a).cmp(&due(b))));
    items
}

/// Worth showing: sprint data read today with something in today's top 3.
pub fn top3_ready(sprint: &Option<Value>) -> bool {
    sprint.as_ref().is_some_and(|d| from_today(d) && !top3_items(d).is_empty())
}

fn status_word(status: &str) -> (&'static str, Rgba) {
    match status {
        "Done" => ("DONE", TEAL),
        "In Review" => ("IN REVIEW", VIOLET),
        "In Progress" => ("IN PROGRESS", BLUE),
        s if s == TOP3 => ("TO DO", SOFT),
        _ => ("MOVED OUT", DARK),
    }
}

pub fn top3(c: &mut Canvas, text: &mut Text, icons: &Icons, data: &Value, names: bool, ring: Rgba) {
    let now = now_ms();
    c.fill(BG);
    hud_frame(c, text, ring, false);
    source_mark(c, &icons.notion);
    let items = top3_items(data);
    let done = items.iter().filter(|t| str_of(t, "status") == "Done").count();
    label(c, text, 70.0, PANEL_TOP, "TODAY'S TOP 3", AMBER, Some(12.0), 15.0, 5.0, LABEL);
    let tally = Style::mono(15.0, if done == items.len() { TEAL } else { LABEL }).spacing(4.0);
    let mut right = format!("{done} OF {} DONE", items.len());
    if items.len() > 3 {
        right = format!("{right} · SHOWING 3");
    }
    text.draw_box(c, &tally, 1790.0, PANEL_TOP, None, &right, Align::Right);
    let today = Local::now().format("%Y-%m-%d").to_string();
    // Three cards; with more than three, the open ones come first.
    let (left, top, gap) = (70.0f32, 112.0f32, 44.0f32);
    let w = (1720.0 - 2.0 * gap) / 3.0;
    for (i, t) in items.iter().take(3).enumerate() {
        let x = left + i as f32 * (w + gap);
        let status = str_of(t, "status");
        let is_done = status == "Done";
        let pc = priority_colour(&str_of(t, "priority"));
        let tone = if is_done { TEAL } else { pc };
        c.fill_rrect(x, top, w, 4.0, 2.0, tone.alpha(if is_done { 0.5 } else { 0.9 }));
        // The number, or a tick when it is done.
        let num = Style::din(96.0, tone);
        let baseline = top + 22.0 + text.baseline(&num, Some(96.0));
        if is_done {
            c.polyline(&[(x + 6.0, top + 78.0), (x + 30.0, top + 102.0), (x + 70.0, top + 50.0)], 9.0, TEAL, None, true);
        } else {
            glow_text(c, text, &num, x, baseline, &(i + 1).to_string(), Align::Left, tone.alpha(0.45), 18.0);
        }
        // The task, up to four lines.
        let name_x = x + 96.0;
        let name_w = w - 96.0;
        let name = Style::mono(23.0, if is_done { DARK } else { INK });
        let line = text.normal_line(&name) + 2.0;
        let lines = text.wrap(&name, &str_of(t, "name"), name_w, 4);
        let mut y = top + 30.0;
        for l in &lines {
            text.draw_box(c, &name, name_x, y, None, l, Align::Left);
            y += line;
        }
        if !names {
            c.blur_region(name_x - 4.0, top + 26.0, name_w + 8.0, 4.0 * line + 8.0, PRIVATE_BLUR);
        }
        // Under it: the stage, then the type, the priority and when it is due.
        let meta_top = top + 30.0 + 4.0 * line + 22.0;
        let (word, colour) = status_word(&status);
        let chip = Style::mono(14.0, colour).spacing(3.0);
        let chip_w = text.width(&chip, word) + 24.0;
        let chip_h = text.normal_line(&chip) + 10.0;
        c.fill_rrect(name_x, meta_top, chip_w, chip_h, chip_h / 2.0, colour.alpha(0.14));
        text.draw_box(c, &chip, name_x + 12.0, meta_top + 5.0, None, word, Align::Left);
        let mut pen = name_x + chip_w + 16.0;
        let meta = Style::mono(14.0, LABEL).spacing(2.0);
        let meta_top_text = meta_top + 5.0;
        for part in [str_of(t, "type").to_uppercase(), str_of(t, "priority").to_uppercase()] {
            if part.is_empty() {
                continue;
            }
            pen += text.draw_box(c, &meta, pen, meta_top_text, None, &part, Align::Left) + 18.0;
        }
        let due = str_of(t, "due");
        if !due.is_empty() && !is_done {
            let (word, colour) = match due.as_str().cmp(today.as_str()) {
                std::cmp::Ordering::Less => ("OVERDUE".to_string(), RED),
                std::cmp::Ordering::Equal => ("DUE TODAY".to_string(), AMBER),
                std::cmp::Ordering::Greater => (format!("DUE {}", due.get(5..).unwrap_or(&due)), LABEL),
            };
            text.draw_box(c, &meta.color(colour), pen, meta_top_text, None, &word, Align::Left);
        }
    }
    let (line, stale) = updated(data["at"].as_f64().unwrap_or(now), now, 120.0);
    foot(c, text, &line, stale);
}

// ---- Claude Code today ----------------------------------------------------------------------------

pub fn usage_ready(st: &State) -> bool {
    st.ledger.spent() > 0.0 || st.five.is_some() || st.seven.is_some()
}

fn limit_colour(pct: f64) -> Rgba {
    if pct >= 80.0 {
        RED
    } else if pct >= 60.0 {
        AMBER
    } else {
        BLUE
    }
}

/// "RESETS 18:40" today, or "RESETS FRI 09:00" later.
fn resets(at_secs: f64) -> String {
    let Some(t) = Local.timestamp_opt(at_secs as i64, 0).single() else { return String::new() };
    if t.date_naive() == Local::now().date_naive() {
        format!("RESETS {}", t.format("%H:%M"))
    } else {
        format!("RESETS {}", t.format("%a %H:%M").to_string().to_uppercase())
    }
}

pub fn usage(c: &mut Canvas, text: &mut Text, st: &State, ring: Rgba) {
    let now = now_ms();
    c.fill(BG);
    hud_frame(c, text, ring, false);
    let ledger = &st.ledger;

    // Left: what today cost, how many sessions, how many lines.
    let x = 70.0;
    let body = label(c, text, x, PANEL_TOP, "CLAUDE CODE TODAY", BLUE, Some(12.0), 15.0, 5.0, LABEL);
    let spent = ledger.spent();
    let num = Style::din(120.0, BLUE);
    let baseline = body + 14.0 + text.baseline(&num, Some(120.0));
    glow_text(c, text, &num, x, baseline, &format!("${spent:.2}"), Align::Left, Rgba::rgba(106, 168, 255, 0.4), 26.0);
    let sub = Style::mono(19.0, SOFT);
    let mut y = body + 14.0 + 120.0 + 14.0;
    let n = ledger.active();
    let (added, removed) = ledger.lines();
    for line in [format!("{n} {}", if n == 1 { "session" } else { "sessions" }), format!("+{}  -{} lines", thousands(added), thousands(removed))] {
        text.draw_box(c, &sub, x, y, None, &line, Align::Left);
        y += text.normal_line(&sub) + 4.0;
    }

    // Middle: the 5 hour and 7 day limits now, and through the day.
    let (mx, mw) = (560.0f32, 620.0f32);
    label(c, text, mx, PANEL_TOP, "USAGE LIMITS", BLUE, None, 15.0, 5.0, LABEL);
    let row = Style::mono(15.0, LABEL).spacing(3.0);
    let pct_style = Style::din(26.0, WHITE);
    for (i, (name, limit, colour_line)) in [("5H", st.five, AMBER), ("7D", st.seven, BLUE)].into_iter().enumerate() {
        let top = 112.0 + i as f32 * 62.0;
        let base = top + text.baseline(&pct_style, Some(30.0));
        text.draw(c, &row.color(colour_line), mx, base - 4.0, name, Align::Left);
        let bar_x = mx + 56.0;
        let bar_w = mw - 56.0 - 90.0;
        c.fill_rrect(bar_x, top + 9.0, bar_w, 14.0, 7.0, TRACK);
        match limit {
            Some(l) => {
                let pct = l.pct.clamp(0.0, 100.0);
                c.fill_rrect(bar_x, top + 9.0, (bar_w * (pct / 100.0) as f32).max(14.0), 14.0, 7.0, limit_colour(pct));
                text.draw(c, &pct_style, mx + mw, base, &format!("{}%", pct.round()), Align::Right);
                if l.resets_at > 0.0 {
                    text.draw_box(c, &Style::mono(12.0, DEEP).spacing(2.0), bar_x, top + 30.0, None, &resets(l.resets_at), Align::Left);
                }
            }
            None => {
                text.draw(c, &pct_style.color(DARK), mx + mw, base, "--", Align::Right);
            }
        }
    }
    // The line through the day: midnight on the left, now on the right.
    let (cx, ctop, cw, ch) = (mx, 262.0f32, mw, 130.0f32);
    c.line(cx, ctop + ch, cx + cw, ctop + ch, 1.5, RING);
    for pct in [50.0f32, 100.0] {
        let gy = ctop + ch - ch * pct / 100.0;
        c.polyline(&[(cx, gy), (cx + cw, gy)], 1.0, RING.alpha(0.6), Some((3.0, 6.0)), false);
        text.draw(c, &Style::mono(11.0, DEEP), cx - 8.0, gy + 4.0, &format!("{pct}"), Align::Right);
    }
    let day0 = midnight_ms();
    let span = (now - day0).max(3_600_000.0);
    let at_x = |t: f64| cx + cw * ((t - day0) / span).clamp(0.0, 1.0) as f32;
    let at_y = |p: f64| ctop + ch - ch * (p.clamp(0.0, 100.0) / 100.0) as f32;
    for (pick, colour) in [(1usize, AMBER), (2usize, BLUE)] {
        let pts: Vec<(f32, f32)> = ledger
            .samples
            .iter()
            .filter_map(|s| {
                let v = if pick == 1 { s.1 } else { s.2 };
                v.map(|p| (at_x(s.0), at_y(p)))
            })
            .collect();
        if pts.len() >= 2 {
            c.polyline(&pts, 2.5, colour, None, true);
        }
        if let Some(&(px, py)) = pts.last() {
            c.circle(px, py, 4.0, colour);
        }
    }
    let axis = Style::mono(11.0, DEEP).spacing(2.0);
    text.draw(c, &axis, cx, ctop + ch + 16.0, "MIDNIGHT", Align::Left);
    text.draw(c, &axis, cx + cw, ctop + ch + 16.0, "NOW", Align::Right);
    if ledger.samples.len() < 2 {
        text.draw_box(c, &Style::mono(14.0, DARK).spacing(2.0), cx + cw / 2.0, ctop + ch * 0.72 - 8.0, None, "THE LINE FILLS IN THROUGH THE DAY", Align::Center);
    }

    // Right: the sessions that cost most today.
    let (rx, rw) = (1260.0f32, 530.0f32);
    label(c, text, rx, PANEL_TOP, "MOST SPENT TODAY", BLUE, None, 15.0, 5.0, LABEL);
    let top = ledger.top(5);
    let title = Style::mono(19.0, INK);
    let folder = Style::mono(13.0, DARK).spacing(1.0);
    let amount = Style::din(26.0, WHITE);
    let max = top.first().map_or(1.0, |s| s.today()).max(0.01);
    let mut y = 106.0;
    for s in &top {
        let name = if s.title.is_empty() { "Untitled session" } else { &s.title };
        let shown = text.fit(&title, name, rw - 130.0);
        text.draw_box(c, &title, rx, y, None, &shown, Align::Left);
        text.draw(c, &amount, rx + rw, y + text.baseline(&amount, Some(26.0)) - 2.0, &format!("${:.2}", s.today()), Align::Right);
        let fy = y + text.normal_line(&title) + 2.0;
        text.draw_box(c, &folder, rx, fy, None, &s.folder.to_uppercase(), Align::Left);
        let bar_y = fy + text.normal_line(&folder) + 5.0;
        c.fill_rrect(rx, bar_y, rw, 4.0, 2.0, TRACK);
        c.fill_rrect(rx, bar_y, (rw * (s.today() / max) as f32).max(4.0), 4.0, 2.0, BLUE.alpha(0.8));
        y += 62.0;
    }
    if top.is_empty() {
        text.draw_box(c, &Style::mono(15.0, DARK).spacing(2.0), rx, 120.0, None, "NOTHING SPENT YET TODAY", Align::Left);
    } else if !st.show.names {
        c.blur_region(rx - 4.0, 100.0, rw - 120.0, y - 100.0, PRIVATE_BLUR);
    }
    foot(c, text, "SINCE MIDNIGHT · COST AS CLAUDE CODE REPORTS IT", false);
}

// ---- the status page ------------------------------------------------------------------------------

fn monitors(data: &Value) -> Vec<&Value> {
    data.get("monitors").and_then(Value::as_array).map(|a| a.iter().collect()).unwrap_or_default()
}

/// The latest heartbeat: 0 down, 1 up, 2 pending, 3 maintenance.
fn latest(m: &Value) -> Option<i64> {
    m.get("beats").and_then(Value::as_array).and_then(|b| b.last()).and_then(|b| b.get(0)).and_then(Value::as_i64)
}

pub fn uptime_ready(data: &Option<Value>) -> bool {
    data.as_ref().is_some_and(|d| !monitors(d).is_empty())
}

/// Something is down: fresh data (fetched in the last five minutes) whose latest heartbeat for a monitor is down.
pub fn uptime_down(data: &Option<Value>, now: f64) -> bool {
    data.as_ref().is_some_and(|d| {
        d.get("ok").and_then(Value::as_bool) == Some(true)
            && now - d.get("at").and_then(Value::as_f64).unwrap_or(0.0) < 5.0 * 60_000.0
            && monitors(d).iter().any(|m| latest(m) == Some(0))
    })
}

fn beat_colour(status: i64) -> Rgba {
    match status {
        0 => RED,
        1 => TEAL,
        2 => AMBER,
        _ => BLUE,
    }
}

pub fn uptime(c: &mut Canvas, text: &mut Text, data: &Value, ring: Rgba) {
    let now = now_ms();
    c.fill(BG);
    hud_frame(c, text, ring, false);
    let list = monitors(data);
    let ok = data.get("ok").and_then(Value::as_bool) == Some(true);
    let fresh = now - data.get("at").and_then(Value::as_f64).unwrap_or(0.0) < 5.0 * 60_000.0;
    let down: Vec<&Value> = list.iter().copied().filter(|m| latest(m) == Some(0)).collect();
    let up = list.iter().filter(|m| latest(m) == Some(1)).count();

    // Left: how many are up, in one word.
    let x = 70.0;
    let (tone, word) = match (ok && fresh, down.len()) {
        (false, _) => (AMBER, "STATUS PAGE NOT ANSWERING".to_string()),
        (true, 0) => (TEAL, "ALL SYSTEMS UP".to_string()),
        (true, 1) => (RED, format!("{} DOWN", str_of(down[0], "name").to_uppercase())),
        (true, n) => (RED, format!("{n} DOWN")),
    };
    let body = label(c, text, x, PANEL_TOP, "PESTO STATUS", tone, Some(12.0), 15.0, 5.0, LABEL);
    let num = Style::din(150.0, tone);
    let baseline = body + 14.0 + text.baseline(&num, Some(150.0));
    // Not answering: what is up is not known, so no count, and the last heartbeats are shown faded.
    let known = ok && fresh;
    let count = if known { format!("{up}/{}", list.len()) } else { format!("?/{}", list.len()) };
    glow_text(c, text, &num, x, baseline, &count, Align::Left, tone.alpha(0.4), 26.0);
    let lines = text.wrap(&Style::mono(19.0, tone), &word, 400.0, 2);
    let mut y = body + 14.0 + 150.0 + 14.0;
    for l in &lines {
        text.draw_box(c, &Style::mono(19.0, tone), x, y, None, l, Align::Left);
        y += 26.0;
    }

    // Right: one row per monitor: its light, its name, the last 100 heartbeats (bar height is the response time), 24 h uptime
    // and the latest response time.
    let (name_x, strip_x, strip_w, up_x, ping_x) = (560.0f32, 840.0f32, 700.0f32, 1660.0f32, 1790.0f32);
    let head = Style::mono(12.0, DEEP).spacing(3.0);
    text.draw(c, &head, strip_x, 76.0, "LAST 100 MINUTES", Align::Left);
    text.draw(c, &head, strip_x + strip_w, 76.0, "NOW", Align::Right);
    text.draw(c, &head, up_x, 76.0, "24 H", Align::Right);
    text.draw(c, &head, ping_x, 76.0, "PING", Align::Right);
    let rows = list.len().max(1) as f32;
    let row_h = ((400.0 - 96.0) / rows).min(64.0);
    let max_ping = list
        .iter()
        .flat_map(|m| m.get("beats").and_then(Value::as_array).into_iter().flatten())
        .filter_map(|b| b.get(1).and_then(Value::as_f64))
        .fold(100.0f64, f64::max);
    for (i, m) in list.iter().enumerate() {
        let cy = 96.0 + row_h * (i as f32 + 0.5);
        let status = latest(m).unwrap_or(-1);
        let light = if known { beat_colour(status) } else { DARK };
        glow_dot(c, name_x + 8.0, cy, 8.0, light, if status == 0 { Some((RED, 14.0)) } else { None });
        let name = Style::mono(20.0, if status == 0 { RED } else { INK });
        let shown = text.fit(&name, &str_of(m, "name"), strip_x - name_x - 50.0);
        text.draw(c, &name, name_x + 30.0, cy + 7.0, &shown, Align::Left);
        let beats: Vec<&Value> = m.get("beats").and_then(Value::as_array).map(|a| a.iter().collect()).unwrap_or_default();
        let slot = strip_w / 100.0;
        let bar_max = row_h * 0.62;
        let floor = cy + bar_max / 2.0;
        let first = 100usize.saturating_sub(beats.len());
        for k in 0..100usize {
            let bx = strip_x + k as f32 * slot;
            match k.checked_sub(first).and_then(|j| beats.get(j)) {
                Some(b) => {
                    let st = b.get(0).and_then(Value::as_i64).unwrap_or(1);
                    let ping = b.get(1).and_then(Value::as_f64).unwrap_or(0.0);
                    // Response time on a log scale, so a slow spike shows without flattening the rest.
                    let h = if st == 0 { bar_max } else { (bar_max * ((1.0f64 + ping).ln() / (1.0f64 + max_ping).ln()) as f32).max(5.0) };
                    let alpha = match (known, st) {
                        (false, _) => 0.25,
                        (true, 1) => 0.75,
                        _ => 1.0,
                    };
                    c.fill_rrect(bx, floor - h, slot - 2.0, h, 1.5, beat_colour(st).alpha(alpha));
                }
                None => c.fill_rrect(bx, floor - 3.0, slot - 2.0, 3.0, 1.0, TRACK),
            }
        }
        let up24 = m.get("up24").and_then(Value::as_f64).map(|u| u * 100.0);
        let up_text = up24.map_or("--".to_string(), |u| if u >= 99.995 { "100%".into() } else { format!("{u:.2}%") });
        let up_colour = match up24 {
            Some(u) if u < 99.0 => AMBER,
            Some(_) => WHITE,
            None => DARK,
        };
        text.draw(c, &Style::din(22.0, up_colour), up_x, cy + 8.0, &up_text, Align::Right);
        let ping = beats.last().and_then(|b| b.get(1)).and_then(Value::as_f64);
        text.draw(c, &Style::mono(15.0, LABEL), ping_x, cy + 6.0, &ping.map_or("--".to_string(), |p| format!("{} ms", p.round())), Align::Right);
    }
    let (line, stale) = if ok { updated(data["at"].as_f64().unwrap_or(now), now, 5.0) } else { ("THE STATUS PAGE IS NOT ANSWERING".to_string(), true) };
    foot(c, text, &line, stale);
}
