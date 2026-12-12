//! Log window/workspace events during exam mode.
use crate::sway;
use std::io::Write;
use std::process::Command;

fn now(format: &str) -> String {
    let out = Command::new("date").arg(format!("+{format}")).output();
    out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
}

pub fn main(args: &[String]) -> i32 {
    let Some(path) = args.first() else { return 2 };
    let Ok(mut log) = std::fs::OpenOptions::new().create(true).append(true).open(path) else { return 1 };
    let Ok(mut events) = sway::Events::subscribe(r#"["window","workspace"]"#) else { return 1 };
    let _ = writeln!(log, "--- exam mode on {} ---", now("%F %T"));
    while let Ok(e) = events.next_event() {
        let c = if e["container"].is_object() { &e["container"] } else { &e["current"] };
        let who = [&c["app_id"], &c["window_properties"]["class"], &c["name"]]
            .iter()
            .find_map(|v| v.as_str())
            .unwrap_or("None");
        let name: String = c["name"].as_str().unwrap_or("None").chars().take(60).collect();
        let _ = writeln!(
            log,
            "{} {:<11} {:<28} fullscreen={} {name:?}",
            now("%T"),
            e["change"].as_str().unwrap_or("None"),
            who,
            c["fullscreen_mode"],
        );
    }
    0
}
