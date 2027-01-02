//! The power settings in /sys that both root helpers change.
//!
//! Every path hangs off `Machine`, which the programs always build with
//! `Machine::real`: nothing a caller passes or exports can point them elsewhere.
pub mod gpu;
pub mod powerd;
pub mod restore;
use std::path::{Path, PathBuf};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::process::{Command, Stdio};
use std::time::Duration;
use std::{fs, io, thread};

pub const COOLER: &str = "coolercontrold.service";

pub struct Machine {
    root: PathBuf,
    /// How long a device is kept awake so that the driver looks at new settings.
    wake: Duration,
    run: fn(&[&str], u32) -> Option<String>,
}

/// Run a command for at most `limit` seconds. The output, if it succeeded.
fn run(args: &[&str], limit: u32) -> Option<String> {
    let mut command = Command::new("/usr/bin/timeout");
    command.arg(limit.to_string()).args(args).stdin(Stdio::null());
    let out = command.output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

impl Machine {
    pub fn real() -> Self {
        Machine { root: "/".into(), wake: Duration::from_secs(1), run }
    }

    fn path(&self, path: &str) -> PathBuf {
        self.root.join(path)
    }

    fn pci(&self) -> PathBuf {
        self.path("sys/bus/pci/devices")
    }

    fn devices(&self) -> Vec<PathBuf> {
        let mut all: Vec<_> = fs::read_dir(self.pci()).into_iter().flatten().flatten().map(|e| e.path()).collect();
        all.sort();
        all
    }

    /// Where the GPU helper keeps its lock and what it has to restore.
    fn control_dir(&self) -> PathBuf {
        self.path("run/dmon-gpu-control")
    }

    fn gpu_control_lock(&self) -> io::Result<fs::File> {
        let dir = self.control_dir();
        fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
        let lock = fs::OpenOptions::new().append(true).create(true).mode(0o600).open(dir.join("control.lock"))?;
        // SAFETY: the descriptor belongs to this file and stays open while locked.
        if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(lock)
    }

    fn powerd_cooler_marker(&self) -> PathBuf {
        self.path("run/graphite-powerd").join(COOLER)
    }

    /// The marker left while the GPU at this address sleeps on request.
    fn marker(&self, kind: &str, address: &str) -> PathBuf {
        self.control_dir().join(format!("{kind}-{}.state", address.replace([':', '.'], "_")))
    }

    fn audio_parameter(&self, name: &str) -> PathBuf {
        self.path("sys/module/snd_hda_intel/parameters").join(name)
    }

    fn systemctl(&self, args: &[&str], limit: u32) -> bool {
        (self.run)(&[&["/usr/bin/systemctl"], args].concat(), limit).is_some()
    }

    /// The driver only looks at its setting when the device next goes idle.
    fn wake_and_release(&self, device: &Path) -> io::Result<()> {
        write(&device.join("power/control"), "on")?;
        thread::sleep(self.wake);
        write(&device.join("power/control"), "auto")
    }
}

fn read(path: &Path) -> io::Result<String> {
    Ok(fs::read_to_string(path)?.trim().to_string())
}

/// Write an existing file; /sys never gets new ones.
fn write(path: &Path, value: &str) -> io::Result<()> {
    let mut file = fs::OpenOptions::new().write(true).truncate(true).open(path)?;
    io::Write::write_all(&mut file, value.as_bytes())
}

fn is_nvidia(device: &Path, class: &str) -> io::Result<bool> {
    Ok(read(&device.join("vendor"))? == "0x10de" && read(&device.join("class"))?.starts_with(class))
}

fn driver(device: &Path) -> String {
    let driver = fs::read_link(device.join("driver")).unwrap_or_default();
    driver.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use std::os::unix::fs::symlink;

    /// A machine with an NVIDIA display function and its HDMI audio function.
    pub fn machine(dir: &Path, run: fn(&[&str], u32) -> Option<String>) -> Machine {
        let machine = Machine { root: dir.into(), wake: Duration::ZERO, run };
        for (name, class, driver) in [("0000:01:00.0", "0x030000", "nvidia"), ("0000:01:00.1", "0x040300", "snd_hda_intel")] {
            let device = machine.pci().join(name);
            fs::create_dir_all(device.join("power")).unwrap();
            fs::write(device.join("vendor"), "0x10de\n").unwrap();
            fs::write(device.join("class"), class).unwrap();
            fs::write(device.join("power/control"), "on\n").unwrap();
            symlink(format!("../../drivers/{driver}"), device.join("driver")).unwrap();
        }
        for (path, value) in [
            ("sys/module/snd_hda_intel/parameters/power_save", "0\n"),
            ("sys/module/snd_hda_intel/parameters/power_save_controller", "N\n"),
            ("sys/devices/system/cpu/intel_pstate/no_turbo", "0\n"),
            ("sys/module/pcie_aspm/parameters/policy", "[default] performance powersave powersupersave \n"),
            ("proc/sys/kernel/nmi_watchdog", "1\n"),
            ("proc/sys/vm/dirty_writeback_centisecs", "500\n"),
        ] {
            let path = machine.path(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, value).unwrap();
        }
        fs::create_dir_all(machine.control_dir()).unwrap();
        machine
    }

    pub fn value(machine: &Machine, path: &str) -> String {
        read(&machine.path(path)).unwrap()
    }

    pub const GPU: &str = "sys/bus/pci/devices/0000:01:00.0/power/control";
    pub const AUDIO: &str = "sys/module/snd_hda_intel/parameters/power_save";
    pub const AUDIO_CONTROLLER: &str = "sys/module/snd_hda_intel/parameters/power_save_controller";
}
