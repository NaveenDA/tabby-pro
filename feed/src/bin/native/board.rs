//! The board: what Claude Code is doing. The work map graph is gone; the two sides take the room. Left, the session in focus:
//! its title, its state, what it is doing and what it did. Right, what waits for you, the model and context, your usage
//! limits, and every session.

use crate::gfx::{Canvas, Rgba};
use crate::look::*;
use crate::state::*;
use crate::text::{Align, Style, Text};

pub const LEFT: f32 = 64.0;
pub const RIGHT: f32 = 1016.0;
pub const PANEL: f32 = 840.0;
/// "Session titles and file names" unticked: the page's filter: blur(9px), whose 9 px is the standard deviation itself.
const PRIVATE_BLUR: f32 = 9.0;

pub struct Item {
    pub session: Session,
    pub st: SessionState,
}

/// What the board will show, worked out once per frame; the host also uses it (a question waiting, nothing open).
pub struct Summary {
    pub items: Vec<Item>,
    pub focus: Option<usize>,
    pub waiting: usize,
    pub finished: usize,
    /// The busiest state across the sessions, for the pet.
    pub mood: Kind,
}

pub fn summary(state: &State, now: f64, pin: &str) -> Summary {
    let mut items: Vec<Item> = state.sessions.values().map(|s| Item { session: s.clone(), st: state_of(s, now) }).collect();
    items.sort_by(|a, b| a.session.id.cmp(&b.session.id));
    let has = |k: Kind| items.iter().any(|x| x.st.kind == k);
    let mood = [Kind::Ask, Kind::Error, Kind::Work, Kind::Done, Kind::Ready].into_iter().find(|&k| has(k)).unwrap_or(Kind::Idle);
    // The one to look at: sessions waiting for you (longest first) and sessions at work take turns; with neither, the latest.
    let mut waiting: Vec<usize> = (0..items.len()).filter(|&i| items[i].st.kind == Kind::Ask).collect();
    waiting.sort_by(|&a, &b| items[a].st.turn_since.total_cmp(&items[b].st.turn_since));
    let mut working: Vec<usize> = (0..items.len()).filter(|&i| items[i].st.kind == Kind::Work).collect();
    working.sort_by(|&a, &b| items[b].session.at.total_cmp(&items[a].session.at));
    let latest = (0..items.len()).max_by(|&a, &b| items[a].session.at.total_cmp(&items[b].session.at));
    let candidates: Vec<usize> = waiting.iter().chain(working.iter()).copied().collect();
    let pinned = if pin.is_empty() { None } else { (0..items.len()).find(|&i| title_of(&items[i].session).to_lowercase().contains(pin)) };
    let focus = pinned.or_else(|| match candidates.len() {
        0 => latest,
        1 => Some(candidates[0]),
        n => Some(candidates[((now / ROTATE_MS).floor() as usize) % n]),
    });
    let finished = items.iter().filter(|x| x.st.kind == Kind::Done).count();
    Summary { waiting: waiting.len(), finished, focus, mood, items }
}

fn kind_colour(k: Kind) -> Rgba {
    match k {
        Kind::Ask => AMBER,
        Kind::Done => TEAL,
        Kind::Error => RED,
        Kind::Idle => FAINT,
        Kind::Work | Kind::Ready => BLUE,
    }
}

/// Segments of one line in two styles, as the page's `<b>` inside a faint line. Returns the end x.
fn runs(c: &mut Canvas, text: &mut Text, x: f32, baseline: f32, max: f32, parts: &[(String, Style)]) -> f32 {
    let mut pen = x;
    for (s, style) in parts {
        let room = x + max - pen;
        if room <= 0.0 {
            break;
        }
        let fitted = text.fit(style, s, room);
        pen += text.draw(c, style, pen, baseline, &fitted, Align::Left);
    }
    pen
}

