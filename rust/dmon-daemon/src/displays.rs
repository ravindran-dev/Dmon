//! Monitor profiles: every set of connected screens keeps its own arrangement.
//!
//! `displays watch` applies the saved arrangement when screens come and go, and
//! saves a new one once it has stayed the same for a moment. The Dmon Tools page
//! shares this file.
use crate::{sway, util};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;

const SETTLE: Duration = Duration::from_millis(700);
const KEEP_AFTER: Duration = Duration::from_secs(4);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Screen {
    /// Maker, model and serial number: the same on every socket.
    pub id: String,
    /// The socket it is on now.
    #[serde(skip)]
    pub name: String,
    #[serde(skip)]
    pub label: String,
    pub on: bool,
    pub width: i64,
    pub height: i64,
    /// In mHz. Left out for the built-in screen: the power profile sets it.
    pub refresh: Option<i64>,
    pub x: i64,
    pub y: i64,
    pub scale: f64,
    pub transform: String,
}

pub type Profiles = BTreeMap<String, Vec<Screen>>;

fn built_in(name: &str) -> bool {
    ["eDP-", "LVDS-", "DSI-"].iter().any(|p| name.starts_with(p))
}

impl Screen {
    pub fn built_in(&self) -> bool {
        built_in(&self.name)
    }

    /// Size on the desktop, after scale and turn.
    pub fn space(&self) -> (i64, i64) {
        let size = |n: i64| (n as f64 / self.scale).round() as i64;
        let (w, h) = (size(self.width), size(self.height));
        if self.transform.contains("90") || self.transform.contains("270") { (h, w) } else { (w, h) }
    }

    fn command(&self) -> String {
        // names come from the kernel, never from a file
        if !self.on {
            return format!("output \"{}\" disable", self.name);
        }
        let rate = self.refresh.map_or(String::new(), |r| format!("@{}.{:03}Hz", r / 1000, r % 1000));
        format!(
            "output \"{}\" enable mode {}x{}{rate} position {} {} scale {} transform {}",
            self.name, self.width, self.height, self.x, self.y, self.scale, self.transform
        )
    }

    /// Whatever a damaged file says, only values sway understands are used.
    fn sane(&self) -> bool {
        const TURNS: [&str; 8] = ["normal", "90", "180", "270", "flipped", "flipped-90", "flipped-180", "flipped-270"];
        !self.on
            || (self.width > 0 && self.height > 0 && (0.5..=4.0).contains(&self.scale) && TURNS.contains(&self.transform.as_str())
                && self.x.abs() < 100_000 && self.y.abs() < 100_000)
    }
}

/// The connected screens as sway has them now.
pub fn screens(outputs: &[Value]) -> Vec<Screen> {
    let mut all: Vec<Screen> = outputs
        .iter()
        .filter(|o| o["non_desktop"] != true)
        .filter_map(|o| {
            let name = o["name"].as_str()?.to_string();
            let part = |key: &str| o[key].as_str().filter(|v| !v.is_empty() && *v != "Unknown");
            let on = o["active"] == true;
            let modes = o["modes"].as_array().cloned().unwrap_or_default();
            // a screen that is off has no current mode: its first is the best
            let mode = if o["current_mode"].is_object() { Some(&o["current_mode"]) } else { modes.first() };
            let number = |key: &str| mode.and_then(|m| m[key].as_i64()).unwrap_or(0);
            let label = [part("make"), part("model")].into_iter().flatten().collect::<Vec<_>>().join(" ");
            Some(Screen {
                id: ["make", "model", "serial"].map(|k| o[k].as_str().unwrap_or("Unknown")).join("|"),
                label: if built_in(&name) { "Built-in screen".into() } else if label.is_empty() { name.clone() } else { label },
                on,
                width: number("width"),
                height: number("height"),
                refresh: (!built_in(&name)).then(|| number("refresh")).filter(|r| *r > 0),
                x: o["rect"]["x"].as_i64().unwrap_or(0),
                y: o["rect"]["y"].as_i64().unwrap_or(0),
                scale: o["scale"].as_f64().filter(|s| *s > 0.0).unwrap_or(1.0),
                transform: o["transform"].as_str().unwrap_or("normal").into(),
                name,
            })
        })
        .collect();
    all.sort_by(|a, b| (&a.id, &a.name).cmp(&(&b.id, &b.name)));
    // two of a kind without serial numbers are told apart by their socket
    let ids: Vec<String> = all.iter().map(|s| s.id.clone()).collect();
    for screen in &mut all {
        if ids.iter().filter(|id| **id == screen.id).count() > 1 {
            screen.id = format!("{}|{}", screen.id, screen.name);
        }
    }
    all
}

