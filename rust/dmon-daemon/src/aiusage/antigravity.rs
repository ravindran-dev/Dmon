//! Antigravity: the quota Google reports for agy's own login, and today's
//! sessions from its local history.
use super::live::{self, Failure};
use super::logs::{self, finalize, iso, text, window};
use super::Feed;
use crate::{aiconf, util};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Duration;

const API: &str = "https://daily-cloudcode-pa.googleapis.com/v1internal:";
const HEADERS: [&str; 2] = ["Accept: application/json", "User-Agent: antigravity/2.24.0 linux/amd64"];

/// agy's login: its own file, or the keyring.
fn saved_login() -> Option<Value> {
    let path = super::agy_dir().join("antigravity-oauth-token");
    aiconf::read_json(path.clone())
        .or_else(|| {
            // caught while agy was writing it
            path.exists().then(|| std::thread::sleep(Duration::from_millis(250)))?;
            aiconf::read_json(path)
        })
        .or_else(|| {
            let lookup = ["secret-tool", "lookup", "service", "gemini", "username", "antigravity"];
            let (ok, out) = util::run(&lookup, Duration::from_secs(2));
            serde_json::from_str(&out).ok().filter(|_| ok)
        })
}

fn current_model() -> Value {
    aiconf::read_json(super::agy_dir().join("settings.json")).map(|s| s["model"].clone()).unwrap_or_default()
}

