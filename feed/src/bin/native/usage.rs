//! Claude Code spend for today, kept across restarts. Each status line carries a session's cost so far (cumulative, as
//! Claude Code reports it); today's spend is each session's cost now minus its cost at midnight. A session started today
//! counts from zero; one started before midnight counts from its first reading today. The 5 hour and 7 day limits are
//! sampled every five minutes for the line through the day. Saved to ~/.cache/tabby-pro/usage.json (or USAGE_FILE).

use std::collections::HashMap;
use std::path::Path;

use chrono::{Local, TimeZone};
use serde_json::{json, Map, Value};

const SAMPLE_EVERY_MS: f64 = 5.0 * 60_000.0;

#[derive(Clone, Debug, Default)]
pub struct Spend {
    pub title: String,
    pub folder: String,
    /// Cost and lines at the start of today (or when first seen today).
    pub base: f64,
    pub last: f64,
    pub added0: f64,
    pub added: f64,
    pub removed0: f64,
    pub removed: f64,
    /// When its last status line came.
    pub seen: f64,
}

impl Spend {
    pub fn today(&self) -> f64 {
        (self.last - self.base).max(0.0)
    }
}

/// One reading of the limits: when, and the 5 hour and 7 day use in percent.
pub type Sample = (f64, Option<f64>, Option<f64>);

#[derive(Clone, Debug, Default)]
pub struct Ledger {
    pub day: String,
    pub sessions: HashMap<String, Spend>,
    pub samples: Vec<Sample>,
    /// Changed since the last save.
    pub dirty: bool,
}

fn today() -> String {
    Local::now().format("%Y-%m-%d").to_string()
}

/// Midnight today, local time, in ms since 1970.
pub fn midnight_ms() -> f64 {
    let d = Local::now().date_naive().and_hms_opt(0, 0, 0).expect("midnight");
    Local.from_local_datetime(&d).earliest().map_or(0.0, |t| t.timestamp_millis() as f64)
}

impl Ledger {
    /// A new day: what each session cost so far becomes its starting point, and the limit line starts again.
    fn roll(&mut self) {
        let d = today();
        if d == self.day {
            return;
        }
        for s in self.sessions.values_mut() {
            s.base = s.last;
            s.added0 = s.added;
            s.removed0 = s.removed;
        }
        self.samples.clear();
        self.day = d;
        self.dirty = true;
    }

    /// A status line arrived for session `id`.
    #[allow(clippy::too_many_arguments)]
    pub fn record(&mut self, id: &str, cost: Option<f64>, duration_ms: Option<f64>, added: Option<f64>, removed: Option<f64>, title: &str, folder: &str, now: f64) {
        self.roll();
        let Some(cost) = cost else { return };
        let (added, removed) = (added.unwrap_or(0.0), removed.unwrap_or(0.0));
        let started_today = duration_ms.is_some_and(|d| d <= now - midnight_ms());
        let s = self.sessions.entry(id.to_string()).or_insert_with(|| {
            if started_today {
                Spend::default()
            } else {
                Spend { base: cost, last: cost, added0: added, added, removed0: removed, removed, ..Default::default() }
            }
        });
        // The count started again (a resumed session): keep what was spent today and add from here.
        // The new count began at zero, so today is what was spent before it plus the new count.
        if cost < s.last {
            s.base -= s.last;
        }
        if added < s.added {
            s.added0 -= s.added;
        }
        if removed < s.removed {
            s.removed0 -= s.removed;
        }
        s.last = cost;
        s.seen = now;
        s.added = added;
        s.removed = removed;
        if !title.is_empty() {
            s.title = title.to_string();
        }
        if !folder.is_empty() {
            s.folder = folder.to_string();
        }
        self.dirty = true;
    }

    /// The limits, at most every five minutes.
    pub fn sample(&mut self, now: f64, five: Option<f64>, seven: Option<f64>) {
        self.roll();
        if five.is_none() && seven.is_none() {
            return;
        }
        if self.samples.last().is_some_and(|s| now - s.0 < SAMPLE_EVERY_MS) {
            return;
        }
        self.samples.push((now, five, seven));
        self.dirty = true;
    }

    pub fn spent(&self) -> f64 {
        // From +0.0: an empty f64 sum is -0.0, which prints as "-0.00".
        self.sessions.values().map(Spend::today).fold(0.0, |a, b| a + b)
    }

    /// Sessions that cost something today.
    pub fn active(&self) -> usize {
        self.sessions.values().filter(|s| s.today() > 0.004).count()
    }

