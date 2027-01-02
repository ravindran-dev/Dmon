//! Follows the power profile: refresh rate, compositor effects and brightness.
//!
//! * power-saver: the display's lowest smooth refresh rate, no animations, blur or shadows, brightness capped at 45%
//! * balanced / performance: its highest refresh rate, effects on, brightness restored
//! * unplugging switches to power-saver, plugging in to balanced
//! * call mode: while a camera or screen share runs, effects pause and the
//!   display drops to its lowest smooth rate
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
/// Below this (in mHz) moving things visibly stutter.
const SMOOTH: u64 = 59_000;
const CALL_POLL: u32 = 4;
/// Slower poll in power-saver: effects are already off and the display runs slowly.
const CALL_POLL_SAVER: u32 = 15;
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
fn current_profile() -> String {
    Some(run(&["powerprofilesctl", "get"])).filter(|p| !p.is_empty()).unwrap_or_else(|| "balanced".into())
}

fn set_profile(profile: &str) {
    run(&["powerprofilesctl", "set", profile]);
}

/// The mode the built-in display should use, if it is not using it already:
/// its slowest smooth rate when `light`, else its fastest, at the size in use.
fn panel_mode(outputs: &[Value], light: bool) -> Option<String> {
    let built_in = |o: &&Value| o["name"].as_str().is_some_and(|n| ["eDP-", "LVDS-", "DSI-"].iter().any(|p| n.starts_with(p)));
    let panel = outputs.iter().find(built_in)?;
    let numbers = |mode: &Value| Some((mode["width"].as_u64()?, mode["height"].as_u64()?, mode["refresh"].as_u64()?));
    let modes: Vec<_> = panel["modes"].as_array()?.iter().filter_map(numbers).collect();
    let now = numbers(&panel["current_mode"]).filter(|m| m.0 > 0);
    let (width, height) = now.map(|m| (m.0, m.1)).or_else(|| modes.iter().map(|m| (m.0, m.1)).max_by_key(|m| m.0 * m.1))?;
    let rates = modes.iter().filter(|m| (m.0, m.1) == (width, height)).map(|m| m.2);
    let rate = if light { rates.filter(|r| *r >= SMOOTH).min() } else { rates.max() }?;
    (now.map(|m| m.2) != Some(rate))
        .then(|| format!("output {} mode {width}x{height}@{}.{:03}Hz", panel["name"].as_str().unwrap_or_default(), rate / 1000, rate % 1000))
}

/// The sway commands for a state. Safe to repeat: a sway reload resets them.
fn visual_commands(light: bool, moving: bool, outputs: &[Value]) -> Vec<String> {
    let mut commands: Vec<String> = panel_mode(outputs, light).into_iter().collect();
    if light {
        commands.push("blur disable; shadows disable; default_dim_inactive 0".into());
        commands.push("animation_duration_ms 0".into());
    } else {
        // the values of swayfx.conf
        commands.push("blur enable; shadows enable; default_dim_inactive 0.10".into());
        commands.push(if moving { "animation_duration_ms 220" } else { "animation_duration_ms 0" }.into());
    }
    commands
}

/// `dmon motion reduced` and `off` keep window animations off in every mode.
fn wants_motion(config: &str) -> bool {
    let config = config.parse::<toml::Table>().unwrap_or_default();
    let level = config.get("appearance").and_then(|a| a.get("motion")).and_then(toml::Value::as_str);
    level.is_none_or(|level| level == "full")
}

/// Present while power-saver keeps the desktop's animation setting off. It
/// outlives the session, like the setting itself.
fn paused_animations() -> PathBuf {
    let state = util::env_path("XDG_STATE_HOME").unwrap_or_else(|| util::home().join(".local/state"));
    state.join("dmon/animations-paused")
}

/// GTK apps, the bar and Firefox follow this setting.
fn pause_app_animations(saver: bool) {
    const KEY: [&str; 2] = ["org.gnome.desktop.interface", "enable-animations"];
    let marker = paused_animations();
    if saver {
        // only undo our own change: a setting that was already off stays off
        if run(&["gsettings", "get", KEY[0], KEY[1]]) == "true" {
            let _ = marker.parent().map(fs::create_dir_all);
            if fs::write(&marker, "").is_ok() {
                run(&["gsettings", "set", KEY[0], KEY[1], "false"]);
            }
        }
    } else if marker.exists() {
        run(&["gsettings", "set", KEY[0], KEY[1], "true"]);
        let _ = fs::remove_file(marker);
    }
}

