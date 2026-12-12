//! The power daemon: settings that follow the power-profiles-daemon profile.
//!
//! power-saver            -> the NVIDIA GPU may sleep, turbo off, audio codec sleep,
//!                           NMI watchdog off, lazier disk writeback, CoolerControl stopped
//! balanced / performance -> NVIDIA GPU awake, turbo on, CoolerControl back
//!
//! The profile is the only input, so the plug state never fights a manual
//! choice. It takes no input from user processes.
use crate::{COOLER, Machine, driver, is_nvidia, read, write};
use gio::prelude::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// path, value in power-saver, value otherwise
const SETTINGS: [(&str, &str, &str); 3] = [
    ("sys/devices/system/cpu/intel_pstate/no_turbo", "1", "0"),
    ("proc/sys/kernel/nmi_watchdog", "0", "1"),
    ("proc/sys/vm/dirty_writeback_centisecs", "1500", "500"),
];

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
    let mark = machine.path("run/graphite-powerd").join(COOLER);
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

/// Someone let a GPU sleep with the panel: its HDMI audio has to sleep as well.
fn sleep_requested(machine: &Machine) -> bool {
    nvidia(machine, "0x03").iter().any(|gpu| {
        let address = gpu.file_name().unwrap_or_default().to_string_lossy();
        read(&gpu.join("power/control")).is_ok_and(|p| p == "auto") && machine.marker("hda", &address).is_file()
    })
}

fn apply(machine: &Machine, profile: &str, choices: Choices) {
    let saver = profile == "power-saver";
    for (path, saving, normal) in SETTINGS {
        set(&machine.path(path), if saver { saving } else { normal });
    }
    let audio_sleep = saver
        || choices.audio_always_sleeps
        || sleep_requested(machine)
        || (profile == "balanced" && choices.audio_sleeps_balanced);
    set(&machine.audio_parameter("power_save"), if audio_sleep { "1" } else { "0" });
    set(&machine.audio_parameter("power_save_controller"), if audio_sleep { "Y" } else { "N" });
    cooler(machine, saver);
    for audio in nvidia(machine, "0x0403") {
        if let Err(error) = machine.wake_and_release(&audio) {
            println!("{}: {error}", audio.display());
        }
    }
    let policy = if saver { "auto" } else { "on" };
    for gpu in nvidia(machine, "0x03").iter().filter(|g| driver(g) == "nvidia") {
        let control = gpu.join("power/control");
        if read(&control).is_ok_and(|p| p != policy) {
            set(&control, policy);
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
    const HDMI: &str = "sys/bus/pci/devices/0000:01:00.1/power/control";

    #[test]
    fn follows_the_profile() {
        let dir = tempfile::tempdir().unwrap();
        let m = machine(dir.path(), |_, _| Some(String::new()));
        let mark = m.path("run/graphite-powerd").join(COOLER);
        apply(&m, "power-saver", Choices::default());
        assert_eq!((value(&m, TURBO), value(&m, GPU), value(&m, AUDIO), value(&m, HDMI)),
                   ("1".into(), "auto".into(), "1".into(), "auto".into()));
        assert_eq!(value(&m, SETTINGS[2].0), "1500");
        assert!(mark.exists());
        apply(&m, "balanced", Choices::default());
        assert_eq!((value(&m, TURBO), value(&m, GPU), value(&m, AUDIO)), ("0".into(), "on".into(), "0".into()));
        assert_eq!(value(&m, SETTINGS[1].0), "1");
        assert!(!mark.exists());
        apply(&m, "balanced", Choices { audio_sleeps_balanced: true, ..Choices::default() });
        assert_eq!(value(&m, AUDIO), "1");
        apply(&m, "performance", Choices { audio_sleeps_balanced: true, ..Choices::default() });
        assert_eq!(value(&m, AUDIO), "0");
        apply(&m, "performance", Choices { audio_always_sleeps: true, ..Choices::default() });
        assert_eq!(value(&m, AUDIO), "1");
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