    pub fn lines(&self) -> (f64, f64) {
        self.sessions.values().fold((0.0, 0.0), |(a, r), s| (a + (s.added - s.added0).max(0.0), r + (s.removed - s.removed0).max(0.0)))
    }

    /// The costliest sessions today, most first.
    pub fn top(&self, n: usize) -> Vec<&Spend> {
        let mut list: Vec<&Spend> = self.sessions.values().filter(|s| s.today() > 0.004).collect();
        list.sort_by(|a, b| b.today().total_cmp(&a.today()));
        list.truncate(n);
        list
    }

    fn to_json(&self) -> Value {
        let sessions: Map<String, Value> = self
            .sessions
            .iter()
            .map(|(id, s)| {
                (id.clone(), json!({ "title": s.title, "folder": s.folder, "base": s.base, "last": s.last, "added0": s.added0, "added": s.added, "removed0": s.removed0, "removed": s.removed, "seen": s.seen }))
            })
            .collect();
        let samples: Vec<Value> = self.samples.iter().map(|(t, f, s)| json!([t, f, s])).collect();
        json!({ "day": self.day, "sessions": sessions, "samples": samples })
    }

    fn from_json(v: &Value) -> Ledger {
        let num = |v: &Value, k: &str| v.get(k).and_then(Value::as_f64).unwrap_or(0.0);
        let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let sessions = v
            .get("sessions")
            .and_then(Value::as_object)
            .map(|m| {
                m.iter()
                    .map(|(id, s)| {
                        let spend = Spend {
                            title: text(s, "title"),
                            folder: text(s, "folder"),
                            base: num(s, "base"),
                            last: num(s, "last"),
                            added0: num(s, "added0"),
                            added: num(s, "added"),
                            removed0: num(s, "removed0"),
                            removed: num(s, "removed"),
                            seen: num(s, "seen"),
                        };
                        (id.clone(), spend)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let samples = v
            .get("samples")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|s| Some((s.get(0)?.as_f64()?, s.get(1).and_then(Value::as_f64), s.get(2).and_then(Value::as_f64)))).collect())
            .unwrap_or_default();
        let mut ledger = Ledger { day: text(v, "day"), sessions, samples, dirty: false };
        ledger.roll();
        ledger
    }

    pub fn load(path: &Path) -> Ledger {
        let mut ledger = std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).map(|v| Ledger::from_json(&v)).unwrap_or_default();
        ledger.roll();
        ledger
    }

    pub fn save(&mut self, path: &Path, now: f64) {
        if !self.dirty {
            return;
        }
        // Sessions not heard from for two days go, so the file stays small.
        self.sessions.retain(|_, s| now - s.seen < 2.0 * 86_400_000.0);
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, self.to_json().to_string()).is_ok() && std::fs::rename(&tmp, path).is_ok() {
            self.dirty = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spend_counts_from_midnight_and_survives_a_restarted_count() {
        let now = midnight_ms() + 3_600_000.0;
        let mut l = Ledger::default();
        // Started yesterday: counts from its first reading today.
        l.record("old", Some(10.0), Some(30.0 * 3_600_000.0), Some(100.0), Some(5.0), "Old", "work", now);
        l.record("old", Some(12.5), Some(30.0 * 3_600_000.0), Some(140.0), Some(5.0), "Old", "work", now);
        // Started today: counts from zero.
        l.record("new", Some(3.0), Some(600_000.0), Some(20.0), Some(2.0), "New", "work", now);
        assert!((l.spent() - 5.5).abs() < 1e-9);
        assert_eq!(l.lines(), (60.0, 2.0));
        // The new one's count starts again (resumed): today's 3.0 is kept.
        l.record("new", Some(1.0), Some(60_000.0), Some(4.0), Some(0.0), "", "", now);
        assert!((l.spent() - 6.5).abs() < 1e-9);
        assert_eq!(l.top(1)[0].title, "New");
    }

    #[test]
    fn a_saved_ledger_reads_back() {
        let now = midnight_ms() + 3_600_000.0;
        let mut l = Ledger::default();
        l.record("a", Some(2.0), Some(1000.0), Some(1.0), Some(1.0), "A", "f", now);
        l.sample(now, Some(40.0), Some(12.0));
        let back = Ledger::from_json(&l.to_json());
        assert!((back.spent() - 2.0).abs() < 1e-9);
        assert_eq!(back.samples.len(), 1);
    }
}
