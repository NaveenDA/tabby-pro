//! The side views that take their turn over the board: pull requests to review, the sprint, today's calendar, and the
//! meeting alert.

use chrono::{DateTime, Local, NaiveDate, TimeZone, Timelike};
use serde_json::Value;
use tiny_skia::Pixmap;

use crate::gfx::{svg_icon, Canvas, Rgba};
use crate::look::*;
use crate::state::{now_ms, str_of};
use crate::text::{Align, Style, Text};

const GITHUB: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path fill="#8fbfff" d="M8 0c4.42 0 8 3.58 8 8a8.013 8.013 0 0 1-5.45 7.59c-.4.08-.55-.17-.55-.38 0-.27.01-1.13.01-2.2 0-.75-.25-1.23-.54-1.48 1.78-.2 3.65-.88 3.65-3.95 0-.88-.31-1.59-.82-2.15.08-.2.36-1.02-.08-2.12 0 0-.67-.22-2.2.82-.64-.18-1.32-.27-2-.27-.68 0-1.36.09-2 .27-1.53-1.03-2.2-.82-2.2-.82-.44 1.1-.16 1.92-.08 2.12-.51.56-.82 1.28-.82 2.15 0 3.06 1.86 3.75 3.64 3.95-.23.2-.44.55-.51 1.07-.46.21-1.61.55-2.33-.66-.15-.24-.6-.83-1.23-.82-.67.01-.27.38.01.53.34.19.73.9.82 1.13.16.45.68 1.31 2.69.94 0 .67.01 1.3.01 1.49 0 .21-.15.45-.55.38A7.995 7.995 0 0 1 0 8c0-4.42 3.58-8 8-8Z"/></svg>"##;
const NOTION: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#8fbfff" d="M4.459 4.208c.746.606 1.026.56 2.428.466l13.215-.793c.28 0 .047-.28-.046-.326L17.86 1.968c-.42-.326-.981-.7-2.055-.607L3.01 2.295c-.466.046-.56.28-.374.466zm.793 3.08v13.904c0 .747.373 1.027 1.214.98l14.523-.84c.841-.046.935-.56.935-1.167V6.354c0-.606-.233-.933-.748-.887l-15.177.887c-.56.047-.747.327-.747.933zm14.337.745c.093.42 0 .84-.42.888l-.7.14v10.264c-.608.327-1.168.514-1.635.514-.748 0-.935-.234-1.495-.933l-4.577-7.186v6.952L12.21 19s0 .84-1.168.84l-3.222.186c-.093-.186 0-.653.327-.746l.84-.233V9.854L7.822 9.76c-.094-.42.14-1.026.793-1.073l3.456-.233 4.764 7.279v-6.44l-1.215-.139c-.093-.514.28-.887.747-.933zM1.936 1.035l13.31-.98c1.634-.14 2.055-.047 3.082.7l4.249 2.986c.7.513.934.653.934 1.213v16.378c0 1.026-.373 1.634-1.68 1.726l-15.458.934c-.98.047-1.448-.093-1.962-.747l-3.129-4.06c-.56-.747-.793-1.306-.793-1.96V2.667c0-.839.374-1.54 1.447-1.632z"/></svg>"##;

const GREEN_QUIET: Rgba = Rgba::hex(0x3f6f55);
const ROW_NAME: Rgba = Rgba::hex(0xc9d3e8);
const CYAN: Rgba = Rgba::hex(0x4de3ff);
const NAVY: Rgba = Rgba::hex(0x1b2748);
const PANEL_W: f32 = 850.0;
pub(crate) const PANEL_TOP: f32 = 58.0;

pub struct Icons {
    pub(crate) github: Option<Pixmap>,
    pub(crate) notion: Option<Pixmap>,
}

impl Icons {
    pub fn new() -> Self {
        Icons { github: svg_icon(GITHUB, 46, 46), notion: svg_icon(NOTION, 46, 46) }
    }
}

/// The source mark in the bottom right corner (where the numbers come from), with its glow.
pub(crate) fn source_mark(c: &mut Canvas, icon: &Option<Pixmap>) {
    let Some(img) = icon else { return };
    let (x, y) = (1920.0 - 56.0 - 52.0 + 3.0, 462.0 - 40.0 - 52.0 + 3.0);
    c.glow(x, y, 46.0, 46.0, 8.0, GLOW, |l| l.image(img, x, y, 46.0, 46.0, 1.0));
    c.image(img, x, y, 46.0, 46.0, 1.0);
}

/// A panel's label: a glowing dot and spaced capitals. Returns the top of what comes under it.
pub(crate) fn label(c: &mut Canvas, text: &mut Text, x: f32, top: f32, s: &str, tone: Rgba, glow: Option<f32>, px: f32, spacing: f32, colour: Rgba) -> f32 {
    let style = Style::mono(px, colour).spacing(spacing);
    let line = text.normal_line(&style);
    glow_dot(c, x + 6.0, top + line / 2.0, 6.0, tone, glow.map(|b| (tone, b)));
    text.draw_box(c, &style, x + 12.0 + 14.0, top, None, s, Align::Left);
    top + line + 6.0
}

const BODY_H: f32 = 310.0;

/// The big number and the line under it, centred in a 300 px column.
fn big_number(c: &mut Canvas, text: &mut Text, x: f32, centre_y: f32, num: &str, sub: &str, colour: Rgba, glow: Option<(Rgba, f32)>, px: f32, sub_colour: Rgba) {
    let num_style = Style::din(px, colour);
    let sub_style = Style::mono(19.0, sub_colour);
    let sub_line = text.normal_line(&sub_style);
    let total = px + 6.0 + sub_line;
    let top = centre_y - total / 2.0;
    let baseline = top + text.baseline(&num_style, Some(px));
    match glow {
        Some((g, blur)) => glow_text(c, text, &num_style, x + 150.0, baseline, num, Align::Center, g, blur),
        None => {
            text.draw(c, &num_style, x + 150.0, baseline, num, Align::Center);
        }
    }
    text.draw_box(c, &sub_style, x + 150.0, top + px + 6.0, None, sub, Align::Center);
}

