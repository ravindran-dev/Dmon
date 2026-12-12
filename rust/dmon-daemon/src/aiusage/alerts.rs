//! "Running low" notifications: one per provider, window, reset period and level.
use crate::{aiconf, util};
use serde_json::{json, Map, Value};
use std::process::{Command, Stdio};

/// The level to announce now, if any.
fn due(left: f64, fired: &[Value], warn: f64, critical: f64) -> Option<&'static str> {
    let has = |level: &str| fired.iter().any(|f| f == level);
    if left <= critical && !has("critical") {
        Some("critical")
    } else if left <= warn && !has("warning") && !has("critical") {
        Some("warning")
    } else {
        None
    }
}

/// To the minute: live and cached numbers give the same reset a moment apart.
fn period(provider: &str, window: &Value) -> String {
    let id = window["id"].as_str().unwrap_or("None");
    let reset = (window["resets_at"].as_f64().unwrap_or(0.0) / 60.0).round_ties_even();
    format!("{provider}:{id}:{reset}")
}

pub fn check(provider: &str, windows: &Value, config: &Value) {
    let dir = util::env_path("XDG_STATE_HOME").unwrap_or_else(|| util::home().join(".local/state")).join("ai-usage");
    let path = dir.join("notified.json");
    let mut sent: Map<String, Value> = aiconf::read_json(path.clone()).and_then(|v| v.as_object().cloned()).unwrap_or_default();
    let before = sent.clone();
    let mut current = Vec::new();
    for window in windows.as_array().into_iter().flatten() {
        let Some(left) = window["remaining"].as_f64() else { continue };
        let key = period(provider, window);
        let mut fired = sent.get(&key).and_then(|f| f.as_array().cloned()).unwrap_or_default();
        let limits = (aiconf::number(config, "warn_percent", 20.0), aiconf::number(config, "critical_percent", 5.0));
        if let Some(level) = due(left, &fired, limits.0, limits.1) {
            announce(provider, level, left, window["label"].as_str().unwrap_or("usage"));
            fired.push(json!(level));
        }
        if !fired.is_empty() {
            sent.insert(key.clone(), Value::Array(fired));
        }
        current.push(key);
    }
    // forget the periods that are over
    sent.retain(|key, _| !key.starts_with(&format!("{provider}:")) || current.contains(key));
    if sent != before {
        let _ = std::fs::create_dir_all(&dir);
        let _ = util::write_atomic(&path, Value::Object(sent).to_string().as_bytes());
    }
}

fn announce(provider: &str, level: &str, left: f64, label: &str) {
    let (urgency, time, icon) = match level {
        "critical" => ("critical", "15000", "dialog-error"),
        _ => ("normal", "10000", "dialog-warning"),
    };
    let _ = Command::new("notify-send")
        .args(["-a", "AI Usage", "-u", urgency, "-t", time, "-i", icon])
        // one card per provider: a newer alert replaces the old one
        .args(["-h", &format!("string:x-canonical-private-synchronous:ai-usage-{provider}")])
        .arg(format!("{} usage is running low", aiconf::title(provider)))
        .arg(format!("Only {left:.0}% of your {} limit remains.", label.to_lowercase()))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_level_fires_once_and_never_backwards() {
        assert_eq!(due(50.0, &[], 20.0, 5.0), None);
        assert_eq!(due(20.0, &[], 20.0, 5.0), Some("warning"));
        assert_eq!(due(12.0, &[json!("warning")], 20.0, 5.0), None);
        assert_eq!(due(4.0, &[json!("warning")], 20.0, 5.0), Some("critical"));
        assert_eq!(due(12.0, &[json!("critical")], 20.0, 5.0), None);
        assert_eq!(period("claude", &json!({"id": "session", "resets_at": 1797069600.4})), "claude:session:29951160");
    }
}
