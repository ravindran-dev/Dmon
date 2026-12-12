//! Waybar image entry for the Command Hub button.
use crate::util;
use serde_json::json;
use std::path::PathBuf;

fn quote(arg: &str) -> String {
    let safe = !arg.is_empty() && arg.bytes().all(|b| b.is_ascii_alphanumeric() || b"@%+=:,./-_".contains(&b));
    if safe { arg.to_string() } else { format!("'{}'", arg.replace('\'', "'\"'\"'")) }
}

fn popup_is_open(runtime: &std::path::Path) -> bool {
    let Ok(pid) = util::read_trim(runtime.join("hub-popup.pid")).parse::<u32>() else { return false };
    let Ok(cmdline) = std::fs::read(format!("/proc/{pid}/cmdline")) else { return false };
    let args: Vec<&[u8]> = cmdline.split(|&b| b == 0).collect();
    let named = |arg: Option<&&[u8]>, name: &[u8]| arg.is_some_and(|a| a.rsplit(|&b| b == b'/').next() == Some(name));
    pid > 1
        && (named(args.get(1), b"hub_popup.py")
            || named(args.first(), b"dmon-popups") && args.contains(&b"hub_popup".as_slice()))
}

pub fn main(args: &[String]) -> i32 {
    let output = args
        .iter()
        .position(|a| a == "--output")
        .and_then(|i| args.get(i + 1).cloned())
        .or_else(|| std::env::var("WAYBAR_OUTPUT_NAME").ok())
        .filter(|o| !o.is_empty());
    let config = util::config_home();
    let theme = config.join("dmon/theme");
    let data = std::env::var_os("DMON_DATA").map(PathBuf::from).unwrap_or_else(|| util::data_home().join("dmon"));
    let runtime = util::runtime_dir();
    let mut active = popup_is_open(&runtime);
    if let (true, Some(out)) = (active, &output) {
        if let Ok(shown) = std::fs::read_to_string(runtime.join("dmon-hub-output")) {
            active = shown.trim().is_empty() || shown.trim() == out;
        }
    }
    let mark = [
        theme.join(if active { "panel-mark-active.svg" } else { "panel-mark.svg" }),
        theme.join("panel-mark.svg"),
    ]
    .into_iter()
    .find(|p| p.is_file())
    .unwrap_or_else(|| data.join("assets/brand/svg/dmon-mark-small.svg"));

    let popup = config.join("sway/waybar/scripts/popup.sh").to_string_lossy().into_owned();
    let mut command = vec![popup, "hub".into()];
    if let Some(out) = output {
        command.extend(["--output".into(), out]);
    }
    let mut marker = String::from(if active { "home-active" } else { "home-idle" });
    let motion = std::fs::read_to_string(config.join("dmon/config.toml"))
        .ok()
        .and_then(|t| t.parse::<toml::Table>().ok());
    if let Some(m) = motion.as_ref().and_then(|t| t.get("appearance")?.get("motion")?.as_str()) {
        if m == "reduced" || m == "off" {
            marker.push_str("-reduced");
        }
    }
    util::emit(&json!([{
        "path": mark.to_string_lossy(),
        "marker": marker,
        "tooltip": if active { "Close Dmon Command Hub" } else { "Dmon Command Hub" },
        "on-click": command.iter().map(|c| quote(c)).collect::<Vec<_>>().join(" "),
    }]));
    0
}
