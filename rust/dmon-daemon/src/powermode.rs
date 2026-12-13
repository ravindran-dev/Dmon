//! Follows the power profile: refresh rate, compositor effects and brightness.
//!
//! * power-saver: 60 Hz, no blur or shadows, brightness capped at 45%
//! * balanced / performance: 144 Hz, effects on, brightness restored
//! * unplugging switches to power-saver, plugging in to balanced
//! * call mode: while a camera or screen share runs, effects pause and the
//!   display drops to 60 Hz; on AC the profile is raised to performance and put
//!   back afterwards, unless it was changed meanwhile
use crate::{sway, util};
use gio::prelude::*;
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;
use std::time::Duration;

const PROFILES: [&str; 3] = ["performance", "balanced", "power-saver"];
const CALL_POLL: u32 = 4;
/// Quiet polls before call mode ends (about 8 s).
const CALL_END_GRACE: u32 = 2;

fn run(args: &[&str]) -> String {
    util::run(args, Duration::from_secs(3)).1.trim().to_string()
}

fn flag(name: &str) -> PathBuf {
    util::runtime_dir().join(name)
}
/// Read by the bar scripts and daemons that slow down in power-saver.
fn saver_flag() -> PathBuf {
    flag("graphite-saver")
}
fn saved_brightness() -> PathBuf {
    flag("graphite-brightness-before-saver")
}
/// Present while call mode is on.
fn call_flag() -> PathBuf {
    flag("dmon-call-mode")
}
/// The profile to go back to after the call.
fn call_profile() -> PathBuf {
    flag("dmon-call-profile")
}

fn current_profile() -> String {
    Some(run(&["powerprofilesctl", "get"])).filter(|p| !p.is_empty()).unwrap_or_else(|| "balanced".into())
}

fn set_profile(profile: &str) {
    run(&["powerprofilesctl", "set", profile]);
}

/// Refresh rate of the built-in display in Hz; 0 when it is unknown or off.
fn panel_hz(outputs: &[Value]) -> f64 {
    let panel = outputs.iter().find(|o| o["name"] == "eDP-1");
    panel.and_then(|o| o["current_mode"]["refresh"].as_f64()).unwrap_or(0.0) / 1000.0
}

/// The sway commands for a state. Safe to repeat: a sway reload resets them.
fn visual_commands(light: bool, hz: f64) -> Vec<&'static str> {
    let mut commands = Vec::new();
    if light {
        if hz == 0.0 || hz > 70.0 {
            commands.push("output eDP-1 mode 1920x1080@60.001Hz");
        }
        commands.extend(["blur disable; shadows disable; default_dim_inactive 0", "animation_duration_ms 0"]);
    } else {
        if hz == 0.0 || hz < 100.0 {
            commands.push("output eDP-1 mode 1920x1080@144.003Hz");
        }
        // the values of swayfx.conf
        commands.extend(["blur enable; shadows enable; default_dim_inactive 0.10", "animation_duration_ms 220"]);
    }
    commands
}

fn visuals(saver: bool) {
    let _ = if saver { fs::write(saver_flag(), "") } else { fs::remove_file(saver_flag()) };
    let light = saver || call_flag().exists();
    for command in visual_commands(light, panel_hz(&sway::outputs())) {
        sway::command(command);
    }
}

fn cap_brightness() {
    let level = |what| run(&["brightnessctl", what]).parse::<u64>().ok();
    let (Some(now), Some(max)) = (level("get"), level("max").filter(|m| *m > 0)) else { return };
    if now * 100 / max > 45 {
        let _ = fs::write(saved_brightness(), now.to_string());
        run(&["brightnessctl", "-q", "set", "45%"]);
    }
}

fn restore_brightness() {
    let Ok(saved) = fs::read_to_string(saved_brightness()) else { return };
    if saved.trim().parse::<u64>().is_ok() {
        run(&["brightnessctl", "-q", "set", saved.trim()]);
    }
    let _ = fs::remove_file(saved_brightness());
}

/// True if PipeWire reports a running camera or screen-cast stream.
fn video_source_running(dump: &str) -> bool {
    let objects: Value = serde_json::from_str(dump).unwrap_or_default();
    objects.as_array().into_iter().flatten().any(|object| {
        let info = &object["info"];
        info["state"] == "running" && info["props"]["media.class"].as_str().is_some_and(|c| c.starts_with("Video/Source"))
    })
}

/// True if one of our processes has a camera device open.
fn camera_open() -> bool {
    let me = util::uid();
    fs::read_dir("/proc").into_iter().flatten().flatten().any(|entry| {
        entry.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit())
            && entry.metadata().is_ok_and(|m| m.uid() == me)
            && fs::read_dir(entry.path().join("fd")).into_iter().flatten().flatten().any(|fd| {
                fs::read_link(fd.path()).is_ok_and(|target| target.to_string_lossy().starts_with("/dev/video"))
            })
    })
}

