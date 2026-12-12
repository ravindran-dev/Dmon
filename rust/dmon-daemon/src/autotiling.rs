//! "Dwindle" tiling: set the next split along the focused window's longer side.
use crate::{sway, util};
use serde_json::Value;
use std::time::Duration;

/// Which command (if any) the event calls for.
fn wanted(event: &Value, parent_layout: Option<&str>) -> Option<&'static str> {
    let con = &event["container"];
    if con["type"] == "floating_con" || con["fullscreen_mode"] == 1 {
        return None;
    }
    if matches!(parent_layout, Some("stacked" | "tabbed")) {
        return None;
    }
    let (w, h) = (con["rect"]["width"].as_i64().unwrap_or(0), con["rect"]["height"].as_i64().unwrap_or(0));
    if w == 0 || h == 0 {
        return None;
    }
    let want = if h > w { "splitv" } else { "splith" };
    (con["layout"] != want).then_some(want)
}

fn handle(event: &Value) {
    if !matches!(event["change"].as_str(), Some("focus" | "new" | "move" | "floating")) {
        return;
    }
    let id = event["container"]["id"].clone();
    let tree = sway::tree().unwrap_or(Value::Null);
    let mut layout = None;
    sway::walk(&tree, |node, parent| {
        if node["id"] == id {
            layout = parent.and_then(|p| p["layout"].as_str());
        }
    });
    if let Some(cmd) = wanted(event, layout) {
        sway::command(cmd);
    }
}

pub fn main() -> i32 {
    let sock = std::env::var("SWAYSOCK").unwrap_or_default();
    let name = std::path::Path::new(&sock).file_name().and_then(|n| n.to_str()).unwrap_or("default");
    let Some(_lock) = util::single_instance(&util::runtime_dir().join(format!("sway-autotiling-{name}.lock"))) else {
        return 0;
    };
    loop {
        if let Ok(mut events) = sway::Events::subscribe(r#"["window"]"#) {
            while let Ok(event) = events.next_event() {
                handle(&event);
            }
        }
        if sway::session_gone() {
            return 0;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn splits_along_the_longer_side_and_leaves_manual_layouts() {
        let ev = |w, h, layout: &str| json!({"container": {"type": "con", "layout": layout, "rect": {"width": w, "height": h}}});
        assert_eq!(wanted(&ev(100, 200, "none"), None), Some("splitv"));
        assert_eq!(wanted(&ev(200, 100, "none"), Some("splitv")), Some("splith"));
        assert_eq!(wanted(&ev(200, 100, "splith"), None), None);
        assert_eq!(wanted(&ev(100, 200, "none"), Some("tabbed")), None);
    }
}
