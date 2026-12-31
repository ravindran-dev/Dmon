//! Estimate bar button centres from Dmon's Waybar layout.
use crate::host;
use crate::motion::Extent;
use crate::util::{self, read_trim, run};
use crate::sway;
use gtk::pango;
use gtk::prelude::*;
use serde_json::Value;
use std::path::Path;
use std::time::Duration;

const IGNORE: [&str; 6] = ["lo", "veth", "docker", "br-", "virbr", "p2p-"];
const PROBE: Duration = Duration::from_millis(350);

fn text_width(text: &str) -> f64 {
    let window = gtk::OffscreenWindow::new();
    let label = gtk::Label::new(None);
    window.add(&label);
    let layout = pango::Layout::new(&label.pango_context());
    layout.set_font_description(Some(&pango::FontDescription::from_string("JetBrainsMono Nerd Font 13px")));
    layout.set_text(text);
    let width = layout.pixel_size().0;
    // SAFETY: a throwaway window nobody else holds.
    unsafe { window.destroy() };
    width as f64
}

pub fn active_output() -> Option<Value> {
    let outputs: Vec<Value> =
        sway::outputs().into_iter().filter(|o| o["active"] == true && o["rect"].is_object()).collect();
    if let Some(name) = host::arg_value("--output").or_else(|| std::env::var("WAYBAR_OUTPUT_NAME").ok()) {
        if let Some(o) = outputs.iter().find(|o| o["name"] == name.as_str()) {
            return Some(o.clone());
        }
    }
    outputs.iter().find(|o| o["focused"] == true).or(outputs.first()).cloned()
}

/// The monitor showing the focused sway output.
pub fn active_monitor(window: &gtk::Window) -> Option<gtk::gdk::Monitor> {
    use gtk::gdk::prelude::*;
    let display = gtk::prelude::WidgetExt::display(window);
    let rect = active_output().map(|o| o["rect"].clone());
    let at = |k: &str| rect.as_ref().and_then(|r| r[k].as_i64()).map(|v| v as i32);
    (0..display.n_monitors())
        .filter_map(|i| display.monitor(i))
        .find(|m| Some(m.geometry().x()) == at("x") && Some(m.geometry().y()) == at("y"))
        .or_else(|| display.monitor(0))
}

fn media_text() -> String {
    let cached = read_trim(util::runtime_dir().join("graphite-bar-media.txt"));
    if cached.is_empty() { "▁▁▁▁▁▁▁▁".into() } else { cached }
}

fn left_position(key: &str, extent: Option<Extent>) -> Option<f64> {
    let mut x = extent.map_or(10.0, |e| e.x) + 1.0;
    x += 18.0 + 20.0 + 2.0 + 4.0; // monogram, padding, margin and module gap
    x += 6.0;
    let mut names: Vec<String> =
        sway::workspaces().iter().filter_map(|w| w["name"].as_str().map(String::from)).collect();
    if names.is_empty() {
        names.push("1".into());
    }
    for name in names {
        x += text_width(&name).max(22.0) + 14.0 + 3.0;
    }
    x += 4.0;
    let media = text_width(&media_text()) + 24.0;
    let media_cx = x + media / 2.0;
    x += media + 6.0 + 4.0 + 6.0 + 1.0 + 3.0;
    match key {
        "media" => Some(media_cx),
        "ai-claude" => Some(x + 14.0),
        "ai-codex" => Some(x + 42.0),
        "ai-antigravity" => Some(x + 70.0),
        "ai-all" => Some(x + 42.0),
        "focus" => {
            x += 84.0 + 3.0 + 1.0 + 4.0;
            let bar = crate::focus::bar_combined(
                crate::focus::session().as_ref(),
                crate::focus::clock_status().as_ref(),
                crate::focus::now(),
            );
            let shown = bar["text"].as_str().unwrap_or("");
            if shown.is_empty() {
                return None;
            }
            let extra = if bar["class"].as_array().is_some_and(|c| c.iter().any(|v| v == "multi")) {
                24.0
            } else {
                42.0
            };
            Some(x + (text_width(shown) + extra) / 2.0)
        }
        "recorder" => {
            // after AI usage and, when active, the focus / clock chip
            x += 84.0 + 3.0 + 1.0 + 4.0;
            let bar = crate::focus::bar_combined(
                crate::focus::session().as_ref(),
                crate::focus::clock_status().as_ref(),
                crate::focus::now(),
            );
            let shown = bar["text"].as_str().unwrap_or("");
            if !shown.is_empty() {
                let extra = if bar["class"].as_array().is_some_and(|c| c.iter().any(|v| v == "multi")) {
                    24.0
                } else {
                    42.0
                };
                x += text_width(shown) + extra + 4.0;
            }
            let time = crate::record::running().map_or(0, |r| r.elapsed());
            Some(x + 6.0 + (text_width(&format!("● {}", crate::record::clock(time))) + 22.0) / 2.0)
        }
        _ => None,
    }
}

