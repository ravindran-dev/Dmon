//! The power daemon: settings that follow the power-profiles-daemon profile.
//!
//! CPU and writeback settings follow the active profile. NVIDIA runtime sleep
//! is independent of the profile unless the user explicitly keeps the GPU awake.
//!
//! The profile is the only input, so the plug state never fights a manual
//! choice. It takes no input from user processes.
use crate::{COOLER, Machine, driver, is_nvidia, read, write};
use gio::prelude::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// path, value when active, and whether it applies in `balanced` as well as `power-saver`.
const SETTINGS: [(&str, &str, bool); 4] = [
    ("sys/devices/system/cpu/intel_pstate/no_turbo", "1", false),
    ("sys/module/pcie_aspm/parameters/policy", "powersupersave", false),
    ("proc/sys/kernel/nmi_watchdog", "0", true),
    ("proc/sys/vm/dirty_writeback_centisecs", "1500", false),
];

/// Extract the active value when sysfs lists choices like `[default] performance ...`.
fn active_choice(raw: &str) -> &str {
    raw.split_whitespace()
        .find_map(|tok| tok.strip_prefix('[').and_then(|s| s.strip_suffix(']')))
        .unwrap_or_else(|| raw.trim())
}

/// Where the value from before power saving is kept. /run: a restart resets both.
fn saved_setting(machine: &Machine, path: &str) -> PathBuf {
    machine.path("run/graphite-powerd").join(path.rsplit('/').next().unwrap_or(path))
}

fn follow(path: &Path, saved: &Path, active: bool, saving: &str) {
    if active && !saved.exists() {
        let Ok(before) = read(path) else { return }; // this computer does not have it
        let kept = fs::create_dir_all(saved.parent().unwrap_or(saved))
            .and_then(|()| fs::write(saved, active_choice(&before)));
        if let Err(error) = kept {
            println!("{}: {error}", saved.display());
            return;
        }
        set(path, saving);
    } else if active {
        set(path, saving);
    } else if let Ok(before) = read(saved) {
        set(path, active_choice(&before));
        let _ = fs::remove_file(saved);
    }
}

/// What an administrator may set in the service's environment.
#[derive(Clone, Copy, Default)]
struct Choices {
    audio_sleeps_balanced: bool,
    audio_always_sleeps: bool,
}

fn set(path: &Path, value: &str) {
    if let Err(error) = write(path, value) {
        println!("{}: {error}", path.display());
    }
}

/// CoolerControl keeps /dev/nvidia* open, so the GPU can never suspend. While
/// it is stopped the firmware controls the fans. Only what was stopped here
/// is started again.
fn cooler(machine: &Machine, saver: bool) {
    let mark = machine.powerd_cooler_marker();
    if saver {
        if machine.systemctl(&["is-active", "--quiet", COOLER], 10) {
            let marked = fs::create_dir_all(mark.parent().unwrap_or(&mark)).and_then(|()| fs::write(&mark, ""));
            if let Err(error) = marked {
                // without the mark nothing would start it again
                println!("{}: {error}", mark.display());
                return;
            }
            machine.systemctl(&["--no-block", "stop", COOLER], 10);
            println!("stopping {COOLER}");
        }
    } else if mark.exists() {
        machine.systemctl(&["--no-block", "start", COOLER], 10);
        let _ = fs::remove_file(&mark);
        println!("starting {COOLER}");
    }
}

fn nvidia(machine: &Machine, class: &str) -> Vec<PathBuf> {
    machine.devices().into_iter().filter(|d| is_nvidia(d, class).unwrap_or(false)).collect()
}