#[derive(Default)]
struct Daemon {
    applied: RefCell<String>,
    shown: RefCell<String>,
    on_battery: Cell<bool>,
    pending: RefCell<Option<glib::SourceId>>,
    quiet: Cell<u32>,
}

impl Daemon {
    fn apply(&self, profile: &str) {
        if self.applied.replace(profile.to_string()) == profile {
            return;
        }
        let saver = profile == "power-saver";
        visuals(saver);
        if saver { cap_brightness() } else { restore_brightness() }
    }

    /// A card in the middle of the screen, only when the profile really changed.
    fn announce(&self, profile: &str) -> bool {
        PROFILES.contains(&profile) && self.shown.replace(profile.to_string()) != profile
    }

    /// A plug event changes the profile several times: apply only the last one.
    fn schedule(self: &Rc<Self>, profile: String) {
        let view = self.clone();
        let timer = glib::timeout_add_local_once(Duration::from_millis(150), move || {
            view.pending.take();
            view.apply(&profile);
        });
        if let Some(old) = self.pending.replace(Some(timer)) {
            old.remove();
        }
    }

    fn enter_call(&self) {
        let _ = fs::write(call_flag(), "");
        let profile = current_profile();
        if !self.on_battery.get() && profile == "balanced" {
            let _ = fs::write(call_profile(), &profile);
            set_profile("performance");
        }
        visuals(profile == "power-saver");
        run(&[
            "notify-send", "-a", "Dmon", "-t", "3500", "-i", "camera-video-symbolic", "Call mode",
            "Effects paused and display at 60 Hz for a smoother call.",
        ]);
    }

    fn leave_call(&self) {
        let _ = fs::remove_file(call_flag());
        if let Ok(saved) = fs::read_to_string(call_profile()) {
            let _ = fs::remove_file(call_profile());
            // not if it was changed meanwhile
            if current_profile() == "performance" {
                set_profile(if saved.trim().is_empty() { "balanced" } else { saved.trim() });
            }
        }
        visuals(current_profile() == "power-saver");
    }

    /// Returns what a poll result means: enter (true), leave (false) or nothing.
    fn call_change(&self, active: bool, in_call: bool) -> Option<bool> {
        if active {
            self.quiet.set(0);
            return (!in_call).then_some(true);
        }
        if !in_call {
            return None;
        }
        self.quiet.set(self.quiet.get() + 1);
        (self.quiet.get() >= CALL_END_GRACE).then(|| {
            self.quiet.set(0);
            false
        })
    }
}

fn proxy(name: &str, path: &str) -> Option<gio::DBusProxy> {
    gio::DBusProxy::for_bus_sync(gio::BusType::System, gio::DBusProxyFlags::NONE, None, name, path, name, gio::Cancellable::NONE)
        .map_err(|error| eprintln!("{name}: {error}"))
        .ok()
}

/// The bar button's line for a profile; `class` is the profile itself.
fn bar_line(profile: &str) -> String {
    let glyph = match profile {
        "performance" => "\u{F04C5}",
        "power-saver" => "\u{F032A}",
        _ => "\u{F0F85}",
    };
    let tooltip = format!("Power profile: {profile}\nClick to choose");
    serde_json::json!({"text": glyph, "tooltip": tooltip, "class": profile}).to_string()
}

/// `power-status`: print the bar button now and on every profile change.
pub fn status() -> i32 {
    fn show(profile: &str) {
        use std::io::Write;
        let mut out = std::io::stdout();
        // the bar went away
        if writeln!(out, "{}", bar_line(profile)).and_then(|()| out.flush()).is_err() {
            std::process::exit(0);
        }
    }
    let Some(profiles) = proxy("net.hadess.PowerProfiles", "/net/hadess/PowerProfiles") else { return 1 };
    let current: Option<String> = profiles.cached_property("ActiveProfile").and_then(|v| v.get());
    // nothing to choose from: print nothing and the module stays hidden
    let Some(current) = current else { return 1 };
    show(&current);
    profiles.connect_local("g-properties-changed", false, move |values| {
        let changed = glib::VariantDict::new(values.get(1)?.get::<glib::Variant>().ok().as_ref());
        show(&changed.lookup::<String>("ActiveProfile").ok().flatten()?);
        None
    });
    glib::MainLoop::new(None, false).run();
    0
}