fn probe_pulseaudio() -> String {
    let (ok, mute) = run(&["pactl", "get-sink-mute", "@DEFAULT_SINK@"], PROBE);
    if ok && mute.to_lowercase().contains("yes") {
        return "mute".into();
    }
    let (ok2, volume) = run(&["pactl", "get-sink-volume", "@DEFAULT_SINK@"], PROBE);
    let percent = volume
        .split_whitespace()
        .find(|t| t.strip_suffix('%').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())));
    match percent {
        Some(p) if ok && ok2 => p.into(),
        _ => "50%".into(),
    }
}

fn probe_network() -> String {
    let mut iface = std::fs::read_to_string("/proc/net/route").ok().and_then(|routes| {
        routes.lines().skip(1).find_map(|line| {
            let p: Vec<&str> = line.split_whitespace().collect();
            (p.len() >= 8 && p[1] == "00000000" && u32::from_str_radix(p[3], 16).is_ok_and(|f| f & 1 != 0))
                .then(|| p[0].to_string())
        })
    });
    if iface.is_none() {
        let mut names: Vec<String> = std::fs::read_dir("/sys/class/net")
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        iface = names.into_iter().find(|n| {
            !IGNORE.iter().any(|p| n.starts_with(p)) && read_trim(format!("/sys/class/net/{n}/operstate")) == "up"
        });
    }
    let Some(iface) = iface else { return "offline".into() };
    if Path::new(&format!("/sys/class/net/{iface}/wireless")).is_dir() {
        let (ok, ssid) = run(&["iwgetid", &iface, "-r"], PROBE);
        return match ssid.trim() {
            s if ok && !s.is_empty() => s.into(),
            _ => "wifi".into(),
        };
    }
    "wired".into()
}

fn probe_hotspot() -> String {
    let on = Path::new("/run/graphite-hotspot/active").exists() || {
        let (ok, out) = run(&["nmcli", "-t", "-e", "no", "-f", "NAME", "connection", "show", "--active"], PROBE);
        ok && out.lines().any(|l| l == "Waybar-Hotspot")
    };
    if on { "on".into() } else { "off".into() }
}

fn probe_bluetooth() -> String {
    let (ok, show) = run(&["bluetoothctl", "show"], PROBE);
    if !ok {
        return "on".into();
    }
    if !show.contains("Powered: yes") {
        return "off".into();
    }
    let (_, devices) = run(&["bluetoothctl", "devices", "Connected"], PROBE);
    match devices.trim().lines().next().map(|l| l.splitn(3, ' ').collect::<Vec<_>>()) {
        Some(p) if p.len() == 3 => p[2].into(),
        _ => "on".into(),
    }
}

fn probe_memory() -> String {
    let info = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let field = |key: &str| {
        info.lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix(':')?.split_whitespace().next()?.parse::<f64>().ok())
    };
    match (field("MemTotal"), field("MemAvailable")) {
        (Some(total), Some(free)) if total > 0.0 => {
            format!("{}%", ((1.0 - free / total) * 100.0).round_ties_even())
        }
        _ => "40%".into(),
    }
}

/// "" when there is no NVIDIA GPU (the module is hidden).
fn probe_gpu() -> String {
    let nvidia = std::fs::read_dir("/sys/bus/pci/devices").into_iter().flatten().flatten().any(|d| {
        read_trim(d.path().join("vendor")) == "0x10de" && read_trim(d.path().join("class")).starts_with("0x03")
    });
    if !nvidia {
        return String::new();
    }
    let cached = read_trim(util::runtime_dir().join("graphite-bar-gpu.txt"));
    cached.split_once(' ').map_or("n/a", |(_, value)| value).into()
}