fn visuals(saver: bool) {
    let _ = if saver { fs::write(saver_flag(), "") } else { fs::remove_file(saver_flag()) };
    let light = saver || call_flag().exists();
    pause_app_animations(saver);
    let config = fs::read_to_string(util::config_home().join("dmon/config.toml")).unwrap_or_default();
    for command in visual_commands(light, wants_motion(&config), &sway::outputs()) {
        sway::command(&command);
    }
}

fn brightness_levels() -> Option<(u64, u64)> {
    let level = |what| run(&["brightnessctl", what]).parse::<u64>().ok();
    Some((level("get")?, level("max").filter(|m| *m > 0)?))
}

fn cap_brightness() {
    let Some((now, max)) = brightness_levels() else { return };
    if now * 100 / max > 45 {
        run(&["brightnessctl", "-q", "set", "45%"]);
        // remember what we changed it from and to: a later manual change wins
        let capped = brightness_levels().map_or(now, |(level, _)| level);
        let _ = fs::write(saved_brightness(), format!("{now}\n{capped}"));
    }
}

fn restore_brightness() {
    let Ok(saved) = fs::read_to_string(saved_brightness()) else { return };
    let _ = fs::remove_file(saved_brightness());
    let mut numbers = saved.lines().filter_map(|l| l.trim().parse::<u64>().ok());
    let (Some(before), Some(capped)) = (numbers.next(), numbers.next()) else { return };
    // only undo our own cap: leave brightness alone if it was changed meanwhile
    if brightness_levels().is_some_and(|(now, _)| now == capped) {
        run(&["brightnessctl", "-q", "set", &before.to_string()]);
    }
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
        visuals(current_profile() == "power-saver");
        run(&[
            "notify-send", "-a", "Dmon", "-t", "3500", "-i", "camera-video-symbolic", "Call mode",
            "Effects paused and the display slowed down for a smoother call.",
        ]);
    }

    fn leave_call(&self) {
        let _ = fs::remove_file(call_flag());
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

/// Poll for a camera or screen share, less often while saving power.
fn watch_calls(view: Rc<Daemon>) {
    let secs = if saver_flag().exists() { CALL_POLL_SAVER } else { CALL_POLL };
    glib::timeout_add_seconds_local_once(secs, move || {
        if sway::session_gone() {
            std::process::exit(0);
        }
        let active = video_source_running(&run(&["pw-dump"])) || camera_open();
        match view.call_change(active, call_flag().exists()) {
            Some(true) => view.enter_call(),
            Some(false) => view.leave_call(),
            None => {}
        }
        watch_calls(view);
    });
}

fn proxy(name: &str, path: &str) -> Option<gio::DBusProxy> {
    gio::DBusProxy::for_bus_sync(gio::BusType::System, gio::DBusProxyFlags::NONE, None, name, path, name, gio::Cancellable::NONE)
        .map_err(|error| eprintln!("{name}: {error}"))
        .ok()
}

/// Asks again until the service answers. None: the session ended first.
fn patient_proxy(name: &str, path: &str) -> Option<gio::DBusProxy> {
    loop {
        if let Some(found) = proxy(name, path) {
            return Some(found);
        }
        std::thread::sleep(Duration::from_secs(5));
        if sway::session_gone() {
            return None;
        }
    }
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

    // at a slow start these answer late: without them unplugging would do
    // nothing until the next sign-in
    let Some(profiles) = patient_proxy("net.hadess.PowerProfiles", "/net/hadess/PowerProfiles") else { return 0 };
    let Some(power) = patient_proxy("org.freedesktop.UPower", "/org/freedesktop/UPower") else { return 0 };
    let daemon = Rc::new(Daemon::default());
    let on_battery = power.cached_property("OnBattery").and_then(|v| v.get()).unwrap_or(false);
    daemon.on_battery.set(on_battery);
    sync_plug_state(&daemon, on_battery, false);
    // Recover a temporary boost left by a previous version during an upgrade.
    let legacy_boost = flag("dmon-call-profile");
    let saved = util::read_trim(&legacy_boost);
    if fs::remove_file(legacy_boost).is_ok()
        && saved == "balanced"
        && current_profile() == "performance"
        && profiles.cached_property("ActiveProfileHolds").is_some_and(|holds| holds.n_children() == 0)
    {
        set_profile("balanced");
    }
    let profile = current_profile();
    daemon.apply(&profile);
    daemon.shown.replace(profile); // no card just for logging in

    // a crash or restart must not leave call mode stuck on
    if call_flag().exists() {
        daemon.leave_call();
    }
    if std::env::var("DMON_CALL_MODE").as_deref() != Ok("0") {
        watch_calls(daemon.clone());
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
        sync_plug_state(&view, on_battery, true);
        None
    });
    let view = daemon.clone();
    let power_resume = power.clone();
    if let Ok(bus) = gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE) {
        bus.signal_subscribe(
            Some("org.freedesktop.login1"),
            Some("org.freedesktop.login1.Manager"),
            Some("PrepareForSleep"),
            Some("/org/freedesktop/login1"),
            None,
            gio::DBusSignalFlags::NONE,
            move |_, _, _, _, _, parameters| {
                if parameters.get::<(bool,)>() == Some((false,)) {
                    let view = view.clone();
                    let power = power_resume.clone();
                    glib::timeout_add_seconds_local_once(1, move || {
                        if let Some(on_battery) = power.cached_property("OnBattery").and_then(|v| v.get::<bool>()) {
                            sync_plug_state(&view, on_battery, true);
                        }
                    });
                }
            },
        );
    }
    glib::MainLoop::new(None, false).run();
    0
}

