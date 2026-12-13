//! Theme Announcer - a Dmon background extension.
//!
//! Started by Dmon Core (`extensions.start`), which passes DMON_CORE_TOKEN so its
//! requests are limited to the permissions in dmon-extension.json.
//! Subscribes to workspace and theme events and reacts to them.

use dmon_sdk::{Value, ipc};

/// What to report for an event, if anything.
fn handle(event: &Value) -> Option<String> {
    (event["event"] == "theme.changed").then(|| {
        let name = event["data"]["name"].as_str().filter(|n| !n.is_empty()).unwrap_or("a new theme");
        format!("theme changed to {name}")
    })
}

fn run() -> Result<(), ipc::Error> {
    for event in ipc::Client::connect()?.subscribe(&["theme", "sway.workspace"])? {
        if let Some(line) = handle(&event?) {
            println!("{line}");
        }
    }
    Ok(())
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Theme Announcer: {}", error.message);
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dmon_sdk::json;

    #[test]
    fn theme_changes_are_announced() {
        let event = json!({"event": "theme.changed", "data": {"name": "Frost"}});
        assert_eq!(handle(&event).unwrap(), "theme changed to Frost");
        assert!(handle(&json!({"event": "sway.workspace"})).is_none());
    }

    /// `dmon sdk test` provides a private Dmon Core.
    #[test]
    fn core_is_reachable() {
        if !std::env::var_os("DMON_CORE_SOCKET").is_some_and(|s| std::path::Path::new(&s).exists()) {
            return;
        }
        let mut core = ipc::Client::connect().unwrap();
        let version = core.call("core.version", json!({})).unwrap();
        assert!(version["api"].as_str().is_some_and(|api| api.starts_with("1.")));
    }
}
