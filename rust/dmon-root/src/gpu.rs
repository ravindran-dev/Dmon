//! NVIDIA runtime power, and the HDMI audio and fan control that block it.
use crate::{COOLER, Machine, driver, is_nvidia, read, write};
use std::fs;
use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

fn is_address(text: &str) -> bool {
    let shape = b"hhhh:hh:hh.f";
    text.len() == shape.len()
        && text.bytes().zip(shape).all(|(c, kind)| match kind {
            b'h' => matches!(c, b'0'..=b'9' | b'a'..=b'f'),
            b'f' => matches!(c, b'0'..=b'7'),
            other => c == *other,
        })
}

fn save(path: &Path, text: &str) -> Result<(), String> {
    let file = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path);
    file.and_then(|mut f| f.write_all(text.as_bytes())).map_err(|e| format!("{}: {e}", path.display()))
}

/// The HDMI audio function shares the GPU's power domain. With power_save=0 in
/// its driver both stay awake, so its idle power saving is on while the GPU
/// may sleep, and the earlier setting returns when the GPU is woken.
fn audio(machine: &Machine, audio: &Path, saved: &Path, sleep: bool) -> std::io::Result<()> {
    let (power_save, controller) = (machine.audio_parameter("power_save"), machine.audio_parameter("power_save_controller"));
    if sleep {
        if !saved.exists() {
            let state = format!("{}\n{}\n", read(&power_save)?, read(&controller)?);
            save(saved, &state).map_err(std::io::Error::other)?;
        }
        write(&power_save, "1")?;
        write(&controller, "Y")?;
        return machine.wake_and_release(audio);
    }
    if !saved.exists() {
        return Ok(());
    }
    let state = read(saved)?;
    if let Some((before @ ("0" | "1"), controller_before @ ("N" | "Y"))) = state.split_once('\n') {
        let saver = (machine.run)(&["/usr/bin/powerprofilesctl", "get"], 2).as_deref() == Some("power-saver");
        write(&power_save, if saver { "1" } else { before })?;
        write(&controller, if saver { "Y" } else { controller_before })?;
    }
    fs::remove_file(saved)?;
    write(&audio.join("power/control"), "on")
}

fn set_policy(machine: &Machine, address: &str, action: &str) -> Result<&'static str, String> {
    if !is_address(address) {
        return Err("Invalid PCI address.".into());
    }
    let shown = |e: std::io::Error| e.to_string();
    let device = machine.pci().join(address);
    if !is_nvidia(&device, "0x03").map_err(shown)? || driver(&device) != "nvidia" {
        return Err("The PCI device must be a display controller bound to the NVIDIA driver.".into());
    }
    let control = device.join("power/control");
    let current = read(&control).map_err(shown)?;
    if current != "on" && current != "auto" {
        return Err("The GPU does not expose a supported runtime power policy.".into());
    }
    let sleep = if action == "toggle" { current == "on" } else { action == "auto" };
    let target = if sleep { "auto" } else { "on" };

    let cooler = machine.marker("cooler", address);
    if sleep && !cooler.exists() && machine.systemctl(&["is-active", "--quiet", COOLER], 3) {
        save(&cooler, "stopped-by-dmon\n")?;
        if !machine.systemctl(&["stop", COOLER], 12) {
            let _ = fs::remove_file(&cooler);
            return Err("Could not stop CoolerControl; the GPU was left awake.".into());
        }
    }
    let slot = address.rsplit_once('.').map_or(address, |p| p.0);
    let beside = |d: &PathBuf| d.file_name().is_some_and(|n| n.to_string_lossy().rsplit_once('.').is_some_and(|p| p.0 == slot));
    let hdmi = machine.devices().into_iter().filter(beside).find(|d| is_nvidia(d, "0x0403").unwrap_or(false));
    if let Some(hdmi) = hdmi.filter(|d| driver(d) == "snd_hda_intel") {
        audio(machine, &hdmi, &machine.marker("hda", address), sleep).map_err(shown)?;
    }

    write(&control, target).map_err(shown)?;
    if read(&control).map_err(shown)? != target {
        return Err("The driver did not retain the requested power policy.".into());
    }
    if !sleep && cooler.exists() {
        if !machine.systemctl(&["start", COOLER], 12) {
            return Err("The GPU is awake, but CoolerControl could not be restarted.".into());
        }
        let _ = fs::remove_file(&cooler);
    }
    Ok(target)
}

