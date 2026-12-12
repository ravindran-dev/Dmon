//! What Waybar shows: the combined module, or one logo button per provider.
use crate::{aiconf, util};
use serde_json::{json, Value};

const HINT: &str = "\n\nClick: details  ·  Right-click: refresh";

fn style(provider: &str) -> (&'static str, &'static str) {
    match provider {
        "claude" => ("Claude", "#d98a5f"),
        "codex" => ("Codex", "#6b9be8"),
        _ => ("Antigravity", "#a855f7"),
    }
}

fn reset(at: Option<f64>) -> String {
    let Some(at) = at.filter(|t| *t != 0.0) else { return "reset time unknown".into() };
    let left = at - util::now();
    if left <= 0.0 {
        return "reset".into();
    }
    let (hours, minutes) = (left as i64 / 3600, left as i64 % 3600 / 60);
    if hours >= 24 { format!("resets in {}d {}h", hours / 24, hours % 24) } else { format!("resets in {hours}h {minutes:02}m") }
}

struct Summary {
    available: bool,
    left: Option<f64>,
    stale: bool,
    severity: Option<&'static str>,
    tip: String,
}

fn summary(state: &Value, provider: &str) -> Summary {
    let config = &state["config"];
    let p = &state["providers"][provider];
    let limit = aiconf::number(config, "stale_after_minutes", 180.0);
    let fetched = p["fetched_at"].as_f64().filter(|t| *t != 0.0);
    let stale = fetched.is_some_and(|t| util::now() - t > limit * 60.0);
    let left = aiconf::tightest(&p["windows"]).map(|w| w.1);
    let severity = match left {
        Some(left) if left <= aiconf::number(config, "critical_percent", 5.0) => Some("critical"),
        Some(left) if left <= aiconf::number(config, "warn_percent", 20.0) => Some("warning"),
        _ => None,
    };
    let mut tip = p["title"].as_str().unwrap_or(style(provider).0).to_string();
    if let Some(at) = fetched {
        let source = if p["source"] == "live" { "live" } else { "as of" };
        tip += &format!("  ·  {source} {}", aiconf::when(at, "%H:%M", "%b %d %H:%M"));
    }
    let windows = p["windows"].as_array().filter(|w| !w.is_empty());
    for w in windows.into_iter().flatten() {
        let left = match w["remaining"].as_f64() {
            _ if w["expired"] == true => "unknown (window reset since last data)".into(),
            None => "—".into(),
            Some(left) => format!("{left:.0}% left"),
        };
        tip += &format!("\n  {}: {left} · {}", w["label"].as_str().unwrap_or(""), reset(w["resets_at"].as_f64()));
    }
    if windows.is_none() {
        tip += &format!("\n  {}", p["live_error"].as_str().unwrap_or("No usage quota data yet"));
    }
    if stale {
        tip += &format!("\n  * data is older than {limit:.0} min");
    }
    Summary { available: p["available"] == true, left, stale, severity, tip }
}

pub fn provider(state: Option<&Value>, provider: &str) -> Value {
    let Some(state) = state else {
        let tip = format!("{}\nAI usage monitor is not running{HINT}", style(provider).0);
        return json!({"text": " ", "class": ["offline"], "tooltip": tip});
    };
    if !aiconf::is_on(&state["config"], &format!("show_{provider}")) {
        return json!({"text": "", "class": ["hidden"], "tooltip": ""});
    }
    let s = summary(state, provider);
    let class = if s.available { s.severity.unwrap_or("ok") } else { "empty" };
    json!({"text": " ", "class": [class], "tooltip": util::html_escape(&s.tip) + HINT})
}

pub fn combined(state: Option<&Value>) -> Value {
    let idle = "<span color='#7d7d83'>●</span> AI —";
    let Some(state) = state else {
        return json!({"text": idle, "class": "offline", "tooltip": "AI usage monitor is not running"});
    };
    let (mut parts, mut tips, mut classes) = (vec![], vec![], std::collections::BTreeSet::new());
    for provider in aiconf::PROVIDERS {
        let s = summary(state, provider);
        if !s.available || !aiconf::is_on(&state["config"], &format!("show_{provider}")) {
            continue;
        }
        let (name, color) = style(provider);
        let left = s.left.map_or("—".into(), |l| format!("{l:.0}%"));
        let mark = if s.stale { "<span size='small' rise='3000'>*</span>" } else { "" };
        parts.push(format!("<span color='{color}'>●</span> {name} {left}{mark}"));
        tips.push(s.tip);
        classes.extend(s.severity);
    }
    if parts.is_empty() {
        let tip = "No Claude Code / Codex / Antigravity usage data available";
        return json!({"text": idle, "class": "empty", "tooltip": tip});
    }
    if classes.is_empty() {
        classes.insert("ok");
    }
    json!({"text": parts.join("  "), "class": classes, "tooltip": util::html_escape(&tips.join("\n\n")) + HINT})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_of_a_button() {
        assert_eq!(provider(None, "claude")["class"], json!(["offline"]));
        let mut state = json!({"config": {}, "providers": {"claude": {"available": true, "title": "Claude Code",
            "windows": [{"label": "5-hour", "remaining": 12.0, "resets_at": util::now() + 7260.5},
                        {"label": "Weekly", "remaining": 80.0}]}}});
        let button = provider(Some(&state), "claude");
        assert_eq!(button["class"], json!(["warning"]));
        assert!(button["tooltip"].as_str().unwrap().contains("5-hour: 12% left · resets in 2h 01m\n  Weekly: 80% left"));
        assert_eq!(provider(Some(&state), "codex")["class"], json!(["empty"]));
        assert!(combined(Some(&state))["text"].as_str().unwrap().ends_with("Claude 12%"));
        state["config"]["show_claude"] = json!(false);
        assert_eq!(provider(Some(&state), "claude")["class"], json!(["hidden"]));
        assert_eq!(combined(Some(&state))["class"], "empty");
    }
}