pub fn draw(c: &mut Canvas, text: &mut Text, state: &State, sum: &Summary, now: f64, secs: f64) {
    c.fill(BG);
    let alert = sum.waiting > 0;
    hud_frame(c, text, if alert { RING_ALERT } else { RING }, true);
    let Some(fi) = sum.focus else {
        text.draw_box(c, &Style::mono(26.0, FAINT), 960.0, 200.0, None, "Waiting for a Claude Code session. Type /lot in one.", Align::Center);
        return;
    };
    let names = state.show.names;
    let focus = &sum.items[fi];
    let (s, st) = (&focus.session, &focus.st);
    let kind = st.kind;

    // ---- left: the session in focus ----
    let x = LEFT;
    let title_style = Style::mono(34.0, INK).bold();
    let title = text.fit(&title_style, &title_of(s), PANEL);
    text.draw_box(c, &title_style, x, 34.0, None, &title, Align::Left);
    let folder = s.cwd.split('/').filter(|p| !p.is_empty()).last().unwrap_or("").to_string();
    if !s.title.is_empty() {
        text.draw_box(c, &Style::mono(16.0, FAINT), x, 78.0, None, &folder, Align::Left);
    }
    if !names {
        c.blur_region(x - 4.0, 30.0, PANEL + 8.0, 70.0, PRIVATE_BLUR);
    }
    // The state: a dot and the word, 58 px, wide spaced.
    let word_style = Style::mono(58.0, match kind {
        Kind::Ask => AMBER,
        Kind::Done => TEAL,
        Kind::Error => RED,
        Kind::Idle => FAINT,
        _ => INK,
    })
    .bold()
    .spacing(8.0);
    let line = text.normal_line(&word_style);
    let mid = 112.0 + line / 2.0;
    let dot_alpha = match kind {
        Kind::Work => pulse(secs, 1.1),
        Kind::Ask => pulse(secs, 0.8),
        _ => 1.0,
    };
    let dot = kind_colour(kind).alpha(dot_alpha);
    let glow = match kind {
        Kind::Work => Some((GLOW, 16.0)),
        Kind::Ask => Some((AMBER, 22.0)),
        Kind::Done => Some((TEAL, 14.0)),
        Kind::Error => Some((RED, 16.0)),
        _ => None,
    };
    glow_dot(c, x + 11.0, mid, 11.0, dot, glow);
    text.draw_box(c, &word_style, x + 22.0 + 18.0, 112.0, None, kind.word(), Align::Left);

    // What it is doing now, large, with how long.
    let (took, what) = match kind {
        Kind::Ask => (format!("WAITING FOR YOU · {}", span(now - st.turn_since).to_uppercase()), s.entries.last().map(|e| e.label.clone()).unwrap_or_default()),
        Kind::Done => (format!("FINISHED {}", ago(now - st.turn_since).to_uppercase()), "Its answer is ready. Nothing is blocked.".into()),
        _ => match (&st.running, &st.last_tool) {
            (Some(r), _) => (format!("{} · {}", station_name(&r.station).to_uppercase(), span(now - r.started_at).to_uppercase()), r.label.clone()),
            (None, Some(t)) => (format!("LAST ACTION · {}", ago(now - t.ended_at.unwrap_or(t.started_at)).to_uppercase()), t.label.clone()),
            _ => (String::new(), String::new()),
        },
    };
    let took_style = Style::mono(15.0, FAINT).spacing(3.0);
    text.draw_box(c, &took_style, x, 196.0, None, &took, Align::Left);
    let what_top = 196.0 + text.normal_line(&took_style) + 6.0;
    let what_style = Style::mono(24.0, if kind == Kind::Ask { AMBER } else { INK });
    for (i, l) in text.wrap(&what_style, &what.replace('\n', " "), PANEL, 2).iter().enumerate() {
        text.draw_box(c, &what_style, x, what_top + i as f32 * 31.2, Some(31.2), l, Align::Left);
    }
    if !names {
        c.blur_region(x - 4.0, what_top, PANEL + 8.0, 64.0, PRIVATE_BLUR);
    }

    // The three actions before it.
    let acts: Vec<&Entry> =
        s.entries.iter().filter(|e| e.station != "model" && e.station != "you" && Some(&e.id) != st.running.as_ref().map(|r| &r.id)).rev().take(3).collect();
    for (i, e) in acts.iter().enumerate() {
        let top = 298.0 + i as f32 * 30.0;
        let (lb, tm, stc) = match e.status.as_str() {
            "run" => (INK, INK, BLUE),
            "err" => (RED, FAINT, RED),
            _ => (FAINT, FAINT, BLUE),
        };
        let row = Style::mono(17.0, FAINT);
        let took = if e.status == "run" { span(now - e.started_at) } else { e.ended_at.map(|end| span(end - e.started_at)).unwrap_or_default() };
        let tm_w = text.width(&row, &took);
        text.draw_box(c, &row.color(stc), x, top, Some(30.0), &station_name(&e.station).to_uppercase(), Align::Left);
        let label = text.fit(&row, &e.label.replace('\n', " "), PANEL - 88.0 - 14.0 - tm_w - 14.0);
        text.draw_box(c, &row.color(lb), x + 88.0 + 14.0, top, Some(30.0), &label, Align::Left);
        text.draw_box(c, &row.color(tm), x + PANEL, top, Some(30.0), &took, Align::Right);
    }
    if !names && !acts.is_empty() {
        c.blur_region(x + 96.0, 298.0, PANEL - 180.0, 90.0, PRIVATE_BLUR);
    }

    // Facts from the session's own status line: cost, time, lines, cache, pull request.
    let stat = state.statuses.get(&s.id).filter(|x| now - x.at < 90_000.0);
    if let Some(x) = stat {
        let faint = Style::mono(15.0, FAINT).spacing(1.0);
        let b = faint.bold().color(INK);
        let sep = ("  ·  ".to_string(), faint);
        let mut parts: Vec<Vec<(String, Style)>> = Vec::new();
        if let Some(cost) = x.cost {
            parts.push(vec![(format!("${cost:.2}"), b)]);
        }
        if let Some(d) = x.duration_ms {
            parts.push(vec![(hm(d), b)]);
        }
        if x.added.unwrap_or(0.0) > 0.0 || x.removed.unwrap_or(0.0) > 0.0 {
            parts.push(vec![(format!("+{}", x.added.unwrap_or(0.0)), b), (format!(" −{}", x.removed.unwrap_or(0.0)), faint)]);
        }
        if let Some((warm, expires)) = x.cache {
            let left = expires.map(|e| e * 1000.0 - now).unwrap_or(0.0);
            parts.push(if warm && left > 0.0 { vec![("CACHE ".into(), faint), (hm(left), b)] } else { vec![("CACHE COLD".into(), faint)] });
        }
        if let Some((n, state)) = &x.pr {
            parts.push(vec![(format!("PR #{n} {}", state.to_uppercase()).trim().to_string(), faint)]);
        }
        let mut line: Vec<(String, Style)> = Vec::new();
        for (i, p) in parts.into_iter().enumerate() {
            if i > 0 {
                line.push(sep.clone());
            }
            line.extend(p);
        }
        let baseline = 424.0 + text.baseline(&faint, None);
        runs(c, text, LEFT, baseline, PANEL, &line);
    }

    // ---- right: you ----
    let x = RIGHT;
    let calm = sum.finished > 0;
    let headline = if sum.waiting > 0 {
        format!("{} WAITING FOR YOU", sum.waiting)
    } else if calm {
        format!("{} {} READY", sum.finished, if sum.finished == 1 { "ANSWER" } else { "ANSWERS" })
    } else {
        format!("{} {}", sum.items.len(), if sum.items.len() == 1 { "SESSION" } else { "SESSIONS" })
    };
    let head_colour = if alert { AMBER } else if calm { TEAL } else { INK };
    text.draw_box(c, &Style::mono(34.0, head_colour).bold(), x, 34.0, None, &headline, Align::Left);
    let ctx = stat.and_then(|x| x.ctx).or(s.context);
    let model = stat.and_then(|x| x.model.clone()).unwrap_or_else(|| s.model.clone());
    let model_line = [model, ctx.map(|v| format!("{}% CONTEXT", v.round())).unwrap_or_default()].into_iter().filter(|v| !v.is_empty()).collect::<Vec<_>>().join(" · ").to_uppercase();
    let small = Style::mono(15.0, FAINT).spacing(3.0);
    let model_line = text.fit(&small, &model_line, PANEL);
    text.draw_box(c, &small, x, 84.0, None, &model_line, Align::Left);
    if let Some(v) = ctx {
        let pct = v.clamp(0.0, 100.0);
        c.fill_rrect(x, 112.0, PANEL, 8.0, 4.0, TRACK);
        c.fill_rrect(x, 112.0, PANEL * pct as f32 / 100.0, 8.0, 4.0, level(pct));
    }
    let has_limits = state.five.is_some() || state.seven.is_some();
    if has_limits {
        let w = (PANEL - 28.0) / 2.0;
        for (i, (key, lim)) in [("5H", state.five), ("7D", state.seven)].into_iter().enumerate() {
            let lx = x + i as f32 * (w + 28.0);
            let style = Style::mono(15.0, FAINT).spacing(1.0);
            text.draw_box(c, &style, lx, 138.0, Some(26.0), key, Align::Left);
            let track_x = lx + 26.0 + 10.0;
            let track_w = w - 26.0 - 10.0 - 10.0 - 112.0;
            c.fill_rrect(track_x, 138.0 + 9.0, track_w, 8.0, 4.0, TRACK);
            let value = match lim {
                None => "--".to_string(),
                Some(l) => {
                    let over = l.resets_at > 0.0 && l.resets_at * 1000.0 < now;
                    let pct = if over { 0.0 } else { l.pct.round().clamp(0.0, 100.0) };
                    c.fill_rrect(track_x, 138.0 + 9.0, track_w * pct as f32 / 100.0, 8.0, 4.0, level(pct));
                    let reset = if l.resets_at > 0.0 && !over { format!(" · {}", until(l.resets_at * 1000.0 - now)) } else { String::new() };
                    format!("{pct}%{reset}")
                }
            };
            text.draw_box(c, &style.color(INK), lx + w, 138.0, Some(26.0), &value, Align::Right);
        }
    }

    // Every session: waiting first, then working, failed, done, ready, idle.
    let mut order: Vec<usize> = (0..sum.items.len()).collect();
    order.sort_by(|&a, &b| {
        let (ia, ib) = (&sum.items[a], &sum.items[b]);
        ia.st.kind.order().cmp(&ib.st.kind.order()).then(ib.session.at.total_cmp(&ia.session.at))
    });
    let top0 = if has_limits { 180.0 } else { 146.0 };
    for (row, &i) in order.iter().take(5).enumerate() {
        let item = &sum.items[i];
        let k = item.st.kind;
        let top = top0 + row as f32 * 52.0;
        if Some(i) == sum.focus {
            let (edge, soft) = match k {
                Kind::Ask => (AMBER, ASK_SOFT),
                Kind::Done => (TEAL, DONE_SOFT),
                _ => (BLUE, FOCUS),
            };
            c.fill_rrect_gradient(x, top, PANEL, 48.0, 0.0, soft, soft.alpha(0.0), true);
            c.fill_rect(x, top, 4.0, 48.0, edge);
        }
        let (dx, dy) = (x + 16.0 + 7.0, top + 24.0);
        match k {
            Kind::Ready => c.ring(dx, dy, 6.0, 2.0, BLUE, None),
            Kind::Work => glow_dot(c, dx, dy, 7.0, BLUE.alpha(pulse(secs, 1.4)), Some((GLOW, 10.0))),
            Kind::Ask => glow_dot(c, dx, dy, 7.0, AMBER.alpha(pulse(secs, 0.8)), Some((AMBER, 12.0))),
            Kind::Done => c.circle(dx, dy, 7.0, TEAL),
            Kind::Error => c.circle(dx, dy, 7.0, RED),
            Kind::Idle => c.circle(dx, dy, 7.0, FAINT),
        }
        let w_text = if k == Kind::Ask || k == Kind::Done { format!("{} {}", k.word(), span(now - item.st.turn_since)) } else { k.word().to_string() };
        let w_style = Style::mono(15.0, match k {
            Kind::Ask => AMBER,
            Kind::Done => TEAL,
            Kind::Work => BLUE,
            Kind::Error => RED,
            _ => FAINT,
        })
        .spacing(2.0);
        text.draw_box(c, &w_style, x + PANEL, top, Some(48.0), &w_text, Align::Right);
        let mx = x + 16.0 + 14.0 + 14.0;
        let mw = PANEL - (mx - x) - 14.0 - 190.0;
        let name_style = Style::mono(20.0, if k == Kind::Idle { FAINT } else { INK });
        let name = text.fit(&name_style, &title_of(&item.session), mw);
        text.draw_box(c, &name_style, mx, top + 3.5, Some(24.0), &name, Align::Left);
        if !names {
            c.blur_region(mx - 4.0, top + 2.0, mw + 8.0, 26.0, PRIVATE_BLUR);
        }
        if let Some(info) = state.statuses.get(&item.session.id) {
            let sub = Style::mono(14.0, FAINT).spacing(1.0);
            let mut parts: Vec<(String, Style)> = Vec::new();
            if let Some(cost) = info.cost {
                parts.push((format!("${cost:.2}"), sub.bold().color(BLUE)));
            }
            if let Some(d) = info.duration_ms {
                if !parts.is_empty() {
                    parts.push((" · ".into(), sub));
                }
                parts.push((hm(d), sub));
            }
            let baseline = top + 3.5 + 24.0 + text.baseline(&sub, Some(17.0));
            runs(c, text, mx, baseline, mw, &parts);
        }
    }
    if order.len() > 5 {
        let top = top0 + 5.0 * 52.0;
        text.draw_box(c, &Style::mono(15.0, FAINT), x + 30.0, top, None, &format!("+ {} more", order.len() - 5), Align::Left);
    }
}
