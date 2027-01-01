//! Reading the session logs, and the limit windows made from them.
use crate::util;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

pub fn entries(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect()
}

pub fn is_jsonl(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "jsonl")
}

pub fn modified(path: &Path) -> Option<f64> {
    let at = std::fs::metadata(path).ok()?.modified().ok()?;
    Some(at.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs_f64())
}

/// An ISO 8601 time as seconds since 1970.
pub fn iso(value: &Value) -> Option<f64> {
    let local = glib::TimeZone::local();
    let t = glib::DateTime::from_iso8601(value.as_str()?, Some(&local)).ok()?;
    Some(t.to_unix() as f64 + t.microsecond() as f64 / 1e6)
}

pub fn midnight() -> f64 {
    let start = glib::DateTime::now_local().and_then(|t| glib::DateTime::from_local(t.year(), t.month(), t.day_of_month(), 0, 0, 0.0));
    start.map_or(0.0, |t| t.to_unix() as f64)
}

pub fn count(value: &Value) -> i64 {
    value.as_f64().unwrap_or(0.0) as i64
}

pub fn text(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| !s.is_empty())
}

/// Reads only what was appended since the last call, line by line: the logs
/// reach tens of megabytes.
#[derive(Default)]
pub struct Appended(HashMap<PathBuf, u64>);

impl Appended {
    pub fn read(&mut self, path: &Path, mut each: impl FnMut(Value)) {
        let Ok(mut file) = File::open(path) else {
            self.0.remove(path);
            return;
        };
        let size = file.metadata().map_or(0, |m| m.len());
        let mut at = self.0.get(path).copied().filter(|at| *at <= size).unwrap_or(0);
        if at == size || file.seek(SeekFrom::Start(at)).is_err() {
            return;
        }
        let mut reader = BufReader::with_capacity(1 << 16, file);
        let mut line = Vec::new();
        // a last line without its end is still being written: next time
        while reader.read_until(b'\n', &mut line).is_ok() && line.last() == Some(&b'\n') {
            at += line.len() as u64;
            if let Ok(record) = serde_json::from_slice(&line) {
                each(record);
            }
            line.clear();
        }
        self.0.insert(path.to_path_buf(), at);
    }
}

/// Records containing `needle` from the end of a log, newest first, until
/// `each` says to stop.
pub fn newest_first(path: &Path, needle: &str, mut each: impl FnMut(Value) -> bool) {
    const LIMIT: u64 = 4_000_000;
    let mut data = Vec::new();
    let read = File::open(path).and_then(|mut f| {
        let skip = f.metadata()?.len().saturating_sub(LIMIT);
        f.seek(SeekFrom::Start(skip))?;
        f.read_to_end(&mut data)?;
        Ok(skip > 0)
    });
    let Ok(cut) = read else { return };
    let data = String::from_utf8_lossy(&data);
    let lines = data.split('\n').skip(cut as usize).collect::<Vec<_>>();
    for line in lines.into_iter().rev().filter(|l| l.contains(needle)) {
        if let Ok(record) = serde_json::from_str(line) {
            if !each(record) {
                return;
            }
        }
    }
}

pub fn window(id: &Value, label: &str, minutes: Option<i64>, used: &Value, resets_at: Option<f64>, severity: &Value) -> Value {
    json!({"id": id, "label": label, "minutes": minutes, "used": used, "resets_at": resets_at, "severity": severity})
}

