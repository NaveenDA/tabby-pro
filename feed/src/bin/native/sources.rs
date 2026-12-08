//! Where the screen's numbers come from: the work map server's stream, the status lines Claude Code
//! posts, the Mac's CPU and memory, GitHub (gh), Notion (or sprint.json), the weather, today's calendar, the lock state and
//! the menu's choices. Each source writes into the shared state; none of them draws anything.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::Local;
use serde_json::{json, Value};
use tabby_feed::{http, log};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;

use crate::state::{now_ms, str_of, Limit, Session, Show, State, Status};

pub type Shared = Arc<Mutex<State>>;

/// Settings: config.local.json at the top of the repo, and where things live.
pub struct Config {
    pub dir: PathBuf,
    pub json: Value,
    pub cache: PathBuf,
    pub work_map: String,
    pub status_port: u16,
}

impl Config {
    pub fn load() -> Config {
        // The tabby-pro folder: TABBY_DIR, or three levels above this program (feed/target/release/tabby-native).
        let dir = std::env::var("TABBY_DIR").map(PathBuf::from).unwrap_or_else(|_| {
            let exe = std::env::current_exe().unwrap_or_default();
            exe.ancestors().nth(4).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
        });
        let json = std::fs::read_to_string(dir.join("config.local.json")).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(json!({}));
        let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
        Config {
            dir,
            json,
            cache: home.join(".cache").join("tabby-pro"),
            work_map: std::env::var("WORK_MAP_URL").unwrap_or_else(|_| "127.0.0.1:47321".into()).trim_start_matches("http://").trim_end_matches('/').to_string(),
            status_port: std::env::var("STATUS_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(47323),
        }
    }

    fn num(&self, env: &str, key: &str, default: f64) -> f64 {
        std::env::var(env).ok().and_then(|v| v.parse().ok()).or_else(|| self.json.get(key).and_then(Value::as_f64)).unwrap_or(default)
    }

    pub fn views(&self) -> Vec<String> {
        let list = std::env::var("VIEWS").ok().or_else(|| self.json.get("views").and_then(Value::as_str).map(str::to_string));
        list.unwrap_or_else(|| "dial,flip,calendar,review,sprint,top3,usage,uptime".into()).split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
    }

    pub fn view_every(&self) -> f64 {
        self.num("VIEW_EVERY", "viewEvery", 60.0)
    }

    pub fn view_for(&self) -> f64 {
        self.num("VIEW_FOR", "viewFor", 10.0)
    }
}

/// Programs started from the menu bar get a Mac app's short PATH, without Homebrew: add it.
pub fn widen_path() {
    let path = std::env::var("PATH").unwrap_or_default();
    let mut parts: Vec<String> = path.split(':').map(str::to_string).collect();
    for dir in ["/opt/homebrew/bin", "/usr/local/bin"] {
        if !parts.iter().any(|p| p == dir) {
            parts.push(dir.to_string());
        }
    }
    std::env::set_var("PATH", parts.join(":"));
}

async fn run(program: &str, args: &[&str], timeout: u64) -> Option<String> {
    let out = tokio::time::timeout(Duration::from_secs(timeout), tokio::process::Command::new(program).args(args).kill_on_drop(true).output()).await.ok()?.ok()?;
    if !out.status.success() {
        // Say why (a GitHub rate limit, a missing login), once per failure.
        let why = String::from_utf8_lossy(&out.stderr).lines().next().unwrap_or("").to_string();
        if !why.is_empty() && program != "/usr/bin/curl" {
            log(format!("{}: {why}", std::path::Path::new(program).file_name().map_or(program.into(), |f| f.to_string_lossy())));
        }
        return None;
    }
    String::from_utf8(out.stdout).ok()
}

/// An HTTPS request through curl, with the URL, headers and body passed on its standard input so a token never shows in `ps`.
async fn curl(url: &str, headers: &[String], body: Option<&str>, timeout: u64) -> Option<Value> {
    let quote = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""));
    let mut config = format!("url = {}\nsilent\nfail\nmax-time = {timeout}\n", quote(url));
    for h in headers {
        config.push_str(&format!("header = {}\n", quote(h)));
    }
    if let Some(b) = body {
        config.push_str(&format!("request = \"POST\"\ndata = {}\n", quote(b)));
    }
    let mut child = tokio::process::Command::new("/usr/bin/curl")
        .args(["-K", "-"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()?;
    child.stdin.take()?.write_all(config.as_bytes()).await.ok()?;
    let out = tokio::time::timeout(Duration::from_secs(timeout + 5), child.wait_with_output()).await.ok()?.ok()?;
    if !out.status.success() {
        return None;
    }
    serde_json::from_slice(&out.stdout).ok()
}

fn bump(state: &Shared, f: impl FnOnce(&mut State)) {
    let mut s = state.lock().expect("state");
    f(&mut s);
    s.version += 1;
}

// ---- the work map ---------------------------------------------------------------------------------

/// Start the work map server if nobody has (normally /lot does). It is left running: Claude Code sessions use it too.
async fn ensure_work_map(cfg: &Config) {
    if matches!(http(&cfg.work_map, "GET", "/health", None, b"").await, Ok((200, _))) {
        return;
    }
    let script = std::env::var("WORK_MAP_SERVER")
        .ok()
        .or_else(|| cfg.json.get("workMapServer").and_then(Value::as_str).map(str::to_string))
        .map(PathBuf::from)
        .unwrap_or_else(|| cfg.dir.join("..").join("claude").join("plugins").join("work-map-live").join("server").join("server.mjs"));
    log(format!("starting the work map server: {}", script.display()));
    let logfile = PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Library/Logs/tabby-pro-map.log");
    let out = std::fs::OpenOptions::new().create(true).append(true).open(logfile).ok();
    let node = std::env::var("NODE").unwrap_or_else(|_| "node".into());
    let mut cmd = std::process::Command::new(node);
    cmd.arg(&script).stdin(std::process::Stdio::null());
    if let Some(f) = out {
        if let Ok(f2) = f.try_clone() {
            cmd.stdout(f).stderr(f2);
        }
    }
    let _ = cmd.spawn();
    for _ in 0..20 {
        if matches!(http(&cfg.work_map, "GET", "/health", None, b"").await, Ok((200, _))) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    log("the work map server did not start; the board stays empty until it does");
}

/// Switched off by hand ("tabby-pro off" or the menu's work map item): no work map server, no status lines.
pub fn switched_off() -> bool {
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config/tabby-pro/off").exists()
}

/// Follow the work map server's stream: every session's board, as it changes. While switched off, the server is not
/// started again; the loop only checks every few seconds whether it is back on.
pub async fn work_map(state: Shared, cfg: Arc<Config>) {
    loop {
        if switched_off() {
            tokio::time::sleep(Duration::from_secs(5)).await;
            continue;
        }
        ensure_work_map(&cfg).await;
        if let Err(e) = follow_stream(&state, &cfg.work_map).await {
            log(format!("work map stream: {e}"));
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

async fn follow_stream(state: &Shared, host: &str) -> std::io::Result<()> {
    let mut stream = TcpStream::connect(host).await?;
    stream.write_all(format!("GET /stream HTTP/1.1\r\nHost: {host}\r\nAccept: text/event-stream\r\n\r\n").as_bytes()).await?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line).await? == 0 {
            return Ok(());
        }
        let Some(data) = line.trim_end().strip_prefix("data: ") else { continue };
        let Ok(v) = serde_json::from_str::<Value>(data) else { continue };
        let id = str_of(&v, "session");
        if v.get("closed").and_then(Value::as_bool) == Some(true) {
            bump(state, |s| {
                s.sessions.remove(&id);
            });
        } else if let Some(session) = Session::from_json(&v) {
            bump(state, |s| {
                s.sessions.insert(id, session);
            });
        }
    }
}

// ---- the status lines -----------------------------------------------------------------------------

/// The few fields of Claude Code's status line data that the screen uses.
fn pick_status(v: &Value) -> (String, Status, [Option<Limit>; 2]) {
    let f = |p: &[&str]| -> Option<f64> {
        let mut cur = v;
        for k in p {
            cur = cur.get(*k)?;
        }
        cur.as_f64()
    };
    let limit = |key: &str| -> Option<Limit> {
        let l = v.get("rate_limits")?.get(key)?;
        Some(Limit { pct: l.get("used_percentage")?.as_f64()?, resets_at: l.get("resets_at").and_then(Value::as_f64).unwrap_or(0.0) })
    };
    let status = Status {
        model: v.get("model").and_then(|m| m.get("display_name")).and_then(Value::as_str).map(str::to_string),
        cost: f(&["cost", "total_cost_usd"]),
        duration_ms: f(&["cost", "total_duration_ms"]),
        added: f(&["cost", "total_lines_added"]),
        removed: f(&["cost", "total_lines_removed"]),
        ctx: f(&["context_window", "used_percentage"]),
        pr: v.get("pr").filter(|p| !p.is_null()).map(|p| (p.get("number").and_then(Value::as_i64).unwrap_or(0), str_of(p, "review_state"))),
        cache: v.get("prompt_cache").filter(|c| !c.is_null()).map(|c| (c.get("warm").and_then(Value::as_bool).unwrap_or(false), c.get("expires_at").and_then(Value::as_f64))),
        at: now_ms(),
    };
    (str_of(v, "session_id"), status, [limit("five_hour"), limit("seven_day")])
}

/// Receives what statusline.sh posts, a session ending, and "Refresh now".
pub async fn status_receiver(state: Shared, cfg: Arc<Config>, refresh: Arc<Notify>) {
    let listener = match TcpListener::bind(("127.0.0.1", cfg.status_port)).await {
        Ok(l) => l,
        Err(e) => {
            log(format!("status receiver: {e} (is another tabby-native running?)"));
            return;
        }
    };
    loop {
        let Ok((socket, _)) = listener.accept().await else { continue };
        let (state, cfg, refresh) = (state.clone(), cfg.clone(), refresh.clone());
        tokio::spawn(async move {
            let _ = tokio::time::timeout(Duration::from_secs(10), answer(socket, state, cfg, refresh)).await;
        });
    }
}

async fn answer(mut socket: TcpStream, state: Shared, cfg: Arc<Config>, refresh: Arc<Notify>) -> std::io::Result<()> {
    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 8192];
    let split = loop {
        let n = socket.read(&mut chunk).await?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        if buf.len() > 64_000 {
            return Ok(());
        }
    };
    let head = String::from_utf8_lossy(&buf[..split]).to_string();
    let mut words = head.split_whitespace();
    let (method, path) = (words.next().unwrap_or("").to_string(), words.next().unwrap_or("").to_string());
    let length: usize = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap_or(0))).unwrap_or(0);
    if length > 400_000 {
        return reply(&mut socket, 413, "").await;
    }
    let mut body = buf[split + 4..].to_vec();
    while body.len() < length {
        let n = socket.read(&mut chunk).await?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    match (method.as_str(), path.as_str()) {
        ("GET", "/sessions") => {
            let now = now_ms();
            let rows: Vec<Value> = state.lock().expect("state").statuses.iter().map(|(id, st)| json!({ "id": id, "ageSec": ((now - st.at) / 1000.0).round() })).collect();
            reply(&mut socket, 200, &Value::Array(rows).to_string()).await
        }
        ("POST", "/refresh") => {
            refresh.notify_waiters();
            reply(&mut socket, 204, "").await
        }
        ("POST", "/next") | ("POST", "/prev") => {
            {
                let mut st = state.lock().expect("state");
                st.steps += if path == "/next" { 1 } else { -1 };
                st.version += 1;
            }
            reply(&mut socket, 204, "").await
        }
        ("POST", "/ended") => {
            let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            let id = str_of(&v, "session_id");
            if id.is_empty() {
                return reply(&mut socket, 400, "").await;
            }
            state.lock().expect("state").end_session(&id);
            // The work map server keeps every session and sends them all to a new client, so it must forget this one too.
            let _ = http(&cfg.work_map, "POST", &format!("/close?session={id}"), None, b"").await;
            reply(&mut socket, 204, "").await
        }
        ("POST", "/status") => {
            let Ok(v) = serde_json::from_slice::<Value>(&body) else { return reply(&mut socket, 400, "").await };
            let (id, status, limits) = pick_status(&v);
            if !id.is_empty() {
                state.lock().expect("state").set_status(&id, status, limits);
            }
            reply(&mut socket, 204, "").await
        }
        _ => reply(&mut socket, 404, "").await,
    }
}

async fn reply(socket: &mut TcpStream, code: u16, body: &str) -> std::io::Result<()> {
    let text = match code {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        413 => "Payload Too Large",
        _ => "Not Found",
    };
    let kind = if body.is_empty() { "" } else { "Content-Type: application/json\r\n" };
    socket.write_all(format!("HTTP/1.1 {code} {text}\r\n{kind}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await
}

// ---- CPU and memory -------------------------------------------------------------------------------

/// CPU busy since the last reading, and memory used (active + wired + compressed, close to Activity Monitor), in percent.
pub struct Sensors {
    last: Option<(u64, u64)>,
}

impl Sensors {
    pub fn new() -> Self {
        Sensors { last: None }
    }

    pub fn read(&mut self) -> Option<(f64, f64)> {
        // SAFETY: plain Mach calls with correctly sized out-buffers.
        unsafe {
            let host = libc::mach_host_self();
            let mut cpu: libc::host_cpu_load_info = std::mem::zeroed();
            let mut count = libc::HOST_CPU_LOAD_INFO_COUNT;
            if libc::host_statistics(host, libc::HOST_CPU_LOAD_INFO, &mut cpu as *mut _ as libc::host_info_t, &mut count) != 0 {
                return None;
            }
            let ticks = cpu.cpu_ticks;
            let total: u64 = ticks.iter().map(|&t| t as u64).sum();
            let idle = ticks[libc::CPU_STATE_IDLE as usize] as u64;
            let busy = match self.last {
                Some((t0, i0)) if total > t0 => 100.0 * (1.0 - (idle - i0) as f64 / (total - t0) as f64),
                _ => -1.0,
            };
            self.last = Some((total, idle));
            let mut vm: libc::vm_statistics64 = std::mem::zeroed();
            let mut count = libc::HOST_VM_INFO64_COUNT;
            if libc::host_statistics64(host, libc::HOST_VM_INFO64, &mut vm as *mut _ as libc::host_info64_t, &mut count) != 0 {
                return None;
            }
            let page = libc::vm_page_size as f64;
            let used = (vm.active_count as f64 + vm.wire_count as f64 + vm.compressor_page_count as f64) * page;
            let mut size: u64 = 0;
            let mut len = std::mem::size_of::<u64>();
            let name = b"hw.memsize\0";
            libc::sysctlbyname(name.as_ptr() as *const libc::c_char, &mut size as *mut _ as *mut libc::c_void, &mut len, std::ptr::null_mut(), 0);
            if busy < 0.0 || size == 0 {
                return None;
            }
            Some((busy.round(), (100.0 * used / size as f64).round()))
        }
    }
}

pub async fn sensors(state: Shared) {
    let mut s = Sensors::new();
    loop {
        if let Some(v) = s.read() {
            bump(&state, |st| st.sensors = Some(v));
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

// ---- GitHub ---------------------------------------------------------------------------------------

const MY_PULLS_QUERY: &str = "query($q:String!){search(query:$q,type:ISSUE,first:100){nodes{... on PullRequest{repository{name} createdAt isDraft reviewDecision commits(last:1){nodes{commit{statusCheckRollup{state}}}}}}}}";

async fn count_pulls(owner: &str, flag: &str) -> Option<Value> {
    let out = run("gh", &["search", "prs", "--owner", owner, flag, "--state=open", "--json", "isDraft,repository", "--limit", "200"], 30).await?;
    let list: Vec<Value> = serde_json::from_str(&out).ok()?;
    let mut repos: Vec<(String, i64, i64)> = Vec::new();
    for pr in &list {
        let name = pr.get("repository").map(|r| str_of(r, "name")).filter(|n| !n.is_empty()).unwrap_or_else(|| "unknown".into());
        let draft = pr.get("isDraft").and_then(Value::as_bool).unwrap_or(false) as i64;
        match repos.iter_mut().find(|r| r.0 == name) {
            Some(r) => {
                r.1 += 1;
                r.2 += draft;
            }
            None => repos.push((name, 1, draft)),
        }
    }
    repos.sort_by(|a, b| b.1.cmp(&a.1));
    let drafts: i64 = repos.iter().map(|r| r.2).sum();
    Some(json!({ "total": list.len(), "drafts": drafts, "repos": repos.iter().map(|r| json!({ "name": r.0, "n": r.1, "drafts": r.2 })).collect::<Vec<_>>() }))
}

async fn my_pulls(owner: &str) -> Option<Value> {
    let q = format!("q=is:pr is:open author:@me org:{owner}");
    let query = format!("query={MY_PULLS_QUERY}");
    let out = run("gh", &["api", "graphql", "-f", &q, "-f", &query], 30).await?;
    let v: Value = serde_json::from_str(&out).ok()?;
    let nodes = v.pointer("/data/search/nodes")?.as_array()?;
    let list: Vec<Value> = nodes
        .iter()
        .filter(|pr| pr.get("repository").is_some())
        .map(|pr| {
            let checks = pr.pointer("/commits/nodes/0/commit/statusCheckRollup/state").and_then(Value::as_str).unwrap_or("");
            let decision = pr.get("reviewDecision").and_then(Value::as_str).unwrap_or("");
            let stage = if pr.get("isDraft").and_then(Value::as_bool) == Some(true) {
                "draft"
            } else if decision == "CHANGES_REQUESTED" {
                "changes"
            } else if decision == "APPROVED" {
                "ready"
            } else {
                "review"
            };
            json!({ "repo": pr.pointer("/repository/name"), "opened": pr.get("createdAt"), "stage": stage, "failing": checks == "FAILURE" || checks == "ERROR" })
        })
        .collect();
    Some(Value::Array(list))
}

pub async fn pulls(state: Shared, cfg: Arc<Config>, refresh: Arc<Notify>) {
    let owner = std::env::var("PR_OWNER").ok().or_else(|| cfg.json.get("prOwner").and_then(Value::as_str).map(str::to_string)).unwrap_or_default();
    if owner.is_empty() {
        return;
    }
    let every = cfg.num("PULLS_EVERY", "pullsEvery", 10.0) * 60.0;
    loop {
        let (mine, review, each) = tokio::join!(count_pulls(&owner, "--author=@me"), count_pulls(&owner, "--review-requested=@me"), my_pulls(&owner));
        if let (Some(mine), Some(review)) = (mine, review) {
            let data = json!({
                "open": mine["total"], "drafts": mine["drafts"], "review": review["total"], "openRepos": mine["repos"], "reviewRepos": review["repos"],
                "mine": each, "repos": cfg.json.get("prRepos").cloned().unwrap_or(Value::Null), "at": now_ms(),
            });
            let mut file = data.clone();
            file["fetchedAt"] = json!(now_ms());
            let _ = std::fs::write(cfg.cache.join("github.json"), serde_json::to_string_pretty(&file).unwrap_or_default());
            bump(&state, |s| s.pulls = Some(data));
        } else {
            log("pull requests: gh did not answer");
        }
        wait(&refresh, every).await;
    }
}

/// Sleep, or wake early for "Refresh now".
async fn wait(refresh: &Notify, secs: f64) {
    tokio::select! {
        _ = tokio::time::sleep(Duration::from_secs_f64(secs)) => {}
        _ = refresh.notified() => {}
    }
}

// ---- Notion ---------------------------------------------------------------------------------------

const STATUS_ORDER: [&str; 5] = ["Not Started", "Today's Top 3 Priority", "In Progress", "In Review", "Done"];

async fn notion_query(token: &str, source: &str, body: Value) -> Option<Value> {
    curl(
        &format!("https://api.notion.com/v1/data_sources/{source}/query"),
        &[format!("Authorization: Bearer {token}"), "Notion-Version: 2025-09-03".into(), "Content-Type: application/json".into()],
        Some(&body.to_string()),
        20,
    )
    .await
}

fn plain(v: Option<&Value>) -> String {
    v.and_then(Value::as_array).map(|a| a.iter().map(|t| str_of(t, "plain_text")).collect::<String>()).unwrap_or_default()
}

/// The sprint whose "Sprint status" is Current, and its tasks counted per status.
async fn read_sprint(token: &str, notion: &Value) -> Option<Value> {
    let sprints = str_of(notion, "sprintsId");
    let tasks_id = str_of(notion, "tasksId");
    let user = str_of(notion, "userId");
    let found = notion_query(token, &sprints, json!({ "filter": { "property": "Sprint status", "status": { "equals": "Current" } }, "page_size": 1 })).await?;
    let Some(page) = found.pointer("/results/0") else { return Some(json!({ "none": true, "at": now_ms() })) };
    let props = &page["properties"];
    let mut name = plain(props.pointer("/Sprint name/title"));
    if name.is_empty() {
        name = "Sprint".into();
    }
    let start = props.pointer("/Dates/date/start").cloned().unwrap_or(Value::Null);
    let end = props.pointer("/Dates/date/end").filter(|v| !v.is_null()).cloned().unwrap_or(start.clone());
    let page_id = str_of(page, "id");
    let mut tasks: Vec<Value> = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..5 {
        let mut body = json!({ "filter": { "property": "Sprint", "relation": { "contains": page_id } }, "page_size": 100 });
        if let Some(c) = &cursor {
            body["start_cursor"] = json!(c);
        }
        let batch = notion_query(token, &tasks_id, body).await?;
        tasks.extend(batch["results"].as_array().cloned().unwrap_or_default());
        if batch.get("has_more").and_then(Value::as_bool) != Some(true) {
            break;
        }
        cursor = batch.get("next_cursor").and_then(Value::as_str).map(str::to_string);
    }
    let mut counts: Vec<(String, i64)> = STATUS_ORDER.iter().map(|s| (s.to_string(), 0)).collect();
    let (mut total, mut done, mut urgent, mut bugs) = (0, 0, 0, 0);
    let (mut pts_done, mut pts_total) = (0.0, 0.0);
    let (mut mine_n, mut mine_done, mut mine_tasks) = (0, 0, Vec::new());
    for task in &tasks {
        let p = &task["properties"];
        let status = p.pointer("/Status/status/name").and_then(Value::as_str).unwrap_or("Not Started").to_string();
        if status == "Archived" {
            continue;
        }
        total += 1;
        let is_done = status == "Done";
        done += is_done as i64;
        match counts.iter_mut().find(|c| c.0 == status) {
            Some(c) => c.1 += 1,
            None => counts.push((status.clone(), 1)),
        }
        let estimate: Option<f64> = p.pointer("/Estimates/select/name").and_then(Value::as_str).and_then(|s| s.parse().ok());
        if let Some(e) = estimate {
            pts_total += e;
            if is_done {
                pts_done += e;
            }
        }
        let priority = p.pointer("/Priority/select/name").and_then(Value::as_str);
        let kind = p.pointer("/Type/select/name").and_then(Value::as_str);
        urgent += (!is_done && priority == Some("Urgent")) as i64;
        bugs += (!is_done && kind.unwrap_or("").contains("Bug")) as i64;
        let assigned = p.pointer("/Assignee/people").and_then(Value::as_array).is_some_and(|a| a.iter().any(|x| str_of(x, "id") == user));
        if !user.is_empty() && assigned {
            mine_n += 1;
            mine_done += is_done as i64;
            let mut task_name = plain(p.pointer("/Task name/title"));
            if task_name.is_empty() {
                task_name = "Untitled".into();
            }
            mine_tasks.push(json!({
                "name": task_name, "status": status, "priority": priority, "est": estimate, "due": p.pointer("/Due/date/start"),
                "type": kind, "created": task.get("created_time"),
            }));
        }
    }
    Some(json!({
        "sprint": { "name": name, "start": start, "end": end },
        "byStatus": counts.iter().map(|(n, c)| json!({ "name": n, "n": c })).collect::<Vec<_>>(),
        "total": total, "done": done, "urgentOpen": urgent, "bugsOpen": bugs, "points": { "done": pts_done, "total": pts_total },
        "mine": if user.is_empty() { Value::Null } else { json!({ "n": mine_n, "done": mine_done, "tasks": mine_tasks }) },
        "at": now_ms(),
    }))
}

/// One line of history each time the closed count, total or sprint changes (sprint-history.jsonl).
fn record_sprint(cfg: &Config, data: &Value) {
    let (Some(sprint), Some(mine)) = (data.get("sprint"), data.get("mine").filter(|m| !m.is_null())) else { return };
    let entry = json!({ "at": data.get("at"), "sprint": sprint.get("name"), "mineDone": mine.get("done"), "mineTotal": mine.get("n"), "done": data.get("done"), "total": data.get("total") });
    let file = cfg.cache.join("sprint-history.jsonl");
    let last: Option<Value> = std::fs::read_to_string(&file).ok().and_then(|s| s.trim().lines().last().and_then(|l| serde_json::from_str(l).ok()));
    let same = last.is_some_and(|l| ["sprint", "mineDone", "mineTotal", "done", "total"].iter().all(|k| l.get(*k) == entry.get(*k)));
    if !same {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&file) {
            let _ = writeln!(f, "{entry}");
        }
    }
}

pub const TOP3: &str = "Today's Top 3 Priority";

/// Is this data from today (local)?
pub fn from_today(data: &Value) -> bool {
    data.get("at").and_then(Value::as_f64).is_some_and(|at| at >= crate::usage::midnight_ms())
}

/// Every task in "Today's Top 3 Priority" today, kept in top3.json, so one moved to Done stays on the view, ticked. Added to
/// the sprint data as "top3Seen". Only data read today counts: an old sprint.json says nothing about today.
fn remember_top3(cfg: &Config, data: &mut Value) {
    let file = std::env::var("TOP3_FILE").map(PathBuf::from).unwrap_or_else(|_| cfg.cache.join("top3.json"));
    let today = Local::now().format("%Y-%m-%d").to_string();
    let saved: Value = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    let mut names: Vec<String> = if str_of(&saved, "day") == today {
        saved.get("names").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
    } else {
        Vec::new()
    };
    if from_today(data) {
        let before = names.len();
        if let Some(tasks) = data.pointer("/mine/tasks").and_then(Value::as_array) {
            for t in tasks.iter().filter(|t| str_of(t, "status") == TOP3) {
                let name = str_of(t, "name");
                if !names.contains(&name) {
                    names.push(name);
                }
            }
        }
        if names.len() != before {
            let _ = std::fs::write(&file, json!({ "day": today, "names": names }).to_string());
        }
    }
    data["top3Seen"] = json!(names);
}

pub async fn sprint(state: Shared, cfg: Arc<Config>, refresh: Arc<Notify>) {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    let token = std::env::var("NOTION_TOKEN").ok().or_else(|| std::fs::read_to_string(home.join(".config/tabby-pro/notion-token")).ok()).map(|t| t.trim().to_string()).unwrap_or_default();
    let notion = cfg.json.get("notion").cloned().unwrap_or(json!({}));
    // SPRINT_FILE always wins, so a preview can draw made-up data.
    let live = std::env::var("SPRINT_FILE").is_err() && !token.is_empty() && !str_of(&notion, "sprintsId").is_empty() && !str_of(&notion, "tasksId").is_empty();
    let every = notion.get("every").and_then(Value::as_f64).unwrap_or(10.0) * 60.0;
    loop {
        let data = if live {
            read_sprint(&token, &notion).await
        } else {
            // No token: whatever is in sprint.json, shown as it is (the page says how old it is).
            let file = std::env::var("SPRINT_FILE").map(PathBuf::from).unwrap_or_else(|_| cfg.cache.join("sprint.json"));
            std::fs::read_to_string(file).ok().and_then(|s| serde_json::from_str(&s).ok())
        };
        match data {
            Some(mut d) => {
                record_sprint(&cfg, &d);
                remember_top3(&cfg, &mut d);
                bump(&state, |s| s.sprint = Some(d));
            }
            None if live => log("sprint: Notion did not answer"),
            None => {}
        }
        wait(&refresh, if live { every } else { 60.0 }).await;
    }
}

// ---- the weather ----------------------------------------------------------------------------------

/// Open-Meteo (free, no key) every 20 minutes, for config.weather. With "auto", the place comes from this Mac's address.
pub async fn weather(state: Shared, cfg: Arc<Config>, refresh: Arc<Notify>) {
    let Some(w) = cfg.json.get("weather").cloned() else { return };
    let fixed = w.get("lat").and_then(Value::as_f64).zip(w.get("lon").and_then(Value::as_f64));
    let auto = w.get("auto").and_then(Value::as_bool) == Some(true);
    if fixed.is_none() && !auto {
        return;
    }
    loop {
        let mut place = fixed.map(|(lat, lon)| (lat, lon, str_of(&w, "name")));
        if auto {
            if let Some(found) = curl("https://ipwho.is/?fields=success,city,latitude,longitude", &[], None, 8).await {
                if let (Some(lat), Some(lon)) = (found.get("latitude").and_then(Value::as_f64), found.get("longitude").and_then(Value::as_f64)) {
                    place = Some((lat, lon, str_of(&found, "city")));
                }
            }
        }
        if let Some((lat, lon, name)) = place {
            let url = format!(
                "https://api.open-meteo.com/v1/forecast?latitude={lat}&longitude={lon}&current=temperature_2m,weather_code&daily=temperature_2m_max,temperature_2m_min,precipitation_probability_max&timezone=auto&forecast_days=1"
            );
            if let Some(d) = curl(&url, &[], None, 10).await {
                let data = json!({
                    "at": now_ms(), "name": name.to_uppercase(), "temp": d.pointer("/current/temperature_2m"), "code": d.pointer("/current/weather_code"),
                    "high": d.pointer("/daily/temperature_2m_max/0"), "low": d.pointer("/daily/temperature_2m_min/0"),
                    "rain": d.pointer("/daily/precipitation_probability_max/0").cloned().unwrap_or(json!(0)),
                });
                bump(&state, |s| s.weather = Some(data));
            }
        }
        wait(&refresh, 20.0 * 60.0).await;
    }
}

// ---- the calendar ---------------------------------------------------------------------------------

/// Today's calendar: with config.calendar.apple, the Mac's Calendar is read every 5 minutes into calendar.json
/// (calendar.swift); the file is handed to the screen every minute. calendar.showTitles false hides the titles.
pub async fn calendar(state: Shared, cfg: Arc<Config>, refresh: Arc<Notify>) {
    let hand_made = std::env::var("CALENDAR_FILE").ok();
    let file = hand_made.clone().map(PathBuf::from).unwrap_or_else(|| cfg.cache.join("calendar.json"));
    let apple: Vec<String> = if hand_made.is_some() {
        Vec::new()
    } else {
        cfg.json.pointer("/calendar/apple").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
    };
    let titles = cfg.json.pointer("/calendar/showTitles").and_then(Value::as_bool) != Some(false);
    let binary = cfg.cache.join("calendar-bin");
    let mut last_read = 0.0;
    loop {
        if !apple.is_empty() && now_ms() - last_read >= 5.0 * 60000.0 {
            last_read = now_ms();
            if !binary.exists() {
                let src = cfg.dir.join("calendar.swift");
                let _ = run("swiftc", &["-O", &src.to_string_lossy(), "-o", &binary.to_string_lossy()], 120).await;
            }
            let args: Vec<&str> = apple.iter().map(String::as_str).collect();
            if let Some(out) = run(&binary.to_string_lossy(), &args, 30).await {
                if serde_json::from_str::<Value>(&out).is_ok() {
                    let _ = std::fs::write(&file, out);
                }
            }
        }
        if let Some(mut data) = std::fs::read_to_string(&file).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()) {
            if !titles {
                if let Some(events) = data.get_mut("events").and_then(Value::as_array_mut) {
                    for e in events {
                        e["title"] = json!("Meeting");
                    }
                }
            }
            bump(&state, |s| s.calendar = Some(data));
        }
        wait(&refresh, 60.0).await;
    }
}

// ---- the lock and the menu ------------------------------------------------------------------------

/// Whether the Mac's screen is locked, every two seconds (locked.swift, built once). Then the flip clock stays up.
pub async fn lock_watch(state: Shared, cfg: Arc<Config>) {
    let binary = cfg.cache.join("locked-bin");
    if !binary.exists() {
        let src = cfg.dir.join("locked.swift");
        let _ = run("swiftc", &["-O", &src.to_string_lossy(), "-o", &binary.to_string_lossy()], 120).await;
    }
    loop {
        if let Some(out) = run(&binary.to_string_lossy(), &[], 5).await {
            let locked = out.trim() == "1";
            if state.lock().expect("state").locked != locked {
                bump(&state, |s| s.locked = locked);
            }
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

// ---- uptime ---------------------------------------------------------------------------------------

/// An Uptime Kuma status page (config.uptime: { "url": "https://status.example.com", "slug": "main" }), every minute: the
/// page's monitors, the last 100 heartbeats of each and the 24 hour uptime. A failed fetch keeps the last monitors and
/// marks the data not ok, so the view says the page is unreachable instead of calling anything down.
pub async fn uptime(state: Shared, cfg: Arc<Config>, refresh: Arc<Notify>) {
    let Some(u) = cfg.json.get("uptime").cloned() else { return };
    let base = str_of(&u, "url").trim_end_matches('/').to_string();
    if base.is_empty() {
        return;
    }
    let slug = Some(str_of(&u, "slug")).filter(|s| !s.is_empty()).unwrap_or_else(|| "default".into());
    let every = u.get("every").and_then(Value::as_f64).unwrap_or(60.0);
    loop {
        let page = curl(&format!("{base}/api/status-page/{slug}"), &[], None, 10).await;
        let beats = curl(&format!("{base}/api/status-page/heartbeat/{slug}"), &[], None, 10).await;
        let now = now_ms();
        match (page, beats) {
            (Some(page), Some(beats)) => {
                let mut monitors = Vec::new();
                for group in page.get("publicGroupList").and_then(Value::as_array).into_iter().flatten() {
                    for m in group.get("monitorList").and_then(Value::as_array).into_iter().flatten() {
                        let id = m.get("id").map(|i| i.to_string()).unwrap_or_default();
                        let list: Vec<Value> = beats
                            .pointer(&format!("/heartbeatList/{id}"))
                            .and_then(Value::as_array)
                            .map(|a| a.iter().map(|b| json!([b.get("status"), b.get("ping")])).collect())
                            .unwrap_or_default();
                        monitors.push(json!({
                            "name": str_of(m, "name"), "up24": beats.pointer(&format!("/uptimeList/{id}_24")), "beats": list,
                        }));
                    }
                }
                bump(&state, |s| s.uptime = Some(json!({ "at": now, "ok": true, "monitors": monitors })));
            }
            _ => {
                log("uptime: the status page did not answer");
                bump(&state, |s| match s.uptime.as_mut() {
                    Some(v) => v["ok"] = json!(false),
                    None => s.uptime = Some(json!({ "at": now, "ok": false, "monitors": [] })),
                });
            }
        }
        wait(&refresh, every).await;
    }
}

// ---- VMs ------------------------------------------------------------------------------------------

/// Machines whose Claude sessions report to this screen over SSH (config.vms, ssh host names such as "naveen-dev").
/// While the screen runs, each is told to send; when it stops, to send nothing (statusline.sh reads the switch).
pub fn vms(cfg: &Config) -> Vec<String> {
    cfg.json.get("vms").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
}

const VM_ON: &str = "rm -f ~/.config/tabby-pro/screen-off ~/.cache/tabby-pro/feed-down ~/.cache/tabby-pro/feed-slow";
const VM_OFF: &str = "mkdir -p ~/.config/tabby-pro && touch ~/.config/tabby-pro/screen-off";

/// Run one command on a VM over SSH, without its port forwards (an open session already holds them). The error says
/// why it failed: a timeout usually means the VM is asleep; an ssh exit code means it answered but refused.
async fn on_vm(host: &str, command: &str) -> Result<(), String> {
    let child = tokio::process::Command::new("/usr/bin/ssh")
        .args(["-o", "BatchMode=yes", "-o", "ConnectTimeout=5", "-o", "ClearAllForwardings=yes", host, command])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .status();
    match tokio::time::timeout(Duration::from_secs(10), child).await {
        Ok(Ok(s)) if s.success() => Ok(()),
        Ok(Ok(s)) => Err(format!("ssh exited with {}", s.code().map_or("a signal".into(), |c| c.to_string()))),
        Ok(Err(e)) => Err(format!("ssh did not start: {e}")),
        Err(_) => Err("no answer in 10 seconds (asleep?)".into()),
    }
}

/// While the screen runs: tell each VM to send, now and every five minutes (a VM that booted after the screen started
/// still has the switch from the last stop). Logs only when a VM's answer changes.
pub async fn vms_on(cfg: Arc<Config>) {
    let hosts = vms(&cfg);
    if hosts.is_empty() {
        return;
    }
    let mut last: Vec<Option<Result<(), String>>> = vec![None; hosts.len()];
    loop {
        for (i, host) in hosts.iter().enumerate() {
            let result = on_vm(host, VM_ON).await;
            if last[i].as_ref() != Some(&result) {
                match &result {
                    Ok(()) => log(format!("vm {host}: sending status lines")),
                    Err(e) => log(format!("vm {host}: not told to send: {e}")),
                }
                last[i] = Some(result);
            }
        }
        tokio::time::sleep(Duration::from_secs(300)).await;
    }
}

/// The screen is stopping: tell each VM to send nothing until it starts again.
pub async fn vms_off(cfg: &Config) {
    for host in vms(cfg) {
        match on_vm(&host, VM_OFF).await {
            Ok(()) => log(format!("vm {host}: told to stop sending")),
            Err(e) => log(format!("vm {host}: not told to stop: {e}")),
        }
    }
}

// ---- Claude Code spend ----------------------------------------------------------------------------

pub fn usage_file(cfg: &Config) -> PathBuf {
    std::env::var("USAGE_FILE").map(PathBuf::from).unwrap_or_else(|_| cfg.cache.join("usage.json"))
}

/// Every minute: a reading of the limits for the line through the day, and the ledger saved if it changed.
pub async fn usage_keeper(state: Shared, cfg: Arc<Config>) {
    let file = usage_file(&cfg);
    loop {
        tokio::time::sleep(Duration::from_secs(60)).await;
        let mut st = state.lock().expect("state");
        let now = now_ms();
        let (five, seven) = (st.five.map(|l| l.pct), st.seven.map(|l| l.pct));
        st.ledger.sample(now, five, seven);
        st.ledger.save(&file, now);
    }
}

/// What to show, chosen in the Tabby Pro menu, every 3 seconds. No file means everything.
pub async fn show(state: Shared) {
    let file = std::env::var("SHOW_FILE").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config/tabby-pro/show.json"));
    let mut last: Option<String> = None;
    loop {
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        if last.as_ref() != Some(&text) {
            let parsed = if text.is_empty() { Some(json!({})) } else { serde_json::from_str::<Value>(&text).ok() };
            if let Some(v) = parsed {
                last = Some(text);
                bump(&state, |s| s.show = Show::from_json(&v));
            }
        }
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
}