pub fn main(args: &[String]) -> i32 {
    if let Some(profile) = args.first().filter(|a| PROFILES.contains(&a.as_str())) {
        set_profile(profile);
        Daemon::default().apply(profile);
        return 0;
    }
    if args.iter().any(|a| a == "--reapply") {
        // after a sway reload; brightness is left alone
        visuals(current_profile() == "power-saver");
        return 0;
    }
    let Some(lock) = util::single_instance(&flag("graphite-power-mode.lock")) else { return 0 };
    let _ = lock.set_len(0);
    let _ = std::os::unix::fs::FileExt::write_all_at(&lock, std::process::id().to_string().as_bytes(), 0);

    let profiles = proxy("net.hadess.PowerProfiles", "/net/hadess/PowerProfiles");
    let power = proxy("org.freedesktop.UPower", "/org/freedesktop/UPower");
    let (Some(profiles), Some(power)) = (profiles, power) else { return 1 };
    let daemon = Rc::new(Daemon::default());
    daemon.on_battery.set(power.cached_property("OnBattery").and_then(|v| v.get()).unwrap_or(false));
    if daemon.on_battery.get() && current_profile() != "power-saver" {
        set_profile("power-saver");
    }
    let profile = current_profile();
    daemon.apply(&profile);
    daemon.shown.replace(profile); // no card just for logging in

    // a crash or restart must not leave call mode stuck on
    if call_flag().exists() {
        daemon.leave_call();
    }
    if std::env::var("DMON_CALL_MODE").as_deref() != Ok("0") {
        let view = daemon.clone();
        glib::timeout_add_seconds_local(CALL_POLL, move || {
            if sway::session_gone() {
                std::process::exit(0);
            }
            let active = video_source_running(&run(&["pw-dump"])) || camera_open();
            match view.call_change(active, call_flag().exists()) {
                Some(true) => view.enter_call(),
                Some(false) => view.leave_call(),
                None => {}
            }
            glib::ControlFlow::Continue
        });
    }

    let view = daemon.clone();
    profiles.connect_local("g-properties-changed", false, move |values| {
        let changed = glib::VariantDict::new(values.get(1)?.get::<glib::Variant>().ok().as_ref());
        let profile = changed.lookup::<String>("ActiveProfile").ok().flatten()?;
        if view.announce(&profile) {
            util::spawn_detached(Command::new(util::popups_program()).args(["power-osd", &profile]));
        }
        view.schedule(profile);
        None
    });
    let view = daemon.clone();
    power.connect_local("g-properties-changed", false, move |values| {
        let changed = glib::VariantDict::new(values.get(1)?.get::<glib::Variant>().ok().as_ref());
        let on_battery = changed.lookup::<bool>("OnBattery").ok().flatten()?;
        if view.on_battery.replace(on_battery) != on_battery {
            let target = if on_battery { "power-saver" } else { "balanced" };
            set_profile(target);
            view.schedule(target.to_string());
        }
        None
    });
    glib::MainLoop::new(None, false).run();
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_bar_button_names_its_profile() {
        let line: serde_json::Value = serde_json::from_str(&bar_line("power-saver")).unwrap();
        assert_eq!(line["class"], "power-saver");
        assert_eq!(line["tooltip"], "Power profile: power-saver\nClick to choose");
    }

    #[test]
    fn card_only_when_the_profile_changes() {
        let daemon = Daemon::default();
        let seen: Vec<_> = ["balanced", "balanced", "power-saver", "power-saver", "nonsense", "performance"]
            .into_iter()
            .filter(|p| daemon.announce(p))
            .collect();
        assert_eq!(seen, ["balanced", "power-saver", "performance"]);
    }

    #[test]
    fn mode_is_set_only_when_it_differs() {
        assert_eq!(visual_commands(true, 60.0).len(), 2);
        assert_eq!(visual_commands(true, 144.0)[0], "output eDP-1 mode 1920x1080@60.001Hz");
        assert_eq!(visual_commands(false, 144.0).len(), 2);
        assert_eq!(visual_commands(false, 0.0)[0], "output eDP-1 mode 1920x1080@144.003Hz");
        assert_eq!(panel_hz(&[json!({"name": "eDP-1", "current_mode": {"refresh": 144003}})]), 144.003);
        assert_eq!(panel_hz(&[json!({"name": "DP-1"})]), 0.0);
    }

    #[test]
    fn call_mode_waits_before_it_ends() {
        let daemon = Daemon::default();
        assert_eq!(daemon.call_change(true, false), Some(true));
        assert_eq!(daemon.call_change(true, true), None);
        assert_eq!(daemon.call_change(false, true), None);
        assert_eq!(daemon.call_change(true, true), None);
        assert_eq!(daemon.call_change(false, true), None);
        assert_eq!(daemon.call_change(false, true), Some(false));
        assert_eq!(daemon.call_change(false, false), None);
        let stream = |state| json!([{"info": {"state": state, "props": {"media.class": "Video/Source"}}}]).to_string();
        assert!(video_source_running(&stream("running")));
        assert!(!video_source_running(&stream("suspended")));
        assert!(!video_source_running("nonsense"));
    }
}