fn apply(machine: &Machine, profile: &str, choices: Choices) {
    let saver = profile == "power-saver";
    let balanced = profile == "balanced";
    for (path, saving, in_balanced) in SETTINGS {
        follow(&machine.path(path), &saved_setting(machine, path), saver || (balanced && in_balanced), saving);
    }
    let _lock = match machine.gpu_control_lock() {
        Ok(lock) => lock,
        Err(error) => {
            println!("could not lock GPU controls: {error}");
            return;
        }
    };
    let automatic: Vec<_> = nvidia(machine, "0x03").into_iter().filter(|gpu| {
        let address = gpu.file_name().unwrap_or_default().to_string_lossy();
        driver(gpu) == "nvidia" && !machine.marker("awake", &address).is_file()
    }).collect();
    let audio_sleep = saver
        || choices.audio_always_sleeps
        || !automatic.is_empty()
        || (profile == "balanced" && choices.audio_sleeps_balanced);
    let mut audio_changed = false;
    for (key, target) in [("power_save", if audio_sleep { "1" } else { "0" }),
                          ("power_save_controller", if audio_sleep { "Y" } else { "N" })] {
        let path = machine.audio_parameter(key);
        if read(&path).is_ok_and(|value| value != target) {
            set(&path, target);
            audio_changed = true;
        }
    }
    cooler(machine, saver || !automatic.is_empty());
    for audio in nvidia(machine, "0x0403") {
        let name = audio.file_name().unwrap_or_default().to_string_lossy();
        let gpu = format!("{}.0", name.split_once('.').map_or(name.as_ref(), |(slot, _)| slot));
        if machine.marker("awake", &gpu).is_file() {
            continue;
        }
        let is_auto = read(&audio.join("power/control")).is_ok_and(|value| value == "auto");
        if (audio_changed || !is_auto) && let Err(error) = machine.wake_and_release(&audio) {
            println!("{}: {error}", audio.display());
        }
    }
    for gpu in automatic {
        let control = gpu.join("power/control");
        if read(&control).is_ok_and(|p| p != "auto") {
            set(&control, "auto");
        }
    }
    println!("applied {profile} settings (HDA idle sleep: {})", if audio_sleep { "on" } else { "off" });
}