/// The name of a set of screens.
pub fn key(screens: &[Screen]) -> String {
    screens.iter().map(|s| s.id.as_str()).collect::<Vec<_>>().join(" + ")
}

fn file() -> PathBuf {
    util::config_home().join("dmon/displays.json")
}

pub fn profiles() -> Profiles {
    std::fs::read_to_string(file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn change(edit: impl FnOnce(&mut Profiles) -> bool) -> std::io::Result<()> {
    let _lock = util::lock_within(&util::runtime_dir().join("dmon-displays.lock"), Duration::from_secs(3));
    let mut all = profiles();
    if edit(&mut all) {
        util::write_atomic(&file(), serde_json::to_string_pretty(&all)?.as_bytes())?;
    }
    Ok(())
}

pub fn save(screens: &[Screen]) -> std::io::Result<()> {
    if !screens.iter().any(|s| s.on) {
        return Ok(()); // all dark is never what somebody wants back
    }
    change(|all| all.insert(key(screens), screens.to_vec()).as_deref() != Some(screens))
}

pub fn forget(key: &str) -> std::io::Result<()> {
    change(|all| all.remove(key).is_some())
}

/// The saved arrangement on the sockets of today, if it is complete and usable.
fn arrangement(now: &[Screen], saved: &[Screen]) -> Option<Vec<Screen>> {
    let wanted: Vec<Screen> = now
        .iter()
        .map(|screen| {
            let old = saved.iter().find(|s| s.id == screen.id && s.sane())?;
            Some(Screen { name: screen.name.clone(), label: screen.label.clone(), ..old.clone() })
        })
        .collect::<Option<_>>()?;
    wanted.iter().any(|s| s.on).then_some(wanted)
}

/// Screens that are switched on come first, so that one is always lit.
pub fn apply(screens: &[Screen]) -> std::io::Result<()> {
    let (on, off): (Vec<&Screen>, Vec<&Screen>) = screens.iter().partition(|s| s.on);
    if on.is_empty() {
        return Err(std::io::Error::other("one screen has to stay on"));
    }
    for screen in on.into_iter().chain(off) {
        sway::command_checked(&screen.command())?;
    }
    Ok(())
}

/// Screens side by side in the given order, their tops in line.
pub fn line_up(screens: &mut [Screen]) {
    let mut x = 0;
    for screen in screens.iter_mut().filter(|s| s.on) {
        (screen.x, screen.y) = (x, 0);
        x += screen.space().0;
    }
}

fn watch() -> i32 {
    let Some(_lock) = util::single_instance(&util::runtime_dir().join("dmon-displays-watch.lock")) else { return 0 };
    let Ok(mut events) = sway::Events::subscribe("[\"output\"]") else { return 1 };
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        while events.next_event().is_ok() && tx.send(()).is_ok() {}
    });
    let mut known = String::new();
    loop {
        let now = screens(&sway::outputs());
        let mut wait = None;
        if !now.is_empty() {
            let name = key(&now);
            if name != known {
                known = name.clone();
                if let Some(wanted) = profiles().get(&name).and_then(|saved| arrangement(&now, saved)).filter(|w| *w != now)
                    && let Err(error) = apply(&wanted)
                {
                    eprintln!("displays: {error}");
                }
            }
            wait = Some(KEEP_AFTER);
        }
        // changed again: start over. Quiet for a while: that is how it should be
        let event = match wait {
            Some(limit) => rx.recv_timeout(limit),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let event = match event {
            Err(RecvTimeoutError::Timeout) => {
                let still = screens(&sway::outputs());
                if key(&still) == known && !waiting_for_answer() {
                    let _ = save(&still);
                }
                rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
            }
            other => other,
        };
        if event.is_err() {
            return 0; // sway is gone
        }
        // a dock brings its screens one after another
        while rx.recv_timeout(SETTLE).is_ok() {}
    }
}

/// While the page asks "keep this?", a layout that may go back is not saved.
pub fn question_file() -> PathBuf {
    util::runtime_dir().join("dmon-displays-question")
}

fn waiting_for_answer() -> bool {
    std::fs::metadata(question_file()).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e < Duration::from_secs(30)))
}

