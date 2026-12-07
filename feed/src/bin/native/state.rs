//! Everything the screen knows, filled in by the sources (sources.rs) and read by the views. The logic that decides what a
//! session is doing is here, as plain functions with tests.

use std::collections::HashMap;

use serde_json::Value;

/// Milliseconds since 1970, as the page's Date.now().
pub fn now_ms() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64() * 1000.0).unwrap_or(0.0)
}

pub const IDLE_MS: f64 = 5.0 * 60.0 * 1000.0;
pub const GONE_MS: f64 = 6.0 * 60.0 * 60.0 * 1000.0;
pub const ROTATE_MS: f64 = 6000.0;

#[derive(Clone, Debug, Default)]
pub struct Entry {
    pub id: String,
    pub station: String,
    pub label: String,
    pub from: String,
    pub status: String,
    pub mark: String,
    pub started_at: f64,
    pub ended_at: Option<f64>,
    /// A background command (a dev server) has a task id: it is not the session working.
    pub background: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Session {
    pub id: String,
    pub cwd: String,
    pub title: String,
    pub entries: Vec<Entry>,
    pub model: String,
    pub context: Option<f64>,
    /// When the work map server last heard from it.
    pub at: f64,
}

impl Session {
    /// One line of the work map server's stream: `{ session, cwd, title, board: { entries, model, context }, at }`.
    pub fn from_json(v: &Value) -> Option<Session> {
        let board = v.get("board")?;
        let entries = board
            .get("entries")?
            .as_array()?
            .iter()
            .map(|e| Entry {
                id: str_of(e, "id"),
                station: str_of(e, "station"),
                label: str_of(e, "label"),
                from: str_of(e, "from"),
                status: str_of(e, "status"),
                mark: str_of(e, "mark"),
                started_at: e.get("startedAt").and_then(Value::as_f64).unwrap_or(0.0),
                ended_at: e.get("endedAt").and_then(Value::as_f64),
                background: e.get("task").is_some_and(|t| !t.is_null()),
            })
            .collect();
        Some(Session {
            id: str_of(v, "session"),
            cwd: str_of(v, "cwd"),
            title: str_of(v, "title"),
            entries,
            model: str_of(board, "model"),
            context: board.get("context").and_then(Value::as_f64),
            at: v.get("at").and_then(Value::as_f64).unwrap_or_else(now_ms),
        })
    }
}

pub fn str_of(v: &Value, key: &str) -> String {
    match v.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

/// What a session's status line sent (statusline.sh, picked by the receiver).
#[derive(Clone, Debug, Default)]
pub struct Status {
    pub model: Option<String>,
    pub cost: Option<f64>,
    pub duration_ms: Option<f64>,
    pub added: Option<f64>,
    pub removed: Option<f64>,
    pub ctx: Option<f64>,
    pub pr: Option<(i64, String)>,
    pub cache: Option<(bool, Option<f64>)>,
    pub at: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limit {
    pub pct: f64,
    /// Seconds since 1970.
    pub resets_at: f64,
}

/// What the Tabby Pro menu chose (~/.config/tabby-pro/show.json). Anything not listed is shown.
#[derive(Clone, Debug)]
pub struct Show {
    pub views: HashMap<String, bool>,
    pub tiles: HashMap<String, bool>,
    pub meeting_alert: bool,
    pub only: Option<String>,
    /// false: session titles and file names are blurred.
    pub names: bool,
}

impl Default for Show {
    fn default() -> Self {
        Show { views: HashMap::new(), tiles: HashMap::new(), meeting_alert: true, only: None, names: true }
    }
}

impl Show {
    pub fn from_json(v: &Value) -> Show {
        let flags = |key: &str| -> HashMap<String, bool> {
            v.get(key).and_then(Value::as_object).map(|m| m.iter().filter_map(|(k, b)| b.as_bool().map(|b| (k.clone(), b))).collect()).unwrap_or_default()
        };
        Show {
            views: flags("views"),
            tiles: flags("tiles"),
            meeting_alert: v.get("meetingAlert").and_then(Value::as_bool) != Some(false),
            only: v.get("only").and_then(Value::as_str).map(str::to_string),
            names: v.get("names").and_then(Value::as_bool) != Some(false),
        }
    }
    pub fn view_on(&self, name: &str) -> bool {
        self.views.get(name) != Some(&false)
    }
    pub fn tile_on(&self, name: &str) -> bool {
        self.tiles.get(name) != Some(&false)
    }
}

#[derive(Default)]
pub struct State {
    pub sessions: HashMap<String, Session>,
    pub statuses: HashMap<String, Status>,
    /// Your 5 hour and 7 day usage: one value each, whichever session sent the freshest.
    pub five: Option<Limit>,
    pub seven: Option<Limit>,
    pub started: f64,
    pub sensors: Option<(f64, f64)>,
    pub pulls: Option<Value>,
    pub sprint: Option<Value>,
    pub calendar: Option<Value>,
    pub weather: Option<Value>,
    /// The status page: { at, ok, monitors: [{ name, up24, beats: [[status, ping]] }] }.
    pub uptime: Option<Value>,
    /// Today's Claude Code spend and the limits through the day.
    pub ledger: crate::usage::Ledger,
    pub show: Show,
    pub locked: bool,
    /// Views to step through, asked for over POST /next (+1) and /prev (-1), not yet taken by the screen.
    pub steps: i32,
    /// Bumped on every change, so the screen knows to draw again.
    pub version: u64,
}

impl State {
    pub fn new() -> Self {
        State { started: now_ms(), ..Default::default() }
    }

    /// A status line arrived. Limits keep the freshest reading: within one window use only goes up, and a later window wins.
    pub fn set_status(&mut self, id: &str, s: Status, limits: [Option<Limit>; 2]) {
        let now = now_ms();
        let (title, folder) = self.sessions.get(id).map_or((String::new(), String::new()), |x| {
            (x.title.clone(), x.cwd.rsplit('/').next().unwrap_or("").to_string())
        });
        self.ledger.record(id, s.cost, s.duration_ms, s.added, s.removed, &title, &folder, now);
        self.statuses.insert(id.to_string(), Status { at: now, ..s });
        for (slot, new) in [&mut self.five, &mut self.seven].into_iter().zip(limits) {
            let Some(n) = new else { continue };
            let replace = match slot {
                None => true,
                Some(cur) => n.resets_at > cur.resets_at || (n.resets_at == cur.resets_at && n.pct >= cur.pct),
            };
            if replace {
                *slot = Some(n);
            }
        }
        self.version += 1;
    }

    pub fn end_session(&mut self, id: &str) {
        self.sessions.remove(id);
        self.statuses.remove(id);
        self.version += 1;
    }

    /// Who is still open: a session posting status lines is open until they stop for two minutes; one that never posted one
    /// (after twenty seconds to do so) is judged by its last work map event, thirty minutes. Six hours is the backstop.
    pub fn expire(&mut self, now: f64) {
        let statuses = &self.statuses;
        let started = self.started;
        let before = self.sessions.len();
        self.sessions.retain(|id, s| {
            let quiet = match statuses.get(id) {
                Some(st) => now - st.at > 2.0 * 60000.0,
                None => now - started > 20000.0 && now - s.at > 30.0 * 60000.0,
            };
            !(quiet || now - s.at > GONE_MS)
        });
        if self.sessions.len() != before {
            self.version += 1;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Ask,
    Done,
    Work,
    Error,
    Idle,
    Ready,
}

impl Kind {
    pub fn word(self) -> &'static str {
        match self {
            Kind::Ask => "YOUR TURN",
            Kind::Done => "DONE",
            Kind::Work => "WORKING",
            Kind::Error => "FAILED",
            Kind::Idle => "IDLE",
            Kind::Ready => "READY",
        }
    }
    /// The order of the sessions list: waiting first, idle last.
    pub fn order(self) -> u8 {
        match self {
            Kind::Ask => 0,
            Kind::Work => 1,
            Kind::Error => 2,
            Kind::Done => 3,
            Kind::Ready => 4,
            Kind::Idle => 5,
        }
    }
}

#[derive(Clone, Debug)]
pub struct SessionState {
    pub kind: Kind,
    pub running: Option<Entry>,
    pub last_tool: Option<Entry>,
    /// When the question or the answer arrived (your turn, done).
    pub turn_since: f64,
}

/// What a session is doing now.
pub fn state_of(s: &Session, now: f64) -> SessionState {
    let last = s.entries.last();
    // Your turn: the model asked and is held until you answer (a "you" row still open). Done: the answer is ready.
    let from_model = last.is_some_and(|l| l.station == "you" && l.from != "inbound");
    let ask = from_model && last.is_some_and(|l| l.status == "run");
    let done = from_model && !ask && last.is_some_and(|l| l.mark == "done");
    let open: Vec<&Entry> = s.entries.iter().filter(|e| e.status == "run" && !e.background).collect();
    let running = open.iter().rev().find(|e| e.station != "model").or(open.last()).map(|e| (*e).clone());
    let last_tool = s.entries.iter().rev().find(|e| e.station != "model" && e.station != "you").cloned();
    let kind = if ask {
        Kind::Ask
    } else if done {
        Kind::Done
    } else if running.is_some() {
        Kind::Work
    } else if last_tool.as_ref().is_some_and(|t| t.status == "err" && now - t.ended_at.unwrap_or(0.0) < 60_000.0) {
        Kind::Error
    } else if now - s.at > IDLE_MS {
        Kind::Idle
    } else {
        Kind::Ready
    };
    let turn_since = if ask || done { last.map_or(0.0, |l| l.started_at) } else { 0.0 };
    SessionState { kind, running, last_tool, turn_since }
}

/// A session's name: its title, or its folder and the start of its id.
pub fn title_of(s: &Session) -> String {
    if !s.title.is_empty() {
        return s.title.clone();
    }
    let folder = s.cwd.split('/').filter(|p| !p.is_empty()).last().unwrap_or("session");
    format!("{folder} · {}", s.id.chars().take(4).collect::<String>())
}

/// "12s", "3m 4s", "1h 5m".
pub fn span(ms: f64) -> String {
    let s = (ms / 1000.0).round().max(0.0) as i64;
    if s < 60 {
        return format!("{s}s");
    }
    let m = s / 60;
    if m < 60 { format!("{m}m {}s", s % 60) } else { format!("{}h {}m", m / 60, m % 60) }
}

pub fn ago(ms: f64) -> String {
    let s = (ms / 1000.0).round() as i64;
    if s < 60 {
        format!("{s}s ago")
    } else if s < 3600 {
        format!("{}m ago", s / 60)
    } else {
        format!("{}h ago", s / 3600)
    }
}

/// "45m", "2h 5m".
pub fn hm(ms: f64) -> String {
    let m = (ms / 60000.0).round() as i64;
    if m < 60 { format!("{m}m") } else { format!("{}h {}m", m / 60, m % 60) }
}

/// Time until a limit resets: minutes, hours, or days once it is more than two days away.
pub fn until(ms: f64) -> String {
    let m = (ms / 60000.0).round().max(0.0);
    if m >= 2880.0 { format!("{}d", (m / 1440.0).round() as i64) } else { hm(m * 60000.0) }
}

/// The station names the page uses (the work map's English strings).
pub fn station_name(id: &str) -> String {
    match id {
        "you" => "You",
        "model" => "Model",
        "memory" => "Memory",
        "files" => "Files",
        "shell" => "Shell",
        "web" => "Network",
        "browser" => "Browser",
        "agents" => "Agents",
        "skills" => "Skills",
        "hooks" => "Hooks",
        other => other,
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(station: &str, status: &str) -> Entry {
        Entry { id: format!("{station}{status}"), station: station.into(), status: status.into(), started_at: 1000.0, ..Default::default() }
    }

    fn session(entries: Vec<Entry>, at: f64) -> Session {
        Session { id: "abcd1234".into(), cwd: "/work/tabby-pro".into(), entries, at, ..Default::default() }
    }

    #[test]
    fn a_question_from_the_model_is_your_turn() {
        let mut you = entry("you", "run");
        you.from = "core".into();
        let st = state_of(&session(vec![entry("shell", "ok"), you], 0.0), 2000.0);
        assert_eq!(st.kind, Kind::Ask);
        assert_eq!(st.turn_since, 1000.0);
    }

    #[test]
    fn your_own_message_is_not_your_turn() {
        let mut you = entry("you", "run");
        you.from = "inbound".into();
        assert_ne!(state_of(&session(vec![you], 0.0), 2000.0).kind, Kind::Ask);
    }

    #[test]
    fn a_finished_answer_is_done() {
        let mut you = entry("you", "ok");
        you.from = "core".into();
        you.mark = "done".into();
        assert_eq!(state_of(&session(vec![you], 0.0), 2000.0).kind, Kind::Done);
    }

    #[test]
    fn a_running_tool_is_work_but_a_background_one_is_not() {
        let st = state_of(&session(vec![entry("model", "run"), entry("shell", "run")], 0.0), 2000.0);
        assert_eq!(st.kind, Kind::Work);
        assert_eq!(st.running.unwrap().station, "shell");
        let mut bg = entry("shell", "run");
        bg.background = true;
        assert_eq!(state_of(&session(vec![bg], 1500.0), 2000.0).kind, Kind::Ready);
    }

    #[test]
    fn a_recent_failure_shows_then_fades_to_ready_then_idle() {
        let mut err = entry("shell", "err");
        err.ended_at = Some(1000.0);
        assert_eq!(state_of(&session(vec![err.clone()], 1000.0), 30_000.0).kind, Kind::Error);
        assert_eq!(state_of(&session(vec![err.clone()], 1000.0), 90_000.0).kind, Kind::Ready);
        assert_eq!(state_of(&session(vec![err], 1000.0), 1000.0 + IDLE_MS + 1.0).kind, Kind::Idle);
    }

    #[test]
    fn titles_fall_back_to_the_folder() {
        assert_eq!(title_of(&session(vec![], 0.0)), "tabby-pro · abcd");
    }

    #[test]
    fn limits_keep_the_freshest_reading() {
        let mut st = State::new();
        let lim = |pct, resets_at| Some(Limit { pct, resets_at });
        st.set_status("a", Status::default(), [lim(40.0, 100.0), None]);
        st.set_status("b", Status::default(), [lim(30.0, 100.0), None]); // older snapshot of the same window
        assert_eq!(st.five.unwrap().pct, 40.0);
        st.set_status("b", Status::default(), [lim(5.0, 200.0), None]); // a new window
        assert_eq!(st.five.unwrap().pct, 5.0);
    }

    #[test]
    fn quiet_sessions_leave() {
        let mut st = State::new();
        st.started = 0.0;
        st.sessions.insert("a".into(), session(vec![], 0.0));
        st.statuses.insert("a".into(), Status { at: 0.0, ..Default::default() });
        st.expire(60_000.0);
        assert_eq!(st.sessions.len(), 1);
        st.expire(3.0 * 60_000.0);
        assert!(st.sessions.is_empty());
    }

    #[test]
    fn spans_read_like_the_page() {
        assert_eq!(span(12_000.0), "12s");
        assert_eq!(span(184_000.0), "3m 4s");
        assert_eq!(span(3_900_000.0), "1h 5m");
        assert_eq!(until(3.0 * 86_400_000.0), "3d");
        assert_eq!(hm(125.0 * 60000.0), "2h 5m");
    }
}