pub fn main(args: &[String]) -> i32 {
    let [address, action @ ("toggle" | "on" | "auto")] = args.iter().map(String::as_str).collect::<Vec<_>>()[..] else {
        eprintln!("usage: dmon-gpu-control PCI_ADDRESS toggle|on|auto");
        return 2;
    };
    // SAFETY: geteuid cannot fail.
    if unsafe { libc::geteuid() } != 0 {
        eprintln!("Administrator permission is required.");
        return 1;
    }
    let machine = Machine::real();
    let dir = machine.control_dir();
    let lock = fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir).and_then(|()| {
        fs::OpenOptions::new().append(true).create(true).mode(0o600).open(dir.join("control.lock"))
    });
    let result = match lock {
        // SAFETY: flock on a descriptor that stays open until the end.
        Ok(lock) if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) } == 0 => set_policy(&machine, address, action),
        Ok(_) => Err(std::io::Error::last_os_error().to_string()),
        Err(e) => Err(format!("{}: {e}", dir.display())),
    };
    match &result {
        Ok(policy) => println!("{policy}"),
        Err(message) => eprintln!("{message}"),
    }
    i32::from(result.is_err())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{AUDIO, AUDIO_CONTROLLER, GPU, machine, value};

    const ADDRESS: &str = "0000:01:00.0";

    #[test]
    fn sleeps_and_wakes_with_everything_restored() {
        let dir = tempfile::tempdir().unwrap();
        let m = machine(dir.path(), |_, _| Some(String::new()));
        assert_eq!(set_policy(&m, ADDRESS, "toggle"), Ok("auto"));
        assert_eq!((value(&m, GPU), value(&m, AUDIO), value(&m, AUDIO_CONTROLLER)), ("auto".into(), "1".into(), "Y".into()));
        assert!(m.marker("cooler", ADDRESS).exists() && m.marker("hda", ADDRESS).exists());
        // asking again must not save the changed values as the ones to restore
        assert_eq!(set_policy(&m, ADDRESS, "auto"), Ok("auto"));
        assert_eq!(set_policy(&m, ADDRESS, "toggle"), Ok("on"));
        assert_eq!((value(&m, GPU), value(&m, AUDIO), value(&m, AUDIO_CONTROLLER)), ("on".into(), "0".into(), "N".into()));
        assert!(!m.marker("cooler", ADDRESS).exists() && !m.marker("hda", ADDRESS).exists());
    }

    #[test]
    fn audio_keeps_saving_in_the_power_saver_profile() {
        let dir = tempfile::tempdir().unwrap();
        let m = machine(dir.path(), |args, _| Some(if args[0].ends_with("ctl") { "power-saver" } else { "" }.into()));
        set_policy(&m, ADDRESS, "auto").unwrap();
        set_policy(&m, ADDRESS, "on").unwrap();
        assert_eq!((value(&m, GPU), value(&m, AUDIO)), ("on".into(), "1".into()));
    }

    #[test]
    fn the_gpu_stays_awake_when_fan_control_cannot_be_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let m = machine(dir.path(), |args, _| (args[1] != "stop").then(String::new));
        assert!(set_policy(&m, ADDRESS, "auto").unwrap_err().contains("left awake"));
        assert_eq!((value(&m, GPU), value(&m, AUDIO)), ("on".into(), "0".into()));
        assert!(!m.marker("cooler", ADDRESS).exists());
    }

    #[test]
    fn only_nvidia_display_functions_are_touched() {
        let dir = tempfile::tempdir().unwrap();
        let m = machine(dir.path(), |_, _| None);
        for address in ["../not-a-pci-device", "0000:01:00.8", "0000:01:00.00", "0000:01:00.1", "0000:02:00.0", ""] {
            assert!(set_policy(&m, address, "auto").is_err(), "{address}");
        }
        assert_eq!(value(&m, GPU), "on");
    }
}
