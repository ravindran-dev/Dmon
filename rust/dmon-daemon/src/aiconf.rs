//! Paths and settings of the AI usage monitor, shared by its daemon and popup.
use crate::util;
use serde_json::{json, Value};
use std::path::PathBuf;

pub const PROVIDERS: [&str; 3] = ["claude", "codex", "antigravity"];

pub fn title(provider: &str) -> &'static str {
    match provider {
        "claude" => "Claude Code",
        "codex" => "Codex",
        _ => "Antigravity",
    }
}

pub fn runtime() -> PathBuf {
    util::runtime_dir().join("ai-usage")
}

pub fn state_file() -> PathBuf {
    runtime().join("state.json")
}

pub fn pid_file() -> PathBuf {
    runtime().join("daemon.pid")
}

pub fn config_file() -> PathBuf {
    util::config_home().join("ai-usage/config.json")
}

pub fn read_json(path: PathBuf) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn defaults() -> Value {
    json!({
        "show_claude": true,
        "show_codex": true,
        "show_antigravity": true,
        "warn_percent": 20,           // notify when this much or less is left
        "critical_percent": 5,
        "notifications": true,
        "stale_after_minutes": 180,
        "tick_seconds": 10,           // countdowns only: the files are watched
        "claude_live": true,          // ask Anthropic, with Claude Code's own login
        "antigravity_live": true,     // ask Cloud Code, with agy's own login
        "live_interval_seconds": 180, // while a session or the popup is active
        "idle_interval_seconds": 600,
    })
}

pub fn load() -> Value {
    let mut config = defaults();
    if let Some(Value::Object(own)) = read_json(config_file()) {
        config.as_object_mut().expect("an object").extend(own);
    }
    config
}

/// Write the known settings; anything else in `config` is left out.
pub fn save(config: &Value) -> std::io::Result<()> {
    let mut known = defaults();
    for (key, value) in known.as_object_mut().expect("an object") {
        if let Some(own) = config.get(key) {
            *value = own.clone();
        }
    }
    let path = config_file();
    std::fs::create_dir_all(path.parent().expect("has a parent"))?;
    let staged = path.with_extension("tmp");
    std::fs::write(&staged, format!("{known:#}\n"))?;
    std::fs::rename(staged, path)
}

pub fn is_on(config: &Value, key: &str) -> bool {
    config[key].as_bool().unwrap_or(true)
}

pub fn number(config: &Value, key: &str, default: f64) -> f64 {
    config[key].as_f64().unwrap_or(default)
}

/// The window with the least left, among those whose use is known.
pub fn tightest(windows: &Value) -> Option<(&Value, f64)> {
    let known = windows.as_array()?.iter().filter_map(|w| Some((w, w["remaining"].as_f64()?)));
    known.reduce(|best, w| if w.1 < best.1 { w } else { best })
}

/// A moment in local time: one format for today, another for any other day.
pub fn when(at: f64, today: &str, other: &str) -> String {
    let local = |t: f64| glib::DateTime::from_unix_local(t as i64).ok();
    let (Some(t), Some(now)) = (local(at), local(util::now())) else { return "unknown".into() };
    let format = if t.ymd() == now.ymd() { today } else { other };
    t.format(format).map(|s| s.to_string()).unwrap_or_default()
}

/// "weekly_all" -> "Weekly_All"
pub fn title_case(text: &str) -> String {
    let mut inside = false;
    text.chars()
        .map(|c| {
            let out = if inside { c.to_lowercase().to_string() } else { c.to_uppercase().to_string() };
            inside = c.is_alphabetic();
            out
        })
        .collect()
}