/// Pull requests counted per repository: a solid bar for ready ones and a striped one for drafts.
fn repo_rows(c: &mut Canvas, text: &mut Text, x: f32, centre_y: f32, width: f32, list: &[Value], solid: Rgba) {
    let row = Style::mono(18.0, ROW_NAME);
    let line = text.normal_line(&row);
    if list.is_empty() {
        let s = Style::mono(16.0, DARK).spacing(2.0);
        text.draw_box(c, &s, x, centre_y - text.normal_line(&s) / 2.0, None, "NOTHING HERE", Align::Left);
        return;
    }
    let top6: Vec<&Value> = list.iter().take(6).collect();
    let more = list.len() > 6;
    let more_style = Style::mono(16.0, DARK).spacing(2.0);
    let total = top6.len() as f32 * line + (top6.len() as f32 - 1.0) * 13.0 + if more { 13.0 + text.normal_line(&more_style) } else { 0.0 };
    let mut y = centre_y - total / 2.0;
    let max = top6.iter().map(|r| r["n"].as_f64().unwrap_or(0.0)).fold(1.0, f64::max);
    let bar_x = x + 252.0 + 12.0;
    let bar_w = width - 252.0 - 30.0 - 24.0;
    for r in &top6 {
        let n = r["n"].as_f64().unwrap_or(0.0);
        let drafts = r["drafts"].as_f64().unwrap_or(0.0);
        let name = text.fit(&row, &str_of(r, "name"), 252.0);
        text.draw_box(c, &row, x, y, None, &name, Align::Left);
        let by = y + line / 2.0 - 6.0;
        c.fill_rrect(bar_x, by, bar_w, 12.0, 6.0, TRACK);
        let ready_w = bar_w * ((n - drafts) / max) as f32;
        let draft_w = bar_w * (drafts / max) as f32;
        c.fill_rrect4(bar_x, by, ready_w, 12.0, [6.0, 0.0, 0.0, 6.0], solid);
        if draft_w > 0.0 {
            let (x0, x1) = (bar_x + ready_w, bar_x + ready_w + draft_w);
            c.polygon_striped(&[(x0, by), (x1, by), (x1, by + 12.0), (x0, by + 12.0)], TRACK, solid.alpha(0.55), 6.0 * std::f32::consts::SQRT_2 / 1.0);
        }
        text.draw_box(c, &row.color(INK), x + width, y, None, &format!("{}", n as i64), Align::Right);
        y += line + 13.0;
    }
    if more {
        text.draw_box(c, &more_style, x, y, None, &format!("+ {} MORE REPOSITORIES", list.len() - 6), Align::Left);
    }
}

pub(crate) fn updated(at: f64, now: f64, stale_after_min: f64) -> (String, bool) {
    let mins = ((now - at) / 60000.0).round().max(0.0);
    if mins < 2.0 {
        ("UPDATED JUST NOW".into(), false)
    } else if mins < stale_after_min {
        (format!("UPDATED {mins} MIN AGO"), false)
    } else {
        (format!("{} H OLD, NOT REFRESHED", (mins / 60.0).round()), true)
    }
}

// ---- review ------------------------------------------------------------------------------------

/// One pull request's mark: filled is approved, a ring waits for review, half filled is changes requested, dashed is a draft.
/// A red badge means its checks fail.
fn pr_mark(c: &mut Canvas, stage: &str, colour: Rgba, x: f32, y: f32, r: f32, failing: bool) {
    match stage {
        "ready" => c.circle(x, y, r, colour),
        "review" => {
            let w = (r * 0.34).max(3.0);
            c.ring(x, y, r - w / 2.0, w, colour, None);
        }
        "changes" => {
            let w = (r * 0.22).max(3.0);
            let pts: Vec<(f32, f32)> = (0..=24).map(|i| {
                let a = (90.0 + 180.0 * i as f32 / 24.0).to_radians();
                (x + r * a.cos(), y + r * a.sin())
            }).collect();
            c.polygon(&pts, colour);
            c.ring(x, y, r - w / 2.0, w, colour, None);
        }
        _ => {
            let w = (r * 0.22).max(2.5);
            c.ring(x, y, r - w / 2.0, w, colour, Some((r * 0.5, r * 0.34)));
        }
    }
    if failing {
        let (bx, by, br) = (x + r * 0.72, y - r * 0.72, (r * 0.38).max(4.0));
        c.circle(bx, by, br + (r * 0.12).max(2.0) / 2.0, Rgba::hex(0x05070f));
        c.circle(bx, by, br - (r * 0.12).max(2.0) / 2.0, RED);
    }
}

/// Your open pull requests as a ring: one spoke each, oldest first from the top, as long as it has been open, its mark at
/// the tip. Beside it, a row of marks per repository.
fn pr_ring(c: &mut Canvas, text: &mut Text, ox: f32, oy: f32, list: &[Value], repos: &Value, now: f64) {
    const GREY: Rgba = Rgba::hex(0x8a97bb);
    let palette = [Rgba::hex(0xa98bff), Rgba::hex(0xff79c6)];
    if list.is_empty() {
        let s = Style::mono(16.0, DARK).spacing(2.0);
        text.draw_box(c, &s, ox, oy + 155.0, None, "NO OPEN PULL REQUESTS", Align::Left);
        return;
    }
    let age = |p: &Value| -> f64 {
        let opened = p.get("opened").and_then(Value::as_str).and_then(|s| DateTime::parse_from_rfc3339(s).ok()).map(|d| d.timestamp_millis() as f64).unwrap_or(now);
        ((now - opened) / 86_400_000.0).max(0.0)
    };
    let mut prs: Vec<&Value> = list.iter().collect();
    prs.sort_by(|a, b| age(b).total_cmp(&age(a)));
    // Named repositories: prRepos from config.local.json, or else the two with the most open.
    let mut named: Vec<(String, String, Rgba)> = repos
        .as_object()
        .map(|m| m.iter().map(|(k, v)| (k.clone(), str_of(v, "label"), Rgba::parse(&str_of(v, "colour")).unwrap_or(GREY))).collect())
        .unwrap_or_default();
    if named.is_empty() {
        let mut counts: Vec<(String, usize)> = Vec::new();
        for p in &prs {
            let repo = str_of(p, "repo");
            match counts.iter_mut().find(|c| c.0 == repo) {
                Some(c) => c.1 += 1,
                None => counts.push((repo, 1)),
            }
        }
        counts.sort_by(|a, b| b.1.cmp(&a.1));
        named = counts.into_iter().take(2).enumerate().map(|(i, (name, _))| (name.clone(), name.to_uppercase().chars().take(14).collect(), palette[i])).collect();
    }
    let colour_of = |p: &Value| named.iter().find(|n| n.0 == str_of(p, "repo")).map_or(GREY, |n| n.2);
    let reach = |a: f64| ((a.max(0.5) / 210.0).sqrt()).min(1.0) as f32;
    let (cx, cy, r0) = (ox + 165.0, oy + 168.0, 40.0);
    let n = prs.len();
    for (i, p) in prs.iter().enumerate() {
        let a = (-90.0 + i as f32 * 360.0 / n as f32).to_radians();
        let len = 10.0 + reach(age(p)) * 86.0;
        let col = colour_of(p);
        let at = |r: f32| (cx + r * a.cos(), cy + r * a.sin());
        let ((x1, y1), (x2, y2), (mx, my)) = (at(r0), at(r0 + len), at(r0 + len + 14.0));
        c.line_round(x1, y1, x2, y2, 9.0, col.alpha(0.55));
        pr_mark(c, &str_of(p, "stage"), col, mx, my, 11.0, p.get("failing").and_then(Value::as_bool) == Some(true));
    }
    text.draw(c, &Style::din(44.0, WHITE), cx, cy + 15.0, &n.to_string(), Align::Center);
    // The rows: each named repository, then the rest together, oldest first.
    let mut groups: Vec<(String, Rgba, Vec<&Value>)> =
        named.iter().map(|(name, label, col)| (if label.is_empty() { name.clone() } else { label.clone() }, *col, prs.iter().copied().filter(|p| &str_of(p, "repo") == name).collect())).collect();
    groups.push(("OTHER REPOS".into(), GREY, prs.iter().copied().filter(|p| !named.iter().any(|n| n.0 == str_of(p, "repo"))).collect()));
    for (i, (label, col, items)) in groups.iter().filter(|g| !g.2.is_empty()).take(3).enumerate() {
        let y = oy + 62.0 + i as f32 * 104.0;
        text.draw(c, &Style::din(18.0, *col).spacing(3.0), ox + 400.0, y, label, Align::Left);
        text.draw(c, &Style::din(34.0, WHITE), ox + 836.0, y + 2.0, &items.len().to_string(), Align::Right);
        for (j, p) in items.iter().take(10).enumerate() {
            pr_mark(c, &str_of(p, "stage"), *col, ox + 414.0 + j as f32 * 38.0, y + 40.0, 14.0, p.get("failing").and_then(Value::as_bool) == Some(true));
        }
        if items.len() > 10 {
            text.draw(c, &Style::din(18.0, LABEL), ox + 836.0, y + 47.0, &format!("+{}", items.len() - 10), Align::Right);
        }
    }
}

