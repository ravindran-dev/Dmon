//! Claude Code. The limits are the server's own numbers: the copy Claude Code
//! keeps in ~/.claude.json, or the same request it makes itself, whichever is
//! newer. Tokens and sessions come from today's logs.
use super::live::{self, Failure};
use super::logs::{self, count, finalize, iso, text, window};
use super::Feed;
use crate::{aiconf, util};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;

/// (name in older answers, kind, label, minutes)
const KINDS: [(&str, &str, &str, i64); 4] = [
    ("five_hour", "session", "5-hour", 300),
    ("seven_day", "weekly_all", "Weekly", 10080),
    ("seven_day_opus", "weekly_opus", "Weekly · Opus", 10080),
    ("seven_day_sonnet", "weekly_sonnet", "Weekly · Sonnet", 10080),
];

fn windows(usage: &Value) -> Vec<Value> {
    if let Some(limits) = usage["limits"].as_array().filter(|l| !l.is_empty()) {
        return limits
            .iter()
            .map(|limit| {
                let kind = limit["kind"].as_str();
                let (label, minutes) = match KINDS.iter().find(|k| Some(k.1) == kind) {
                    Some(k) => (k.2.to_string(), Some(k.3)),
                    None => (aiconf::title_case(text(&limit["group"]).or(kind).unwrap_or("Limit")), None),
                };
                window(&limit["kind"], &label, minutes, &limit["percent"], iso(&limit["resets_at"]), &limit["severity"])
            })
            .collect();
    }
    KINDS
        .iter()
        .filter(|k| !usage[k.0]["utilization"].is_null() || !usage[k.0]["utilization_precise"].is_null())
        .map(|k| {
            let w = &usage[k.0];
            let util = if w["utilization_precise"].is_number() { &w["utilization_precise"] } else { &w["utilization"] };
            window(&json!(k.1), k.2, Some(k.3), util, iso(&w["resets_at"]), &Value::Null)
        })
        .collect()
}

fn read_plan() -> Option<String> {
    let saved = aiconf::read_json(util::home().join(".claude/.credentials.json"))?;
    let oauth = &saved["claudeAiOauth"];
    text(&oauth["subscriptionType"])
        .or_else(|| text(&oauth["rateLimitTier"]))
        .map(|s| s.strip_prefix("default_claude_").unwrap_or(s).replace('_', " "))
}

pub fn fetch() -> Result<Vec<Value>, Failure> {
    let saved = aiconf::read_json(util::home().join(".claude/.credentials.json")).unwrap_or_default();
    let login = &saved["claudeAiOauth"];
    let token = text(&login["accessToken"]).ok_or_else(|| Failure::new("Claude Code is not signed in"))?;
    if login["expiresAt"].as_f64().is_some_and(|ms| ms != 0.0 && ms / 1000.0 < util::now()) {
        return Err(Failure::new("login expired - open Claude Code to renew it"));
    }
    let headers = ["anthropic-beta: oauth-2025-04-20", "Accept: application/json", "User-Agent: ai-usage-monitor/1.0"];
    Ok(windows(&live::request("https://api.anthropic.com/api/oauth/usage", token, &headers, None)?))
}

#[derive(Default)]
struct Session {
    cwd: Value,
    model: Value,
    last: f64,
    messages: u64,
}

#[derive(Default)]
pub struct Collector {
    reader: logs::Appended,
    day: f64,
    /// message id -> input, output, cache write, cache read
    messages: HashMap<String, [i64; 4]>,
    sessions: HashMap<PathBuf, Session>,
    read_at: Option<f64>,
    cached: Option<(Option<f64>, Vec<Value>)>,
}

impl Collector {
    fn read_cache(&mut self) {
        let path = util::home().join(".claude.json");
        let modified = logs::modified(&path);
        if modified.is_some() && modified == self.read_at {
            return;
        }
        self.read_at = modified;
        let file = aiconf::read_json(path).unwrap_or_default();
        let cache = &file["cachedUsageUtilization"];
        self.cached = cache["utilization"].is_object().then(|| {
            let fetched = cache["fetchedAtMs"].as_f64().filter(|ms| *ms != 0.0).map(|ms| ms / 1000.0);
            (fetched, windows(&cache["utilization"]))
        });
    }

