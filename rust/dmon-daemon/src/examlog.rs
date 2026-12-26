//! Log window/workspace events during exam mode.
use crate::sway;
use serde_json::Value;
use std::io::Write;
use std::process::Command;

fn now(format: &str) -> String {
    let out = Command::new("date").arg(format!("+{format}")).output();
    out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
}

/// Above this the log of earlier exams moves to `<name>.1`.
const LARGEST: u64 = 512 * 1024;

/// What to write for an event. A new title is not a focus change, and a
/// terminal with a spinner in its title sends several a second.
fn entry(e: &Value) -> Option<String> {
    let change = e["change"].as_str().unwrap_or("None");
    if change == "title" {
        return None;
    }
    let c = if e["container"].is_object() { &e["container"] } else { &e["current"] };
    let who = [&c["app_id"], &c["window_properties"]["class"], &c["name"]].iter().find_map(|v| v.as_str()).unwrap_or("None");
    let name: String = c["name"].as_str().unwrap_or("None").chars().take(60).collect();
    Some(format!("{change:<11} {who:<28} fullscreen={} {name:?}", c["fullscreen_mode"]))
}

pub fn main(args: &[String]) -> i32 {
    let Some(path) = args.first() else { return 2 };
    if std::fs::metadata(path).is_ok_and(|m| m.len() > LARGEST) {
        let _ = std::fs::rename(path, format!("{path}.1"));
    }
    let Ok(mut log) = std::fs::OpenOptions::new().create(true).append(true).open(path) else { return 1 };
    let Ok(mut events) = sway::Events::subscribe(r#"["window","workspace"]"#) else { return 1 };
    let _ = writeln!(log, "--- exam mode on {} ---", now("%F %T"));
    while let Ok(e) = events.next_event() {
        if let Some(entry) = entry(&e) {
            let _ = writeln!(log, "{} {entry}", now("%T"));
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn focus_changes_are_logged_and_titles_are_not() {
        let event = |change: &str| json!({"change": change, "container": {"app_id": "firefox", "name": "Exam", "fullscreen_mode": 1}});
        assert_eq!(entry(&event("title")), None);
        let line = entry(&event("focus")).unwrap();
        assert!(line.starts_with("focus ") && line.contains("firefox") && line.ends_with("fullscreen=1 \"Exam\""), "{line}");
        assert!(entry(&json!({"change": "reload"})).is_some());
    }
}