/// Above this many open pull requests the ring gets crowded, and the age strip takes its place.
const RING_MAX: usize = 12;

fn pr_age(p: &Value, now: f64) -> f64 {
    let opened = p.get("opened").and_then(Value::as_str).and_then(|s| DateTime::parse_from_rfc3339(s).ok()).map(|d| d.timestamp_millis() as f64).unwrap_or(now);
    ((now - opened) / 86_400_000.0).max(0.0)
}

/// The repositories with a colour (prRepos, or the two with the most open), then the rest together, oldest first.
fn pr_groups<'a>(list: &'a [Value], repos: &Value) -> Vec<(String, Rgba, Vec<&'a Value>)> {
    const GREY: Rgba = Rgba::hex(0x8a97bb);
    let palette = [Rgba::hex(0xa98bff), Rgba::hex(0xff79c6)];
    let mut named: Vec<(String, String, Rgba)> = repos
        .as_object()
        .map(|m| m.iter().map(|(k, v)| (k.clone(), str_of(v, "label"), Rgba::parse(&str_of(v, "colour")).unwrap_or(GREY))).collect())
        .unwrap_or_default();
    if named.is_empty() {
        let mut counts: Vec<(String, usize)> = Vec::new();
        for p in list {
            let repo = str_of(p, "repo");
            match counts.iter_mut().find(|c| c.0 == repo) {
                Some(c) => c.1 += 1,
                None => counts.push((repo, 1)),
            }
        }
        counts.sort_by(|a, b| b.1.cmp(&a.1));
        named = counts.into_iter().take(2).enumerate().map(|(i, (name, _))| (name.clone(), name.to_uppercase().chars().take(14).collect(), palette[i])).collect();
    }
    let mut groups: Vec<(String, Rgba, Vec<&Value>)> = named
        .iter()
        .map(|(name, label, col)| (if label.is_empty() { name.to_uppercase() } else { label.clone() }, *col, list.iter().filter(|p| &str_of(p, "repo") == name).collect()))
        .collect();
    groups.push(("OTHER REPOS".into(), GREY, list.iter().filter(|p| !named.iter().any(|n| n.0 == str_of(p, "repo"))).collect()));
    groups.retain(|g| !g.2.is_empty());
    groups
}

/// Every open pull request on one strip, by age (today on the left, three months and more on the right), as the ring's
/// marks: colour is the repository, the shape is the stage. Pull requests of the same age stack in small columns, so
/// any number fits and the stale ones stand out at the right. Then one bar per repository, split by stage.
fn pr_overview(c: &mut Canvas, text: &mut Text, x: f32, top: f32, w: f32, h: f32, list: &[Value], repos: &Value, now: f64) {
    let groups = pr_groups(list, repos);
    let colour_of = |p: &Value| groups.iter().find(|g| g.2.iter().any(|q| std::ptr::eq(*q, p))).map_or(Rgba::hex(0x8a97bb), |g| g.1);
    // The strip: seven age buckets.
    const EDGES: [f64; 7] = [0.0, 1.0, 3.0, 7.0, 14.0, 30.0, 90.0];
    const NAMES: [&str; 7] = ["TODAY", "1 DAY", "3 DAYS", "1 WEEK", "2 WEEKS", "1 MONTH", "3 MONTHS+"];
    let bars_h = groups.len() as f32 * 30.0;
    let strip_bottom = top + h - bars_h - 34.0;
    let axis = Style::mono(13.0, DEEP).spacing(2.0);
    let bucket_w = w / 7.0;
    let mut buckets: Vec<Vec<&Value>> = vec![Vec::new(); 7];
    for p in list {
        let a = pr_age(p, now);
        let i = EDGES.iter().rposition(|&e| a >= e).unwrap_or(0);
        buckets[i].push(p);
    }
    // One mark size for the whole strip: as big as the fullest bucket allows, at most 11 px across the radius.
    // Room for the marks, under the count that tops a tall stack.
    let room_h = strip_bottom - 30.0 - top - 26.0;
    let fullest = buckets.iter().map(Vec::len).max().unwrap_or(1).max(1) as f32;
    let mut cell = 26.0f32;
    while cell > 10.0 && ((bucket_w - 8.0) / cell).floor() * (room_h / cell).floor() < fullest {
        cell -= 1.0;
    }
    let r = (cell * 0.42).min(11.0);
    let per_row = ((bucket_w - 8.0) / cell).floor().max(1.0) as usize;
    for (i, bucket) in buckets.iter_mut().enumerate() {
        let bx = x + i as f32 * bucket_w;
        // The bucket's floor and its name.
        c.line(bx + 4.0, strip_bottom - 18.0, bx + bucket_w - 4.0, strip_bottom - 18.0, 2.0, if bucket.is_empty() { Rgba::hex(0x141f38) } else { RING });
        text.draw(c, &axis.color(if i >= 4 && !bucket.is_empty() { AMBER } else { DEEP }), bx + bucket_w / 2.0, strip_bottom, NAMES[i], Align::Center);
        // Within a bucket: by repository, then oldest at the bottom.
        bucket.sort_by(|a, b| str_of(a, "repo").cmp(&str_of(b, "repo")).then(pr_age(b, now).total_cmp(&pr_age(a, now))));
        let row_w = per_row.min(bucket.len().max(1)) as f32 * cell;
        let left = bx + (bucket_w - row_w) / 2.0;
        for (j, p) in bucket.iter().enumerate() {
            let (col, row) = ((j % per_row) as f32, (j / per_row) as f32);
            let (mx, my) = (left + col * cell + cell / 2.0, strip_bottom - 30.0 - row * cell);
            pr_mark(c, &str_of(p, "stage"), colour_of(p), mx, my, r, p.get("failing").and_then(Value::as_bool) == Some(true));
        }
        if !bucket.is_empty() && bucket.len() > per_row {
            let rows = bucket.len().div_ceil(per_row) as f32;
            text.draw(c, &Style::din(16.0, LABEL), bx + bucket_w / 2.0, strip_bottom - 30.0 - rows * cell - 2.0, &bucket.len().to_string(), Align::Center);
        }
    }
    // One bar per repository: the count, and the bar split by stage.
    let stage_colour = |stage: &str, col: Rgba| match stage {
        "ready" => TEAL,
        "changes" => AMBER,
        _ => col,
    };
    let mut y = top + h - bars_h;
    let max = groups.iter().map(|g| g.2.len()).max().unwrap_or(1) as f32;
    let bar_x = x + 220.0;
    let bar_w_full = w - 220.0 - 330.0;
    for (label, col, items) in &groups {
        let name = Style::din(18.0, *col).spacing(3.0);
        let baseline = y + 20.0;
        text.draw(c, &name, x, baseline, label, Align::Left);
        text.draw(c, &Style::din(22.0, WHITE), x + 200.0, baseline + 1.0, &items.len().to_string(), Align::Right);
        let mut pen = bar_x;
        let unit = bar_w_full / max;
        for stage in ["ready", "changes", "review", "draft"] {
            let k = items.iter().filter(|p| str_of(p, "stage") == stage).count();
            if k == 0 {
                continue;
            }
            let seg = unit * k as f32 - 2.0;
            let (sx, sy) = (pen, baseline - 11.0);
            if stage == "draft" {
                c.polygon_striped(&[(sx, sy), (sx + seg, sy), (sx + seg, sy + 10.0), (sx, sy + 10.0)], TRACK, col.alpha(0.55), 6.0);
            } else {
                c.fill_rrect(sx, sy, seg, 10.0, 3.0, stage_colour(stage, *col));
            }
            pen += seg + 2.0;
        }
        // In words, at the end: what stages they are in, and any failing checks.
        let mut parts: Vec<String> = Vec::new();
        for (stage, word) in [("ready", "approved"), ("changes", "changes"), ("review", "review"), ("draft", "draft")] {
            let k = items.iter().filter(|p| str_of(p, "stage") == stage).count();
            if k > 0 {
                parts.push(format!("{k} {word}"));
            }
        }
        let summary = parts.join(" · ");
        let failing = items.iter().filter(|p| p.get("failing").and_then(Value::as_bool) == Some(true)).count();
        let words = Style::mono(14.0, LABEL).spacing(1.0);
        let right = x + w;
        if failing > 0 {
            let f = format!(" · {failing} failing");
            let fw = text.draw(c, &words.color(RED), right, baseline, &f, Align::Right);
            text.draw(c, &words, right - fw, baseline, &summary, Align::Right);
        } else {
            text.draw(c, &words, right, baseline, &summary, Align::Right);
        }
        y += 30.0;
    }
}