/// Add what is left and window pace. A window that reset after the numbers were
/// taken has an unknown use, which is not the same as none.
pub fn finalize(windows: &[Value], as_of: Option<f64>) -> Vec<Value> {
    let now = util::now();
    windows
        .iter()
        .map(|w| {
            let resets_at = w["resets_at"].as_f64().filter(|r| *r != 0.0);
            let expired = resets_at.is_some_and(|r| r <= now && as_of.is_none_or(|t| t < r));
            let used = w["used"].as_f64().filter(|_| !expired);
            let elapsed_pct = resets_at
                .zip(w["minutes"].as_f64().filter(|m| *m > 0.0))
                .filter(|_| !expired)
                .map(|(reset, minutes)| {
                    let total = minutes * 60.0;
                    let remaining_secs = (reset - now).clamp(0.0, total);
                    ((total - remaining_secs) / total * 100.0).clamp(0.0, 100.0)
                });
            let projected = used.zip(elapsed_pct).and_then(|(u, e)| (e >= 5.0).then(|| (u / e * 100.0).min(999.0)));
            let mut out = w.clone();
            out["last_used"] = w["used"].clone();
            out["last_remaining"] = w["used"].as_f64().map(|u| (100.0 - u).max(0.0)).into();
            out["used"] = used.into();
            out["remaining"] = used.map(|u| (100.0 - u).max(0.0)).into();
            out["expired"] = expired.into();
            out["elapsed_percent"] = elapsed_pct.into();
            out["projected_used"] = projected.into();
            out
        })
        .collect()
}

/// A window is named after its real length, never after the plan.
pub fn length_label(minutes: Option<i64>) -> String {
    match minutes {
        None => "Limit".into(),
        Some(300) => "5-hour".into(),
        Some(1440) => "Daily".into(),
        Some(10080) => "Weekly".into(),
        Some(43200) => "30-day".into(),
        Some(44640) => "Monthly".into(),
        Some(m) if m % 1440 == 0 => format!("{}-day", m / 1440),
        Some(m) if m % 60 == 0 => format!("{}-hour", m / 60),
        Some(m) => format!("{m}-minute"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn appended_reads_each_line_once_and_waits_for_the_end() {
        let path = std::env::temp_dir().join(format!("dmon-appended-{}.jsonl", std::process::id()));
        std::fs::write(&path, "{\"a\":1}\nbroken\n{\"a\":2}\n{\"a\":").unwrap();
        let mut reader = Appended::default();
        let read = |r: &mut Appended| {
            let mut seen = vec![];
            r.read(&path, |v| seen.push(v["a"].as_i64().unwrap()));
            seen
        };
        assert_eq!(read(&mut reader), [1, 2]);
        assert!(read(&mut reader).is_empty());
        std::fs::OpenOptions::new().append(true).open(&path).unwrap().write_all(b"3}\n").unwrap();
        assert_eq!(read(&mut reader), [3]);
        std::fs::write(&path, "{\"a\":9}\n").unwrap(); // replaced by a shorter file
        assert_eq!(read(&mut reader), [9]);
        let mut newest = vec![];
        std::fs::write(&path, "{\"a\":1}\n{\"b\":2}\n{\"a\":3}\n").unwrap();
        newest_first(&path, "\"a\"", |v| {
            newest.push(v["a"].as_i64().unwrap());
            true
        });
        assert_eq!(newest, [3, 1]);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_reset_window_is_unknown_not_empty() {
        let now = util::now();
        let w = |reset: f64| window(&json!("x"), "5-hour", Some(300), &json!(40), Some(reset), &Value::Null);
        let out = finalize(&[w(now - 10.0), w(now + 10.0)], Some(now - 100.0));
        assert_eq!((&out[0]["expired"], &out[0]["remaining"]), (&json!(true), &Value::Null));
        assert_eq!((&out[1]["expired"], &out[1]["remaining"]), (&json!(false), &json!(60.0)));
    }

    #[test]
    fn labels_and_times() {
        assert_eq!(length_label(Some(300)), "5-hour");
        assert_eq!(length_label(Some(4320)), "3-day");
        assert_eq!(length_label(Some(90)), "90-minute");
        assert_eq!(iso(&json!("2026-12-12T10:00:00.250Z")), Some(1797069600.25));
        assert_eq!(iso(&json!("2026-12-12T15:30:00+05:30")), Some(1797069600.0));
        assert_eq!(iso(&Value::Null), None);
    }
}