fn sync_plug_state(daemon: &Rc<Daemon>, on_battery: bool, schedule: bool) {
    let changed = daemon.on_battery.replace(on_battery) != on_battery;
    let target = if on_battery {
        (changed || current_profile() != "power-saver").then_some("power-saver")
    } else {
        (changed || current_profile() == "power-saver").then_some("balanced")
    };
    if let Some(target) = target {
        set_profile(target);
        if schedule {
            daemon.schedule(target.to_string());
        }
    }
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
        let mode = |w: u64, h: u64, hz: u64| json!({"width": w, "height": h, "refresh": hz});
        let screen = |name: &str, now: Value, modes: &[Value]| [json!({"name": "HDMI-A-1", "current_mode": mode(800, 600, 60000),
            "modes": [mode(800, 600, 75000)]}), json!({"name": name, "current_mode": now, "modes": modes})];
        let modes = [mode(1920, 1080, 144003), mode(1920, 1080, 60001), mode(1920, 1080, 48000), mode(1280, 720, 60000)];
        let at = |hz| screen("eDP-1", mode(1920, 1080, hz), &modes);
        assert_eq!(panel_mode(&at(60001), true), None);
        assert_eq!(panel_mode(&at(144003), true).unwrap(), "output eDP-1 mode 1920x1080@60.001Hz");
        assert_eq!(panel_mode(&at(144003), false), None);
        assert_eq!(visual_commands(false, true, &at(60001))[0], "output eDP-1 mode 1920x1080@144.003Hz");
        // another laptop: other name, size and rates; and a display that is off
        let other = [mode(2880, 1800, 120000), mode(2880, 1800, 60000)];
        assert_eq!(panel_mode(&screen("eDP-2", mode(2880, 1800, 60000), &other), false).unwrap(), "output eDP-2 mode 2880x1800@120.000Hz");
        assert_eq!(panel_mode(&screen("eDP-1", Value::Null, &modes), false).unwrap(), "output eDP-1 mode 1920x1080@144.003Hz");
        // a desktop computer, or a screen with one rate: nothing to change
        assert_eq!(panel_mode(&screen("DP-1", mode(1920, 1080, 60001), &modes), false), None);
        assert_eq!(panel_mode(&screen("eDP-1", mode(1366, 768, 60000), &[mode(1366, 768, 60000)]), true), None);
    }

    #[test]
    fn windows_animate_only_outside_power_saver_and_when_wanted() {
        let last = |light, moving| visual_commands(light, moving, &[]).pop().unwrap();
        assert_eq!(last(false, true), "animation_duration_ms 220");
        assert_eq!(last(true, true), "animation_duration_ms 0");
        assert_eq!(last(false, false), "animation_duration_ms 0");
        assert!(wants_motion("") && wants_motion("[appearance]\nmotion = \"full\""));
        assert!(!wants_motion("[appearance]\nmotion = \"reduced\""));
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