pub fn review(c: &mut Canvas, text: &mut Text, icons: &Icons, pulls: &Value, ring: Rgba) {
    let now = now_ms();
    c.fill(BG);
    let n = pulls["review"].as_i64().unwrap_or(0);
    let quiet = n == 0;
    let mine = pulls.get("mine").and_then(Value::as_array);
    // Many of your own open and nobody waiting on you: the open ones take the whole width, and "0 waiting" is one line.
    if let Some(list) = mine.filter(|l| quiet && l.len() > RING_MAX) {
        hud_frame(c, text, ring, false);
        source_mark(c, &icons.github);
        let x = 70.0;
        let body_top = label(c, text, x, PANEL_TOP, "YOUR OPEN PULL REQUESTS", BLUE, Some(12.0), 15.0, 5.0, LABEL);
        let num = Style::din(150.0, BLUE);
        let baseline = body_top + 10.0 + text.baseline(&num, Some(150.0));
        glow_text(c, text, &num, x, baseline, &list.len().to_string(), Align::Left, Rgba::rgba(106, 168, 255, 0.4), 26.0);
        let drafts = list.iter().filter(|p| str_of(p, "stage") == "draft").count();
        let old = list.iter().filter(|p| pr_age(p, now) >= 14.0).count();
        let sub = Style::mono(19.0, SOFT);
        let mut y = body_top + 10.0 + 150.0 + 8.0;
        for line in [format!("{drafts} {}", if drafts == 1 { "draft" } else { "drafts" }), format!("{old} open 2 weeks or more")] {
            text.draw_box(c, &sub, x, y, None, &line, Align::Left);
            y += text.normal_line(&sub) + 4.0;
        }
        let waiting = Style::mono(15.0, Rgba::hex(0x4d5d85)).spacing(3.0);
        glow_dot(c, x + 6.0, 392.0, 6.0, GREEN_QUIET, None);
        text.draw(c, &waiting, x + 26.0, 397.0, "0 WAITING FOR YOUR REVIEW", Align::Left);
        // Ends at 1770, clear of the GitHub mark in the corner.
        pr_overview(c, text, 520.0, PANEL_TOP + 20.0, 1250.0, 340.0, list, &pulls["repos"], now);
        let mins = ((now - pulls["at"].as_f64().unwrap_or(now)) / 60000.0).round().max(0.0);
        foot(c, text, &if mins < 1.0 { "UPDATED JUST NOW".to_string() } else { format!("UPDATED {mins} MIN AGO") }, false);
        return;
    }
    hud_frame(c, text, ring, true);
    // Left: waiting for your review. Nothing waiting: the half goes quiet, so the eye lands on the ring.
    let x = 70.0;
    let (tone, glow) = if n > 0 { (AMBER, Some(14.0)) } else { (TEAL, Some(12.0)) };
    let body_top = if quiet {
        label(c, text, x, PANEL_TOP, "WAITING FOR YOUR REVIEW", GREEN_QUIET, None, 15.0, 5.0, Rgba::hex(0x4d5d85))
    } else {
        label(c, text, x, PANEL_TOP, "WAITING FOR YOUR REVIEW", tone, glow, 15.0, 5.0, LABEL)
    };
    let centre = body_top + BODY_H / 2.0;
    let sub = match n {
        0 => "nobody is waiting on you".to_string(),
        1 => "one is waiting on you".to_string(),
        _ => format!("{n} are waiting on you"),
    };
    if quiet {
        big_number(c, text, x, centre, "0", &sub, GREEN_QUIET, None, 120.0, DARK);
    } else {
        big_number(c, text, x, centre, &n.to_string(), &sub, AMBER, Some((Rgba::rgba(255, 178, 36, 0.5), 30.0)), 210.0, SOFT);
        let list = pulls["reviewRepos"].as_array().cloned().unwrap_or_default();
        repo_rows(c, text, x + 300.0 + 34.0, centre, PANEL_W - 334.0, &list, AMBER);
    }
    source_mark(c, &icons.github);
    // Right: your open pull requests.
    let x = 1000.0;
    let body_top = label(c, text, x, PANEL_TOP, "YOUR OPEN PULL REQUESTS", BLUE, Some(12.0), 15.0, 5.0, LABEL);
    let centre = body_top + BODY_H / 2.0;
    match mine {
        Some(list) if list.len() > RING_MAX => pr_overview(c, text, x, body_top, PANEL_W - 80.0, BODY_H + 20.0, list, &pulls["repos"], now),
        Some(list) => pr_ring(c, text, x, centre - 165.0, list, &pulls["repos"], now),
        None => {
            let open = pulls["open"].as_i64().unwrap_or(0);
            let drafts = pulls["drafts"].as_i64().unwrap_or(0);
            let sub = if drafts > 0 { format!("{drafts} of them {}", if drafts == 1 { "is a draft" } else { "are drafts" }) } else { "none are drafts".into() };
            big_number(c, text, x, centre, &open.to_string(), &sub, BLUE, Some((Rgba::rgba(106, 168, 255, 0.4), 26.0)), 210.0, SOFT);
            let list = pulls["openRepos"].as_array().cloned().unwrap_or_default();
            repo_rows(c, text, x + 334.0, centre, PANEL_W - 334.0, &list, BLUE);
        }
    }
    let at = pulls["at"].as_f64().unwrap_or(now);
    let mins = ((now - at) / 60000.0).round().max(0.0);
    foot(c, text, &if mins < 1.0 { "UPDATED JUST NOW".to_string() } else { format!("UPDATED {mins} MIN AGO") }, false);
}