pub fn main() -> i32 {
    let on = |name: &str| std::env::var(name).is_ok_and(|v| v == "1");
    let choices = Choices { audio_sleeps_balanced: on("DMON_GPU_IDLE_BALANCED"), audio_always_sleeps: on("DMON_GPU_IDLE_AUDIO") };
    let connect = || {
        let bus = gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE)?;
        let (name, path) = ("net.hadess.PowerProfiles", "/net/hadess/PowerProfiles");
        let proxy = gio::DBusProxy::new_sync(&bus, gio::DBusProxyFlags::NONE, None, Some(name), path, name, gio::Cancellable::NONE)?;
        Ok::<_, glib::Error>((bus, proxy))
    };
    let (bus, proxy) = match connect() {
        Ok(connected) => connected,
        Err(error) => {
            eprintln!("graphite-powerd: {error}");
            return 1;
        }
    };
    let profiles = proxy.clone();
    let update = Rc::new(move || {
        let profile = profiles.cached_property("ActiveProfile").and_then(|v| v.get::<String>());
        apply(&Machine::real(), profile.as_deref().unwrap_or("balanced"), choices);
    });
    let changed = update.clone();
    proxy.connect_local("g-properties-changed", false, move |values| {
        let properties = values.get(1).and_then(|v| v.get::<glib::Variant>().ok());
        if properties.is_some_and(|p| glib::VariantDict::new(Some(&p)).contains("ActiveProfile")) {
            changed();
        }
        None
    });
    let resumed = update.clone();
    bus.signal_subscribe(
        Some("org.freedesktop.login1"), Some("org.freedesktop.login1.Manager"), Some("PrepareForSleep"),
        Some("/org/freedesktop/login1"), None, gio::DBusSignalFlags::NONE,
        move |_, _, _, _, _, parameters| {
            if parameters.get::<(bool,)>() == Some((false,)) {
                let resumed = resumed.clone();
                glib::timeout_add_seconds_local_once(2, move || resumed());
            }
        },
    );
    update();
    glib::MainLoop::new(None, false).run();
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{AUDIO, GPU, machine, value};

    const TURBO: &str = "sys/devices/system/cpu/intel_pstate/no_turbo";
    const ASPM: &str = "sys/module/pcie_aspm/parameters/policy";
    const HDMI: &str = "sys/bus/pci/devices/0000:01:00.1/power/control";

    #[test]
    fn follows_the_profile() {
        let dir = tempfile::tempdir().unwrap();
        let m = machine(dir.path(), |_, _| Some(String::new()));
        let mark = m.path("run/graphite-powerd").join(COOLER);
        apply(&m, "power-saver", Choices::default());
        assert_eq!((value(&m, TURBO), value(&m, ASPM), value(&m, GPU), value(&m, AUDIO), value(&m, HDMI)),
                   ("1".into(), "powersupersave".into(), "auto".into(), "1".into(), "auto".into()));
        assert_eq!(value(&m, SETTINGS[3].0), "1500");
        assert!(mark.exists());
        apply(&m, "balanced", Choices::default());
        assert_eq!((value(&m, TURBO), value(&m, ASPM), value(&m, GPU), value(&m, AUDIO)),
                   ("0".into(), "default".into(), "auto".into(), "1".into()));
        assert_eq!(value(&m, SETTINGS[2].0), "0");
        assert!(mark.exists());
        apply(&m, "performance", Choices::default());
        assert_eq!((value(&m, GPU), value(&m, AUDIO)), ("auto".into(), "1".into()));
        assert_eq!(value(&m, SETTINGS[2].0), "1");

        fs::write(m.marker("awake", "0000:01:00.0"), "").unwrap();
        write(&m.path(GPU), "on").unwrap();
        apply(&m, "balanced", Choices { audio_sleeps_balanced: true, ..Choices::default() });
        assert_eq!(value(&m, GPU), "on");
        assert!(!mark.exists());
        assert_eq!(value(&m, AUDIO), "1");
        apply(&m, "performance", Choices { audio_sleeps_balanced: true, ..Choices::default() });
        assert_eq!(value(&m, AUDIO), "0");
        apply(&m, "performance", Choices { audio_always_sleeps: true, ..Choices::default() });
        assert_eq!(value(&m, AUDIO), "1");
    }

    #[test]
    fn leaving_power_saver_puts_back_this_computers_own_values() {
        let dir = tempfile::tempdir().unwrap();
        let m = machine(dir.path(), |_, _| None);
        let [turbo, aspm, watchdog, writeback] = SETTINGS.map(|s| s.0);
        write(&m.path(watchdog), "0").unwrap(); // switched off by the owner
        write(&m.path(writeback), "3000").unwrap();
        apply(&m, "balanced", Choices::default());
        assert_eq!(value(&m, writeback), "3000");
        apply(&m, "power-saver", Choices::default());
        apply(&m, "power-saver", Choices::default()); // after a resume
        assert_eq!((value(&m, turbo), value(&m, aspm), value(&m, writeback)),
                   ("1".into(), "powersupersave".into(), "1500".into()));
        apply(&m, "performance", Choices::default());
        assert_eq!((value(&m, turbo), value(&m, aspm), value(&m, watchdog), value(&m, writeback)),
                   ("0".into(), "default".into(), "0".into(), "3000".into()));
    }

    #[test]
    fn respects_a_requested_sleep_and_survives_missing_files() {
        let dir = tempfile::tempdir().unwrap();
        let m = machine(dir.path(), |_, _| None);
        fs::write(m.marker("hda", "0000:01:00.0"), "0\nN\n").unwrap();
        write(&m.path(GPU), "auto").unwrap();
        fs::remove_file(m.path(TURBO)).unwrap();
        apply(&m, "balanced", Choices::default());
        assert_eq!(value(&m, AUDIO), "1");
        assert!(!m.path(TURBO).exists());
    }
}
