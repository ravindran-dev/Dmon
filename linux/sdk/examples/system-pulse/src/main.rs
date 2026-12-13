//! System Pulse - a Dmon Panel (Waybar) widget.
//!
//! Prints one Waybar JSON object per run: {"text", "tooltip", "class"}.
//! Data comes from Dmon Core over IPC; without Core it still prints a line.

use dmon_sdk::{Value, ipc, json};

fn render(status: &Value) -> Value {
    if let Some(battery) = status["batteries"].get(0) {
        let capacity = battery["capacity"].as_i64().unwrap_or(0);
        let name = battery["name"].as_str().unwrap_or_default();
        let state = battery["status"].as_str().unwrap_or_default();
        return json!({"text": format!("{capacity}%"), "tooltip": format!("{name}: {state}"),
                      "class": if capacity <= 15 { "low" } else { "ok" }});
    }
    let load = status["load"].get(0).and_then(Value::as_f64).unwrap_or(0.0);
    let host = status["hostname"].as_str().unwrap_or_default();
    json!({"text": format!("load {load:.2}"), "tooltip": host, "class": "ok"})
}

fn main() {
    let status = ipc::Client::connect().and_then(|mut core| core.call("system.status", json!({})));
    let line = match status {
        Ok(status) => render(&status),
        Err(error) => json!({"text": "–", "tooltip": error.message, "class": "error"}),
    };
    println!("{line}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_low_battery_is_marked() {
        let status = json!({"batteries": [{"name": "BAT0", "capacity": 10, "status": "Discharging"}]});
        assert_eq!(render(&status)["class"], "low");
    }

    #[test]
    fn load_is_shown_without_a_battery() {
        assert_eq!(render(&json!({"load": [1.5]}))["text"], "load 1.50");
    }
}