// ---- sprint ------------------------------------------------------------------------------------

fn date_at(day: &str, hour: u32) -> Option<f64> {
    let d = NaiveDate::parse_from_str(day.get(..10)?, "%Y-%m-%d").ok()?;
    Local.from_local_datetime(&d.and_hms_opt(hour, 0, 0)?).single().map(|t| t.timestamp_millis() as f64)
}

pub(crate) fn priority_colour(p: &str) -> Rgba {
    match p {
        "Urgent" => Rgba::hex(0xe8654f),
        "High" => Rgba::hex(0xffb224),
        "Medium" => Rgba::hex(0x6aa8ff),
        _ => Rgba::hex(0x33436a),
    }
}

/// Is the sprint view worth showing: a sprint with your tasks or totals.
pub fn sprint_ready(sprint: &Option<Value>) -> bool {
    sprint.as_ref().is_some_and(|s| s.get("none").and_then(Value::as_bool) != Some(true) && s.get("sprint").is_some())
}

pub fn sprint(c: &mut Canvas, text: &mut Text, icons: &Icons, data: &Value, ring: Rgba) {
    let now = now_ms();
    c.fill(BG);
    hud_frame(c, text, ring, false);
    source_mark(c, &icons.notion);
    let s = &data["sprint"];
    let end = s.get("end").and_then(Value::as_str).and_then(|d| date_at(d, 12));
    let start = s.get("start").and_then(Value::as_str).and_then(|d| date_at(d, 12));
    let days_left = end.map(|e| ((e - now) / 86_400_000.0).ceil().max(0.0) as i64);
    let (foot_line, stale) = updated(data["at"].as_f64().unwrap_or(now), now, 120.0);
    let Some(mine) = data.get("mine").filter(|m| !m.is_null()) else {
        text.draw_box(c, &Style::mono(20.0, LABEL), 960.0, 210.0, None, "Set notion.userId in config.local.json", Align::Center);
        foot(c, text, &foot_line, stale);
        return;
    };
    let tasks: Vec<&Value> = mine["tasks"].as_array().map(|a| a.iter().collect()).unwrap_or_default();
    let status = |t: &Value| str_of(t, "status");
    let priority = |t: &Value| str_of(t, "priority");
    let elapsed = match (start, end) {
        (Some(a), Some(b)) if b > a => ((now - a) / (b - a)).clamp(0.0, 1.0),
        _ => 0.0,
    };
    let is_added = |t: &Value| -> bool {
        if let Some(a) = t.get("added").and_then(Value::as_bool) {
            return a;
        }
        let created = t.get("created").and_then(Value::as_str).and_then(|c| DateTime::parse_from_rfc3339(c).ok()).map(|d| d.timestamp_millis() as f64);
        matches!((created, start), (Some(c), Some(s)) if c > s)
    };
    let rank = |p: &str| match p {
        "Urgent" => 0,
        "High" => 1,
        "Medium" => 2,
        "Low" => 3,
        _ => 4,
    };
    // By priority, then due date; no due date sorts last ("9" after any date, as the page does).
    let due_key = |t: &Value| Some(str_of(t, "due")).filter(|d| !d.is_empty()).unwrap_or_else(|| "9".into());
    let by_priority = |a: &&Value, b: &&Value| rank(&priority(a)).cmp(&rank(&priority(b))).then(due_key(a).cmp(&due_key(b)));
    let of = |name: &str| -> Vec<&Value> { tasks.iter().copied().filter(|t| status(t) == name).collect() };
    let done = of("Done");
    let mut review = of("In Review");
    review.sort_by(by_priority);
    let mut do_now: Vec<&Value> = of("In Progress").into_iter().chain(of("Today's Top 3 Priority")).collect();
    do_now.sort_by(by_priority);
    let mut next = of("Not Started");
    next.sort_by(by_priority);
    let order: Vec<&Value> = done.iter().chain(review.iter()).chain(do_now.iter()).chain(next.iter()).copied().collect();
    let today = Local::now().format("%Y-%m-%d").to_string();
    let added = tasks.iter().filter(|t| is_added(t)).count();

    // Left: the task dial. One segment per task, done first; review striped; a cyan cap for added; a white dot for overdue.
    let (cx, cy, r0, r1) = (60.0 + 330.0, 231.0, 122.0f32, 190.0f32);
    let n = order.len().max(1);
    let step = 2.0 * std::f32::consts::PI / n as f32;
    let gap = 0.05;
    let p = |r: f32, a: f32| (cx + r * a.cos(), cy + r * a.sin());
    let arc_band = |ra: f32, rb: f32, a: f32, b: f32| -> Vec<(f32, f32)> {
        // A ring segment as a polygon: straight sides, as the page draws them.
        vec![p(ra, a), p(rb, a), p(rb, b), p(ra, b)]
    };
    for (i, t) in order.iter().enumerate() {
        let a = -std::f32::consts::FRAC_PI_2 + i as f32 * step + gap / 2.0;
        let b = a + step - gap;
        let m = (a + b) / 2.0;
        let st = status(t);
        let pc = priority_colour(&priority(t));
        let fill = if st == "Done" { TEAL } else { pc };
        let opacity = if st == "Not Started" { 0.7 } else { 0.95 };
        if st == "In Review" {
            c.polygon_striped(&arc_band(r0, r1, a, b), pc.alpha(opacity), Rgba::hex(0x0b1020).alpha(0.38 * opacity), 9.0);
        } else {
            c.polygon(&arc_band(r0, r1, a, b), fill.alpha(opacity));
        }
        if st == "Done" {
            c.polygon(&arc_band(r0, r0 + 12.0, a, b), pc);
        }
        if is_added(t) {
            c.polygon(&arc_band(r1 + 5.0, r1 + 11.0, a, b), CYAN);
        }
        let due = str_of(t, "due");
        if st != "Done" && !due.is_empty() && due.as_str() < today.as_str() {
            let (dx, dy) = p(r1 + 24.0, m);
            c.circle(dx, dy, 4.5, WHITE);
        }
    }
    text.draw(c, &Style::din(74.0, WHITE), cx, cy + 22.0, &days_left.map_or("--".into(), |d| d.to_string()), Align::Center);
    text.draw(c, &Style::mono(13.0, LABEL).spacing(5.0), cx, cy + 54.0, if days_left == Some(1) { "DAY LEFT" } else { "DAYS LEFT" }, Align::Center);

    // Right: pace. Sprint time as a bar; under it every task, closed ones green; the dashed line is where even work would be.
    let (x, w) = (860.0, 960.0);
    let lab = Style::mono(13.0, LABEL).spacing(5.0);
    let big = Style::din(34.0, WHITE);
    let pl = |c: &mut Canvas, text: &mut Text, top: f32, parts: &[(&str, Style)], right: Option<(&str, Style)>| {
        let baseline = top + text.baseline(&big, Some(34.0));
        let mut pen = x;
        for (s, st) in parts {
            pen += text.draw(c, st, pen, baseline, s, Align::Left) + 16.0;
        }
        if let Some((s, st)) = right {
            text.draw(c, &st, x + w, baseline, s, Align::Right);
        }
    };
    let pct_time = format!("{}%", (elapsed * 100.0).round());
    pl(c, text, 62.0, &[("SPRINT TIME", lab), (&pct_time, big)], None);
    c.fill_rrect(x, 108.0, w, 30.0, 15.0, TRACK);
    c.fill_rrect_gradient(x, 108.0, w * elapsed as f32, 30.0, 15.0, Rgba::hex(0x2b5bb8), Rgba::hex(0x6aa8ff), true);
    let pct = if tasks.is_empty() { 0 } else { (done.len() as f64 / tasks.len() as f64 * 100.0).round() as i64 };
    let gap_to_pace = (elapsed * tasks.len() as f64).round() as i64 - done.len() as i64;
    let pace = match gap_to_pace {
        g if g > 0 => (format!("{g} BEHIND"), AMBER),
        g if g < 0 => (format!("{} AHEAD", -g), TEAL),
        _ => ("ON PACE".to_string(), LABEL),
    };
    let pct_text = format!("{pct}%");
    let of_text = format!("{} OF {}", done.len(), tasks.len());
    pl(c, text, 184.0, &[("TASKS CLOSED", lab), (&pct_text, big.color(TEAL)), (&of_text, lab.spacing(3.0))], Some((&pace.0, big.color(pace.1).spacing(3.0))));
    let bars = order.len().max(1) as f32;
    let bw = (w - 5.0 * (bars - 1.0)) / bars;
    for (i, t) in order.iter().enumerate() {
        let bx = x + i as f32 * (bw + 5.0);
        c.fill_rrect(bx, 230.0, bw, 64.0, 5.0, if status(t) == "Done" { TEAL } else { NAVY });
        if is_added(t) {
            c.fill_rrect4(bx, 230.0 + 64.0 - 5.0, bw, 5.0, [0.0, 0.0, 5.0f32.min(bw / 2.0), 5.0f32.min(bw / 2.0)], CYAN);
        }
    }
    let line_x = x + w * elapsed as f32 - 1.0 + 1.5;
    c.polyline(&[(line_x, 216.0), (line_x, 308.0)], 3.0, WHITE, Some((9.0, 6.0)), false);
    // Added since the sprint began, and per day.
    let add_style = Style::din(54.0, CYAN);
    let baseline = 328.0 + text.baseline(&add_style, Some(54.0));
    let pen = x + text.draw(c, &add_style, x, baseline, &format!("{}{added}", if added > 0 { "+" } else { "" }), Align::Left) + 22.0;
    text.draw(c, &lab, pen, baseline, "ADDED SINCE MON 12:00", Align::Left);
    added_by_day(c, text, &tasks, s, &is_added, now, x + w - 70.0, 328.0 + 54.0 + 30.0);
    foot(c, text, &foot_line, stale);
}

