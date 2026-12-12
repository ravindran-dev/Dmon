//! OpenAI Codex, from its local session logs only. Every `token_count` event
//! carries the limits, with their real lengths.
use super::logs::{self, count, finalize, iso, length_label, window};
use crate::util;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const FAMILY: &str = "codex";
const DAY: f64 = 86400.0;

type Files = Vec<(f64, PathBuf)>;

fn find(dir: &Path, files: &mut Files) {
    for path in logs::entries(dir) {
        if path.is_dir() && !path.is_symlink() {
            find(&path, files);
        } else if logs::is_jsonl(&path) {
            files.extend(logs::modified(&path).map(|at| (at, path)));
        }
    }
}

#[derive(Default)]
pub struct Collector {
    reader: logs::Appended,
    day: f64,
    /// input, cached input, output, reasoning, total
    tokens: [i64; 5],
    events: u64,
    looked_at: Files,
    limits: Option<(Option<f64>, Value)>,
}

/// The newest limits in a few recent logs; those of Codex itself win.
fn newest_limits(files: &[(f64, PathBuf)]) -> Option<(Option<f64>, Value)> {
    let mut best: Option<(Option<f64>, Value)> = None;
    for (_, path) in files {
        let mut found = false;
        logs::newest_first(path, "\"used_percent\"", |record| {
            let payload = &record["payload"];
            let limits = &payload["rate_limits"];
            if payload["type"] != "token_count" || !(limits["primary"].is_object() || limits["secondary"].is_object()) {
                return true;
            }
            found = limits["limit_id"] == FAMILY;
            if found || best.is_none() {
                best = Some((iso(&record["timestamp"]), limits.clone()));
            }
            !found
        });
        if found {
            break;
        }
    }
    best
}

impl Collector {
    fn read_today(&mut self, files: &Files) {
        let start = logs::midnight();
        if self.day != start {
            self.day = start;
            self.reader = Default::default();
            self.tokens = [0; 5];
            self.events = 0;
        }
        for (_, path) in files.iter().take_while(|f| f.0 >= start) {
            let (tokens, events) = (&mut self.tokens, &mut self.events);
            self.reader.read(path, |record| {
                let payload = &record["payload"];
                if payload["type"] != "token_count" || iso(&record["timestamp"]).is_none_or(|t| t < start) {
                    return;
                }
                let usage = &payload["info"]["last_token_usage"];
                let keys = ["input_tokens", "cached_input_tokens", "output_tokens", "reasoning_output_tokens", "total_tokens"];
                for (sum, key) in tokens.iter_mut().zip(keys) {
                    *sum += count(&usage[key]);
                }
                *events += 1;
            });
        }
    }

    pub fn collect(&mut self) -> Value {
        let dir = util::home().join(".codex");
        let mut files = Files::new();
        find(&dir.join("sessions"), &mut files);
        files.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
        let newest = files[..files.len().min(3)].to_vec();
        if newest != self.looked_at {
            self.limits = newest_limits(&files[..files.len().min(6)]);
            self.looked_at = newest;
        }
        self.read_today(&files);

        let (as_of, limits) = self.limits.clone().unwrap_or_default();
        let mut windows: Vec<Value> = ["primary", "secondary"]
            .iter()
            .filter(|slot| !limits[**slot]["used_percent"].is_null())
            .map(|slot| {
                let w = &limits[*slot];
                let minutes = w["window_minutes"].as_i64();
                let resets = w["resets_at"].as_f64().filter(|t| *t != 0.0);
                window(&json!(slot), &length_label(minutes), minutes, &w["used_percent"], resets, &Value::Null)
            })
            .collect();
        windows.sort_by_key(|w| w["minutes"].as_i64().unwrap_or(0)); // the shortest is the outer ring
        let windows = finalize(&windows, as_of);
        let idle = files.first().map(|f| util::now() - f.0);
        let all_expired = windows.iter().all(|w| w["expired"] == true);
        let [input, cached, output, reasoning, total] = self.tokens;
        json!({
            // hidden when unused for 30 days, or when nothing about it is known any more
            "available": !windows.is_empty() && idle.is_some_and(|i| i < 30.0 * DAY && !(all_expired && i > DAY)),
            "configured": dir.is_dir(),
            "fetched_at": as_of,
            "plan": limits["plan_type"],
            "windows": windows,
            "tokens_today": (self.events > 0).then(|| json!({"input": input, "cached_input": cached, "output": output,
                                                             "reasoning": reasoning, "total": total})),
            "session": files.first().zip(idle).map(|(f, i)| json!({"last_activity": f.0, "active": i < 600.0})),
            "data_dir": dir.to_string_lossy(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_codex_limits_win_over_other_families() {
        let path = std::env::temp_dir().join(format!("dmon-codex-{}.jsonl", std::process::id()));
        let line = |family: &str, used: i64| {
            json!({"timestamp": "2026-12-12T10:00:00Z", "payload": {"type": "token_count",
                "rate_limits": {"limit_id": family, "primary": {"used_percent": used, "window_minutes": 300}}}}).to_string()
        };
        std::fs::write(&path, [line("codex", 1), line("codex", 2), line("premium", 3)].join("\n")).unwrap();
        let (_, limits) = newest_limits(&[(1.0, path.clone())]).unwrap();
        assert_eq!(limits["primary"]["used_percent"], 2);
        std::fs::write(&path, line("premium", 3)).unwrap();
        assert_eq!(newest_limits(&[(1.0, path.clone())]).unwrap().1["primary"]["used_percent"], 3);
        std::fs::remove_file(path).unwrap();
    }
}