/// The 5-hour and weekly windows of the group the current model belongs to.
fn windows(quota: &Value, model: &str) -> Vec<Value> {
    let partner = |name: &str, words: &[&str]| words.iter().any(|w| name.to_lowercase().contains(w));
    let wanted = partner(model, &["claude", "gpt", "opus", "sonnet"]);
    let Some(groups) = quota["groups"].as_array() else { return vec![] };
    let group = groups
        .iter()
        .find(|g| partner(g["displayName"].as_str().unwrap_or(""), &["claude", "gpt"]) == wanted)
        .or(groups.first());
    let mut windows: Vec<Value> = group
        .and_then(|g| g["buckets"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|bucket| {
            let length = text(&bucket["window"]);
            let (label, minutes) = match length {
                Some("5h") => ("5-hour", Some(300)),
                Some("weekly") => ("Weekly", Some(10080)),
                _ => (text(&bucket["displayName"]).or(length).unwrap_or("Limit"), None),
            };
            let resets = iso(&bucket["resetTime"]);
            // an exhausted bucket leaves the fraction out
            let left = bucket["remainingFraction"].as_f64().or(resets.map(|_| 0.0))?;
            let used = ((1.0 - left) * 100.0).clamp(0.0, 100.0);
            let id = if text(&bucket["bucketId"]).is_some() { &bucket["bucketId"] } else { &bucket["window"] };
            Some(window(id, label, minutes, &json!(used), resets, &Value::Null))
        })
        .collect();
    windows.sort_by_key(|w| w["minutes"].as_i64().unwrap_or(999_999));
    windows
}

/// The plan's name (if it was given) and the quota.
pub fn fetch() -> (Option<String>, Result<Vec<Value>, Failure>) {
    let mut plan = None;
    let result = (|| {
        let saved = saved_login().ok_or_else(|| Failure::new("Antigravity is not signed in"))?;
        let login = if saved["token"].is_object() { &saved["token"] } else { &saved };
        let token = text(&login["access_token"]).ok_or_else(|| Failure::new("Antigravity is not signed in"))?;
        if iso(&login["expiry"]).is_some_and(|t| t < util::now()) {
            return Err(Failure::new("login expired - open agy to renew it"));
        }
        let metadata = json!({"metadata": {"ideType": "IDE_UNSPECIFIED", "platform": "PLATFORM_UNSPECIFIED", "pluginType": "GEMINI"}});
        let account = match live::request(&format!("{API}loadCodeAssist"), token, &HEADERS, Some(&metadata)) {
            Ok(account) => account,
            Err(e) if e.status.is_some() => Value::Null,
            Err(e) => return Err(e),
        };
        let tier = if account["paidTier"].is_object() { &account["paidTier"] } else { &account["currentTier"] };
        plan = text(&tier["name"]).map(String::from);
        let body = text(&account["cloudaicompanionProject"]).map_or(json!({}), |p| json!({"project": p}));
        let quota = live::request(&format!("{API}retrieveUserQuotaSummary"), token, &HEADERS, Some(&body)).map_err(|mut e| {
            if matches!(e.status, Some(401 | 403)) {
                e.message = "login expired - open agy to renew it".into();
            }
            e
        })?;
        Ok(windows(&quota, current_model().as_str().unwrap_or("")))
    })();
    (plan, result)
}

#[derive(Default)]
struct Session {
    cwd: Value,
    last: f64,
    messages: u64,
}

#[derive(Default)]
pub struct Collector {
    pub plan: Option<String>,
    reader: logs::Appended,
    day: f64,
    sessions: HashMap<String, Session>,
    /// When the keyring was last asked, and whether it had a login.
    keyring: Option<(f64, bool)>,
}

impl Collector {
    fn signed_in(&mut self) -> bool {
        let now = util::now();
        match self.keyring {
            Some((at, known)) if now - at < 300.0 => known,
            _ => {
                let known = saved_login().is_some();
                self.keyring = Some((now, known));
                known
            }
        }
    }

    pub fn collect(&mut self, feed: &Feed) -> Value {
        let dir = super::agy_dir();
        let start = logs::midnight();
        if self.day != start {
            self.day = start;
            self.sessions.clear();
            self.reader = Default::default();
        }
        let sessions = &mut self.sessions;
        self.reader.read(&dir.join("history.jsonl"), |record| {
            let Some(at) = record["timestamp"].as_f64().map(|ms| ms / 1000.0).filter(|t| *t >= start) else { return };
            let id = text(&record["conversationId"]).unwrap_or("default");
            let session = sessions.entry(id.into()).or_default();
            if text(&record["workspace"]).is_some() {
                session.cwd = record["workspace"].clone();
            }
            session.last = session.last.max(at);
            session.messages += (record["type"] != "slash_command") as u64;
        });
        // Antigravity CLI also writes conversation logs under brain/<id>/
        if self.sessions.is_empty() {
            for entry in logs::entries(&dir.join("brain")) {
                if let Some(at) = logs::modified(&entry).filter(|t| *t >= start) {
                    let id = entry.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    let session = self.sessions.entry(id).or_default();
                    session.last = session.last.max(at);
                }
            }
        }
        let session = self.sessions.values().max_by(|a, b| a.last.total_cmp(&b.last)).map(|s| {
            json!({"cwd": s.cwd, "model": current_model(), "last_activity": s.last, "messages": s.messages,
                   "active": util::now() - s.last < 600.0})
        });
        let (fetched, windows) = match &feed.answer {
            Some((at, windows)) => (Some(*at), windows.as_slice()),
            None => (None, &[][..]),
        };
        let configured = dir.is_dir()
            && (dir.join("antigravity-oauth-token").is_file() || feed.answer.is_some() || self.signed_in());
        json!({
            "available": !windows.is_empty() || session.is_some(),
            "source": fetched.map(|_| "live"),
            "plan": self.plan,
            "refreshing": feed.running,
            "live_error": feed.error,
            "live_retry_at": feed.retry_at,
            "configured": configured,
            "fetched_at": fetched,
            "windows": finalize(windows, fetched),
            "tokens_today": null,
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
    fn the_group_follows_the_model_and_an_empty_bucket_is_used_up() {
        let quota = json!({"groups": [
            {"displayName": "Gemini", "buckets": [
                {"window": "weekly", "bucketId": "w", "remainingFraction": 0.25},
                {"window": "5h", "resetTime": "2026-12-12T10:00:00Z"},
                {"window": "daily"}]},
            {"displayName": "Claude and GPT", "buckets": [{"window": "5h", "remainingFraction": 1}]}]});
        let gemini = windows(&quota, "gemini-3-pro");
        assert_eq!(gemini.iter().map(|w| w["label"].as_str().unwrap()).collect::<Vec<_>>(), ["5-hour", "Weekly"]);
        assert_eq!((&gemini[0]["used"], &gemini[1]["used"]), (&json!(100.0), &json!(75.0)));
        assert_eq!(windows(&quota, "Claude Opus")[0]["used"], 0.0);
        assert!(windows(&json!({}), "").is_empty());
    }
}