/// Tasks added per day of the sprint as small cyan bars, the count above and the weekday below. Right edge at `right`,
/// bottom at `bottom`.
fn added_by_day(c: &mut Canvas, text: &mut Text, tasks: &[&Value], s: &Value, is_added: &dyn Fn(&Value) -> bool, now: f64, right: f32, bottom: f32) {
    let (Some(start), Some(end)) = (s.get("start").and_then(Value::as_str), s.get("end").and_then(Value::as_str)) else { return };
    let (Some(day0), Some(day_end)) = (date_at(start, 0), date_at(end, 0)) else { return };
    let days = ((day_end - day0) / 86_400_000.0).round() as i64;
    if !(1..=21).contains(&days) {
        return;
    }
    let dated: Vec<&&Value> = tasks.iter().filter(|t| t.get("created").is_some_and(|c| !c.is_null()) && is_added(t)).collect();
    if dated.is_empty() && tasks.iter().any(|t| is_added(t)) {
        return;
    }
    let mut counts = vec![0i64; days as usize];
    for t in dated {
        if let Some(created) = t.get("created").and_then(Value::as_str).and_then(|c| DateTime::parse_from_rfc3339(c).ok()) {
            let local = created.with_timezone(&Local);
            if let Some(midnight) = date_at(&local.format("%Y-%m-%d").to_string(), 0) {
                let i = ((midnight - day0) / 86_400_000.0).round() as i64;
                if (0..days).contains(&i) {
                    counts[i as usize] += 1;
                }
            }
        }
    }
    let today = date_at(&Local::now().format("%Y-%m-%d").to_string(), 0).map_or(0, |t| ((t - day0) / 86_400_000.0).round() as i64);
    let _ = now;
    let max = *counts.iter().max().unwrap_or(&1).max(&1) as f32;
    let (w, gap, h_max, top) = (40.0, 22.0, 46.0, 20.0);
    let base_rel = top + h_max;
    let width = days as f32 * (w + gap) - gap;
    let (ox, oy) = (right - width, bottom - (base_rel + 26.0));
    let base = oy + base_rel;
    for (i, &n) in counts.iter().enumerate() {
        let bx = ox + i as f32 * (w + gap);
        let letter = ["S", "M", "T", "W", "T", "F", "S"][(chrono::DateTime::from_timestamp_millis((day0 + i as f64 * 86_400_000.0) as i64)
            .map(|d| d.with_timezone(&Local).format("%w").to_string().parse::<usize>().unwrap_or(0))
            .unwrap_or(0))];
        if i as i64 > today {
            c.circle(bx + w / 2.0, base - 2.0, 2.5, Rgba::hex(0x33436a));
        } else {
            c.fill_rrect(bx, base - 3.0, w, 3.0, 1.5, NAVY);
            if n > 0 {
                let h = (n as f32 / max * h_max).max(4.0);
                c.fill_rrect(bx, base - h, w, h, 4.0, CYAN.alpha(if i as i64 == today { 1.0 } else { 0.75 }));
                text.draw(c, &Style::mono(15.0, INK).bold(), bx + w / 2.0, base - h - 6.0, &n.to_string(), Align::Center);
            }
        }
        let colour = if i as i64 == today { INK } else { DARK };
        text.draw(c, &Style::mono(13.0, colour).spacing(1.0), bx + w / 2.0, base + 20.0, letter, Align::Center);
    }
}

// ---- calendar ----------------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct Event {
    pub title: String,
    pub s: f64,
    pub e: f64,
    pub people: i64,
    pub video: bool,
}

