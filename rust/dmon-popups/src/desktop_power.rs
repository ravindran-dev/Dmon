//! Update cadence for wallpaper widgets, driven by Sway and UPower events.
use crate::sway;
use gtk::{gio, glib};
use serde_json::Value;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DisplayState {
    #[default]
    Visible,
    Fullscreen,
    Off,
}

#[derive(Clone, Copy, Default)]
pub struct Power {
    pub on_battery: bool,
    pub display: DisplayState,
}

impl Power {
    /// Processor and memory: live while they can be seen, asleep behind a fullscreen window.
    pub fn usage_seconds(self) -> u32 {
        match (self.display, self.on_battery) {
            (DisplayState::Fullscreen | DisplayState::Off, _) => 60,
            (_, true) => 3,
            (_, false) => 2,
        }
    }
}

pub async fn battery_proxy() -> Option<gio::DBusProxy> {
    gio::DBusProxy::for_bus_future(
        gio::BusType::System,
        gio::DBusProxyFlags::GET_INVALIDATED_PROPERTIES,
        None,
        "org.freedesktop.UPower",
        "/org/freedesktop/UPower",
        "org.freedesktop.UPower",
    ).await.ok()
}

fn powered(output: &Value) -> bool {
    output["active"] == true && output["power"].as_bool().or(output["dpms"].as_bool()).unwrap_or(true)
}

fn display_state(outputs: &[Value], tree: impl FnOnce() -> Option<Value>) -> DisplayState {
    let lit: Vec<_> = outputs.iter().filter(|output| powered(output)).collect();
    if lit.is_empty() {
        return if outputs.is_empty() { DisplayState::Visible } else { DisplayState::Off };
    }
    let Some(tree) = tree() else { return DisplayState::Visible };
    let mut covered = std::collections::BTreeSet::new();
    let mut global_fullscreen = false;
    sway::walk(&tree, |node, _| {
        if node["type"] != "workspace" {
            return;
        }
        let Some(name) = node["name"].as_str() else { return };
        if !lit.iter().any(|output| output["current_workspace"] == name) {
            return;
        }
        sway::walk(node, |window, _| {
            // Sway reports fullscreen_mode 1 on workspace nodes even with no fullscreen window.
            if !matches!(window["type"].as_str(), Some("con" | "floating_con")) {
                return;
            }
            match window["fullscreen_mode"].as_u64() {
                Some(2) => global_fullscreen = true,
                Some(1) => { covered.insert(name); }
                _ => {}
            }
        });
    });
    if global_fullscreen || lit.iter().all(|output| {
        output["current_workspace"].as_str().is_some_and(|name| covered.contains(name))
    }) {
        DisplayState::Fullscreen
    } else {
        DisplayState::Visible
    }
}

fn snapshot() -> DisplayState {
    display_state(&sway::outputs(), sway::tree)
}

pub fn watch_displays(changed: impl Fn(DisplayState) + 'static) {
    glib::spawn_future_local(async move {
        let Ok((Some(mut events), initial)) = gio::spawn_blocking(|| {
            let events = sway::Events::subscribe(r#"["output","workspace","window"]"#).ok();
            (events, snapshot())
        }).await else { return };
        changed(initial);
        loop {
            let next = gio::spawn_blocking(move || {
                while let Ok(event) = events.next_event() {
                    let relevant = match event["change"].as_str() {
                        Some("unspecified" | "fullscreen_mode") => true,
                        Some("focus") => event["container"].is_null(),
                        Some("close") => true,
                        Some("move") => matches!(event["container"]["fullscreen_mode"].as_u64(), Some(1 | 2)),
                        _ => false,
                    };
                    if relevant {
                        return Some((events, snapshot()));
                    }
                }
                None
            }).await;
            let Ok(Some((returned, state))) = next else { return };
            events = returned;
            changed(state);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn usage_is_live_only_while_it_can_be_seen() {
        let every = |display, on_battery| Power { display, on_battery }.usage_seconds();
        assert!(every(DisplayState::Visible, false) <= 2 && every(DisplayState::Visible, true) <= 3);
        assert_eq!(every(DisplayState::Fullscreen, false), 60);
    }

    #[test]
    fn only_fullscreen_workspaces_on_powered_displays_can_hide_widgets() {
        let mut outputs = [
            json!({"active": true, "power": true, "current_workspace": "1"}),
            json!({"active": true, "power": true, "current_workspace": "2"}),
        ];
        let tree = || Some(json!({"nodes": [
            {"type":"workspace","name":"1","fullscreen_mode":1,"nodes":[{"type":"con","fullscreen_mode":1}]},
            {"type":"workspace","name":"2","fullscreen_mode":1,"nodes":[{"type":"con","fullscreen_mode":0}]},
            {"type":"workspace","name":"3","fullscreen_mode":1,"nodes":[{"type":"con","fullscreen_mode":2}]}
        ]}));
        assert_eq!(display_state(&outputs, tree), DisplayState::Visible);
        outputs[1]["power"] = json!(false);
        assert_eq!(display_state(&outputs, tree), DisplayState::Fullscreen);
        outputs[0]["power"] = json!(false);
        assert_eq!(display_state(&outputs, || panic!("displays are off")), DisplayState::Off);
    }
}