    fn read_logs(&mut self) {
        let start = logs::midnight();
        if self.day != start {
            self.day = start;
            self.messages.clear();
            self.sessions.clear();
            self.reader = Default::default();
        }
        let files = logs::entries(&util::home().join(".claude/projects")).into_iter().flat_map(|dir| logs::entries(&dir));
        for path in files.filter(|p| logs::is_jsonl(p)) {
            if logs::modified(&path).is_none_or(|t| t < start) {
                continue;
            }
            let (messages, sessions) = (&mut self.messages, &mut self.sessions);
            self.reader.read(&path, |record| {
                let Some(at) = iso(&record["timestamp"]).filter(|t| *t >= start) else { return };
                let session = sessions.entry(path.clone()).or_default();
                if text(&record["cwd"]).is_some() {
                    session.cwd = record["cwd"].clone();
                }
                session.last = session.last.max(at);
                let message = &record["message"];
                let usage = &message["usage"];
                if record["type"] != "assistant" || !usage.is_object() {
                    return;
                }
                let id = text(&message["id"]).or(record["uuid"].as_str()).unwrap_or("");
                let tokens = ["input_tokens", "output_tokens", "cache_creation_input_tokens", "cache_read_input_tokens"];
                // a message is logged once per block, each time with its whole use
                if messages.insert(id.into(), tokens.map(|k| count(&usage[k]))).is_none() {
                    session.messages += 1;
                }
                if text(&message["model"]).is_some() {
                    session.model = message["model"].clone();
                }
            });
        }
    }

    pub fn collect(&mut self, feed: &Feed) -> Value {
        self.read_cache();
        self.read_logs();
        let mut source = self.cached.as_ref().map(|_| "cache");
        let mut limits = self.cached.clone();
        if let Some((at, windows)) = &feed.answer {
            if limits.as_ref().is_none_or(|l| *at > l.0.unwrap_or(0.0)) {
                source = Some("live");
                limits = Some((Some(*at), windows.clone()));
            }
        }
        let (fetched, windows) = limits.unwrap_or_default();
        let [input, output, write, read] =
            self.messages.values().fold([0; 4], |sum, m| std::array::from_fn(|i| sum[i] + m[i]));
        let tokens = (!self.messages.is_empty()).then(|| {
            json!({"input": input, "output": output, "cache_write": write, "cache_read": read,
                   "total": input + output + write + read})
        });
        let session = self.sessions.values().max_by(|a, b| a.last.total_cmp(&b.last)).map(|s| {
            json!({"cwd": s.cwd, "model": s.model, "last_activity": s.last, "messages": s.messages,
                   "active": util::now() - s.last < 600.0})
        });
        let dir = util::home().join(".claude");
        json!({
            "available": !windows.is_empty() || tokens.is_some() || session.is_some(),
            "source": source,
            "plan": read_plan(),
            "refreshing": feed.running,
            "live_error": feed.error,
            "live_retry_at": feed.retry_at,
            "configured": dir.is_dir() || util::home().join(".claude.json").exists(),
            "fetched_at": fetched,
            "windows": finalize(&windows, fetched),
            "tokens_today": tokens,
            "sessions_today": self.sessions.len(),
            "session": session,
            "data_dir": dir.to_string_lossy(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_answer_shapes() {
        let new = windows(&json!({"limits": [
            {"kind": "session", "percent": 12, "resets_at": "2026-12-12T10:00:00Z", "severity": "normal"},
            {"kind": "weekly_new", "group": "weekly max", "percent": 3}]}));
        assert_eq!((&new[0]["label"], &new[0]["minutes"], &new[0]["used"]), (&json!("5-hour"), &json!(300), &json!(12)));
        assert_eq!((&new[1]["label"], &new[1]["resets_at"]), (&json!("Weekly Max"), &Value::Null));
        let old = windows(&json!({"five_hour": {"utilization": 7.5}, "seven_day": {"utilization": null}}));
        assert_eq!(old.len(), 1);
        assert_eq!((&old[0]["id"], &old[0]["used"]), (&json!("session"), &json!(7.5)));
    }
}