#[allow(dead_code)] // the popups only use the functions above
pub fn main(args: &[String]) -> i32 {
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["watch"] => watch(),
        ["list"] => {
            profiles().keys().for_each(|k| println!("{k}"));
            0
        }
        ["forget", key] => i32::from(forget(key).is_err()),
        _ => {
            eprintln!("usage: dmon-daemon displays watch | list | forget NAME");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn output(name: &str, serial: &str, on: bool) -> Value {
        json!({"name": name, "make": "Dell", "model": "U27", "serial": serial, "active": on, "scale": 1.5, "transform": "90",
            "rect": {"x": 1920, "y": 0}, "current_mode": if on { json!({"width": 2560, "height": 1440, "refresh": 59951}) } else { Value::Null },
            "modes": [{"width": 2560, "height": 1440, "refresh": 59951}]})
    }

    #[test]
    fn a_monitor_is_known_again_on_another_socket() {
        let before = screens(&[output("DP-1", "A", true), output("eDP-1", "B", true)]);
        let now = screens(&[output("eDP-1", "B", true), output("HDMI-A-1", "A", true)]);
        assert_eq!(key(&before), key(&now));
        let wanted = arrangement(&now, &before).unwrap();
        assert!(wanted.iter().any(|s| s.name == "HDMI-A-1"));
        assert_eq!(wanted[0].command(), "output \"HDMI-A-1\" enable mode 2560x1440@59.951Hz position 1920 0 scale 1.5 transform 90");
        // the power profile decides about the built-in screen's rate
        assert!(!wanted[1].command().contains('@') && wanted[1].built_in());
        assert_eq!(wanted[0].space(), (960, 1707));
    }

    #[test]
    fn twins_are_told_apart_and_nothing_goes_dark() {
        let twins = screens(&[output("DP-1", "Unknown", true), output("DP-2", "Unknown", true)]);
        assert_ne!(twins[0].id, twins[1].id);
        let dark = screens(&[output("DP-1", "A", false)]);
        assert!(arrangement(&dark, &dark).is_none() && apply(&dark).is_err());
        let mut broken = screens(&[output("DP-1", "A", true)]);
        let now = broken.clone();
        broken[0].transform = "90; exec evil".into();
        assert!(arrangement(&now, &broken).is_none());
        assert!(arrangement(&now, &[]).is_none());
    }

    #[test]
    fn lines_screens_up_without_gaps() {
        let mut two = screens(&[output("DP-1", "A", true), output("DP-2", "B", true)]);
        line_up(&mut two);
        assert_eq!((two[0].x, two[1].x), (0, 960));
        let text = serde_json::to_string(&two).unwrap();
        let back: Vec<Screen> = serde_json::from_str(&text).unwrap();
        assert_eq!(back[1].x, 960);
    }
}