/// "" on computers without a battery.
fn probe_battery() -> String {
    let mut names: Vec<_> = std::fs::read_dir("/sys/class/power_supply")
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("BAT"))
        .map(|e| e.path())
        .collect();
    names.sort();
    let Some(battery) = names.first() else { return String::new() };
    let mut capacity = read_trim(battery.join("capacity"));
    if capacity.is_empty() {
        capacity = "80".into();
    }
    format!("{capacity}%")
}

/// Width of a bar module; hidden (empty) modules take no space.
fn module_width(text: &str, inset: f64) -> f64 {
    if text.is_empty() { 0.0 } else { text_width(text) + inset }
}

/// Width of a status module styled with an icon and text by waybar/style.css.
fn status_module_width(text: &str) -> f64 {
    module_width(text, 26.0 + 7.0 + 2.0)
}

/// The battery module: its number plus the icon the stylesheet draws beside it.
fn battery_width() -> f64 {
    module_width(&probe_battery(), 33.0)
}

fn right_position(width: i32, extent: Option<Extent>, key: &str) -> Option<f64> {
    let mut rx = extent.map_or(width as f64 - 10.0, |e| e.x + e.width) - 1.0;
    // Match the horizontal padding and margins in waybar/style.css.
    let (group_edge, group_gap) = (3.0, 4.0);
    let icon_only = 32.0;
    let power_width = 40.0;
    rx -= 4.0 + group_edge;
    if matches!(key, "tools" | "shield" | "focus") {
        // Tools, shield and focus popups belong to the shared session group.
        let session = icon_only + power_width + group_gap + 2.0 * group_edge;
        return Some(rx - session / 2.0);
    }
    if key == "power" {
        let session = icon_only + power_width + group_gap + 2.0 * group_edge;
        return Some(rx - session / 2.0);
    }
    rx -= power_width;
    rx -= icon_only + group_edge + group_gap;
    let system_widths = [status_module_width("15%"), status_module_width(&probe_memory()),
        status_module_width(&probe_gpu()), icon_only, battery_width()];
    let system = system_widths.iter().sum::<f64>() + 4.0 * group_gap + 2.0 * group_edge;
    if matches!(key, "cpu" | "memory" | "gpu" | "profile" | "battery") {
        if key == "battery" {
            return Some(rx - system / 2.0 + 16.0);
        }
        return Some(rx - system / 2.0);
    }
    rx -= system + group_gap + group_edge;
    if matches!(key, "bluetooth" | "hotspot" | "wifi" | "volume" | "netspeed") {
        let probes: [fn() -> String; 4] = [probe_pulseaudio, probe_network, probe_hotspot, probe_bluetooth];
        let handles: Vec<_> = probes.into_iter().map(std::thread::spawn).collect();
        let widths: Vec<_> = handles.into_iter().map(|handle| status_module_width(&handle.join().unwrap_or_default())).collect();
        let connectivity = widths.iter().sum::<f64>() + 3.0 * group_gap + 2.0 * group_edge;
        return Some(rx - connectivity / 2.0);
    }
    None
}

pub fn button_center_x(key: &str, width: i32, extent: Option<Extent>) -> Option<f64> {
    if key == "calendar" {
        let center = extent.map_or(width as f64 / 2.0, |e| e.x + e.width / 2.0);
        // the clock is the right half of the centre group, after the window title
        let mut title = None;
        if let Some(tree) = sway::tree() {
            sway::walk(&tree, |n, _| {
                if title.is_none() && n["focused"] == true && matches!(n["type"].as_str(), Some("con" | "floating_con")) {
                    title = Some(n["name"].as_str().unwrap_or("").to_string());
                }
            });
        }
        let title = util::clip(&title.unwrap_or_default(), 26);
        let label = text_width(format!("\u{F05AF} {title}").trim_end()) + 26.0;
        return Some(center + label / 2.0);
    }
    if matches!(key, "media" | "recorder") || key.starts_with("ai-") {
        return left_position(key, extent);
    }
    right_position(width, extent, key)
}