/// Today's events (not all-day), in order.
pub fn todays_events(calendar: &Option<Value>) -> Vec<Event> {
    let Some(cal) = calendar else { return Vec::new() };
    let day0 = date_at(&Local::now().format("%Y-%m-%d").to_string(), 0).unwrap_or(0.0);
    let day1 = day0 + 86_400_000.0;
    let parse = |v: Option<&Value>| v.and_then(Value::as_str).and_then(|s| DateTime::parse_from_rfc3339(s).ok()).map(|d| d.timestamp_millis() as f64);
    let mut out: Vec<Event> = cal
        .get("events")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter(|e| e.get("allDay").and_then(Value::as_bool) != Some(true))
                .filter_map(|e| {
                    let (s, end) = (parse(e.get("start"))?, parse(e.get("end"))?);
                    (s < day1 && end > day0).then(|| Event {
                        title: str_of(e, "title"),
                        s,
                        e: end,
                        people: e.get("people").and_then(Value::as_i64).unwrap_or(0),
                        video: e.get("video").and_then(Value::as_bool) == Some(true),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by(|a, b| a.s.total_cmp(&b.s));
    out
}

pub fn calendar_fresh(calendar: &Option<Value>) -> bool {
    calendar.as_ref().is_some_and(|c| now_ms() - c["at"].as_f64().unwrap_or(0.0) < 12.0 * 3_600_000.0)
}

pub fn clock_of(ms: f64) -> String {
    chrono::DateTime::from_timestamp_millis(ms as i64).map(|d| d.with_timezone(&Local).format("%H:%M").to_string()).unwrap_or_default()
}

/// One fact row: a name on the left, a value on the right, a hairline under it. Returns the next top.
fn fact_row(c: &mut Canvas, text: &mut Text, x: f32, top: f32, width: f32, left: &str, bold: &str, rest: &str) -> f32 {
    let style = Style::mono(17.0, SOFT);
    let line = text.normal_line(&style);
    let y = top + 6.0;
    text.draw_box(c, &style, x, y, None, left, Align::Left);
    let rest_w = if rest.is_empty() { 0.0 } else { text.width(&style, &format!(" {rest}")) };
    if !rest.is_empty() {
        text.draw_box(c, &style, x + width, y, None, &format!(" {rest}"), Align::Right);
    }
    text.draw_box(c, &style.bold().color(INK), x + width - rest_w, y, None, bold, Align::Right);
    c.fill_rect(x, y + line + 6.0, width, 1.0, Rgba::hex(0x101a30));
    y + line + 6.0 + 1.0
}

pub fn calendar(c: &mut Canvas, text: &mut Text, cal: &Value, ring: Rgba) {
    let now = now_ms();
    c.fill(BG);
    hud_frame(c, text, ring, true);
    let events = todays_events(&Some(cal.clone()));
    let cur = events.iter().find(|e| e.s <= now && now < e.e);
    let next = events.iter().find(|e| e.s > now);
    let mins = |ms: f64| (ms / 60000.0).ceil().max(0.0) as i64;
    let (big, sub, tone, lab) = if let Some(e) = cur {
        (mins(e.e - now).to_string(), "min left in this meeting", AMBER, "IN A MEETING")
    } else if let Some(e) = next {
        let m = mins(e.s - now);
        let (big, sub) = if m >= 120 { (((m as f64) / 60.0).round().to_string(), "hours to go") } else { (m.to_string(), "min to go") };
        (big, sub, if m <= 10 { AMBER } else { BLUE }, "NEXT MEETING")
    } else {
        ("0".into(), "meetings left today", TEAL, "NOTHING MORE TODAY")
    };
    let x = 70.0;
    let glow = if tone == AMBER { 14.0 } else { 12.0 };
    let body_top = label(c, text, x, PANEL_TOP, lab, tone, Some(glow), 15.0, 5.0, LABEL);
    let centre = body_top + BODY_H / 2.0;
    let num_glow = if tone == AMBER { Rgba::rgba(255, 178, 36, 0.5) } else if tone == TEAL { Rgba::rgba(111, 220, 140, 0.35) } else { Rgba::rgba(106, 168, 255, 0.4) };
    big_number(c, text, x, centre, &big, sub, tone, Some((num_glow, if tone == AMBER { 30.0 } else { 26.0 })), 210.0, SOFT);
    // The facts beside it: the meeting in focus, when, who, and what comes after.
    let fx = x + 334.0;
    let fw = PANEL_W - 334.0;
    let focus = cur.or(next);
    let after = if cur.is_some() { next } else { events.iter().find(|e| e.s > next.map_or(0.0, |n| n.s)) };
    let title_style = Style::mono(30.0, WHITE).bold();
    let mut rows: Vec<(String, String, String)> = Vec::new();
    let title_lines = match focus {
        Some(f) => text.wrap(&title_style, &f.title, fw, 2),
        None => text.wrap(&title_style, "Nothing left on today's calendar", fw, 2),
    };
    if let Some(f) = focus {
        if f.people > 0 {
            rows.push(("PEOPLE".into(), f.people.to_string(), String::new()));
        }
        if f.video {
            rows.push(("JOIN".into(), "VIDEO CALL".into(), String::new()));
        }
        if let Some(a) = after {
            rows.push(("THEN".into(), clock_of(a.s), a.title.chars().take(22).collect()));
        }
    }
    let dates = Style::mono(16.0, LABEL).spacing(3.0);
    let row_h = text.normal_line(&Style::mono(17.0, SOFT)) + 13.0;
    let total = title_lines.len() as f32 * 34.5 + 6.0 + if focus.is_some() { text.normal_line(&dates) + 10.0 } else { 0.0 } + rows.len() as f32 * (row_h + 2.0);
    let mut y = centre - total / 2.0;
    for l in &title_lines {
        text.draw_box(c, &title_style, fx, y, Some(34.5), l, Align::Left);
        y += 34.5;
    }
    y += 6.0;
    if let Some(f) = focus {
        text.draw_box(c, &dates, fx, y, None, &format!("{} TO {}", clock_of(f.s), clock_of(f.e)), Align::Left);
        y += text.normal_line(&dates) + 10.0;
    }
    for (l, b, rest) in &rows {
        y = fact_row(c, text, fx, y, fw, l, b, rest) + 2.0;
    }

    // Right: the day as a strip with a marker for now, then the list.
    let x = 1000.0;
    let line_top = label(c, text, x, PANEL_TOP, "TODAY", BLUE, Some(12.0), 15.0, 5.0, LABEL) + 2.0;
    let hour = |ms: f64| chrono::DateTime::from_timestamp_millis(ms as i64).map(|d| d.with_timezone(&Local).hour()).unwrap_or(0);
    let first = events.first().map_or(8, |e| hour(e.s).min(8));
    let last = events.last().map_or(18, |e| (hour(e.e) + 1).max(18));
    let t0 = date_at(&Local::now().format("%Y-%m-%d").to_string(), first).unwrap_or(now);
    let span0 = (last - first) as f64 * 3_600_000.0;
    let pos = |ms: f64| (((ms - t0) / span0) as f32).clamp(0.0, 1.0) * PANEL_W;
    c.fill_rrect(x, line_top + 10.0, PANEL_W, 18.0, 9.0, TRACK);
    for e in &events {
        let (bx, bw) = (x + pos(e.s), (pos(e.e) - pos(e.s)).max(0.008 * PANEL_W));
        if now >= e.e {
            c.fill_rrect(bx, line_top + 10.0, bw, 18.0, 5.0, Rgba::hex(0x3a4d78).alpha(0.7));
        } else if Some(e.s) == cur.map(|c| c.s) {
            c.glow(bx, line_top + 10.0, bw, 18.0, 12.0, AMBER, |l| l.fill_rrect(bx, line_top + 10.0, bw, 18.0, 5.0, Rgba::hex(0xffffff)));
            c.fill_rrect(bx, line_top + 10.0, bw, 18.0, 5.0, AMBER);
        } else {
            c.fill_rrect(bx, line_top + 10.0, bw, 18.0, 5.0, BLUE.alpha(0.9));
        }
    }
    let mut h = first;
    while h <= last {
        let hx = x + pos(t0 + (h - first) as f64 * 3_600_000.0);
        text.draw_box(c, &Style::mono(13.0, DEEP).spacing(2.0), hx, line_top + 42.0, None, &format!("{h:02}"), Align::Center);
        h += 2;
    }
    if now >= t0 && now <= t0 + span0 {
        c.fill_rect(x + pos(now), line_top + 2.0, 2.0, 34.0, INK);
    }
    let mut y = line_top + 62.0 + 14.0;
    if events.is_empty() {
        text.draw_box(c, &Style::mono(16.0, DARK).spacing(2.0), x, y, None, "NO MEETINGS TODAY", Align::Left);
    }
    let row = Style::mono(19.0, ROW_NAME);
    let line = text.normal_line(&row);
    for e in events.iter().take(6) {
        let past = now >= e.e;
        let is_cur = Some(e.s) == cur.map(|c| c.s);
        let a = if past { 0.4 } else { 1.0 };
        let (tc, nc) = if is_cur { (AMBER, AMBER) } else { (LABEL, ROW_NAME) };
        text.draw_box(c, &row.color(tc.alpha(a)).spacing(1.0), x, y, None, &format!("{} - {}", clock_of(e.s), clock_of(e.e)), Align::Left);
        let name = text.fit(&row, &e.title, PANEL_W - 172.0 - 66.0 - 24.0);
        text.draw_box(c, &row.color(nc.alpha(a)), x + 172.0 + 12.0, y, None, &name, Align::Left);
        let d = Style::mono(15.0, DARK.alpha(a));
        text.draw(c, &d, x + PANEL_W, y + text.baseline(&row, None), &format!("{} min", ((e.e - e.s) / 60000.0).round()), Align::Right);
        y += line + 13.0;
    }
    if events.len() > 6 {
        text.draw_box(c, &Style::mono(16.0, DARK).spacing(2.0), x, y, None, &format!("+ {} MORE", events.len() - 6), Align::Left);
    }
    let age = ((now - cal["at"].as_f64().unwrap_or(now)) / 60000.0).round().max(0.0);
    let line = if age < 2.0 { "UPDATED JUST NOW".to_string() } else if age < 120.0 { format!("UPDATED {age} MIN AGO") } else { format!("UPDATED {} HOURS AGO", (age / 60.0).round()) };
    foot(c, text, &line, false);
}

// ---- the meeting alert ---------------------------------------------------------------------------

pub fn meeting(c: &mut Canvas, text: &mut Text, e: &Event, secs: f64) {
    let now = now_ms();
    c.fill(BG);
    // The pulsing amber frame, with a glow outside and a softer one inside.
    let a = pulse(secs, 1.4);
    c.glow(10.0, 10.0, 1900.0, 442.0, 30.0, Rgba::rgba(255, 178, 36, 0.45 * a), |l| {
        l.fill_rrect(10.0, 10.0, 1900.0, 442.0, 10.0, Rgba::hex(0xffffff));
    });
    c.fill_rrect(10.0, 10.0, 1900.0, 442.0, 10.0, BG);
    c.glow(13.0, 13.0, 1894.0, 436.0, 40.0, Rgba::rgba(255, 178, 36, 0.14 * a), |l| {
        // An inset glow: the frame's band, blurred inwards.
        l.fill_rrect(0.0, 0.0, 1920.0, 13.0, 0.0, Rgba::hex(0xffffff));
        l.fill_rrect(0.0, 449.0, 1920.0, 13.0, 0.0, Rgba::hex(0xffffff));
        l.fill_rrect(0.0, 0.0, 13.0, 462.0, 0.0, Rgba::hex(0xffffff));
        l.fill_rrect(1907.0, 0.0, 13.0, 462.0, 0.0, Rgba::hex(0xffffff));
    });
    c.ring_rrect(11.5, 11.5, 1897.0, 439.0, 10.0, 3.0, AMBER.alpha(a));
    // Left: "MEETING IN" and the countdown.
    let left = e.s - now;
    let secs_left = (left / 1000.0).ceil().max(0.0) as i64;
    let lab_style = Style::mono(22.0, AMBER).spacing(8.0);
    let lab_line = text.normal_line(&lab_style);
    let total = lab_line + 6.0 + 10.0 + 230.0;
    let top = (462.0 - total) / 2.0;
    glow_dot(c, 90.0 + 6.0, top + lab_line / 2.0, 6.0, AMBER, Some((AMBER, 14.0)));
    text.draw_box(c, &lab_style, 90.0 + 26.0, top, None, if left > 0.0 { "MEETING IN" } else { "STARTING NOW" }, Align::Left);
    let num = if left > 0.0 { format!("{:02}:{:02}", secs_left / 60, secs_left % 60) } else { "NOW".into() };
    let num_style = Style::din(240.0, AMBER).spacing(4.0);
    let baseline = top + lab_line + 16.0 + text.baseline(&num_style, Some(230.0));
    glow_text(c, text, &num_style, 90.0, baseline, &num, Align::Left, Rgba::rgba(255, 178, 36, 0.55), 36.0);
    // Right: the title, the time, the facts.
    let title_style = Style::mono(64.0, INK).bold();
    let lines = text.wrap(&title_style, &e.title, 930.0, 2);
    let time_style = Style::mono(28.0, FAINT).spacing(6.0);
    let facts_style = Style::mono(26.0, SOFT).spacing(3.0);
    let has_facts = e.people > 0 || e.video;
    let total = lines.len() as f32 * 70.0 + 16.0 + text.normal_line(&time_style) + if has_facts { 16.0 + text.normal_line(&facts_style) } else { 0.0 };
    let mut y = (462.0 - total) / 2.0;
    for l in &lines {
        text.draw_box(c, &title_style, 900.0, y, Some(70.0), l, Align::Left);
        y += 70.0;
    }
    y += 16.0;
    text.draw_box(c, &time_style, 900.0, y, None, &format!("{} TO {}", clock_of(e.s), clock_of(e.e)), Align::Left);
    y += text.normal_line(&time_style) + 16.0;
    if has_facts {
        let baseline = y + text.baseline(&facts_style, None);
        let mut pen = 900.0;
        if e.people > 0 {
            pen += text.draw(c, &facts_style.color(AMBER), pen, baseline, &e.people.to_string(), Align::Left);
            pen += text.draw(c, &facts_style, pen, baseline, " PEOPLE", Align::Left);
        }
        if e.video {
            if e.people > 0 {
                pen += text.draw(c, &facts_style, pen, baseline, "  ·  ", Align::Left);
            }
            text.draw(c, &facts_style, pen, baseline, "VIDEO CALL", Align::Left);
        }
    }
}
