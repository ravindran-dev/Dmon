//! dmon gaming: the Gaming Hub window, and launching a game with options.
use crate::conf::{data, repo, state_dir};
use crate::out::{become_program, fail, have, line, run, which};
use crate::util;
use regex::Regex;
use std::path::{Path, PathBuf};
use std::process::Command;

const FPS_LIMITS: [u32; 8] = [30, 45, 60, 90, 120, 144, 165, 240];

/// Quote a word for a POSIX shell when it needs it.
pub fn shell_quoted(word: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c);
    if !word.is_empty() && word.chars().all(plain) { word.into() } else { format!("'{}'", word.replace('\'', "'\"'\"'")) }
}

/// The hub is still the Python window in core/lib; its Rust version is being
/// built in core/gaming-engine.
pub fn hub() -> ! {
    if util::env_path("WAYLAND_DISPLAY").or_else(|| util::env_path("DISPLAY")).is_none() {
        fail("Dmon Gaming Hub requires a graphical session.", 1);
    }
    let lib = repo().map(|r| r.join("core/lib")).unwrap_or_else(|| data().join("lib"));
    let start = "import sys\nfrom pathlib import Path\nlib, state = sys.argv[1:]\nsys.path.insert(0, lib)\n\
                 from dmon_gaming_diagnostics import session_log\nwith session_log(Path(state)):\n\
                 \x20   from dmon_gaming_ui import main\n    raise SystemExit(main())\n";
    become_program(Command::new("python3").args(["-c", start]).arg(lib).arg(state_dir()))
}

struct Gpu {
    address: String,
    vendor: String,
    driver: String,
    boot: bool,
}

fn gpus() -> Vec<Gpu> {
    let mut cards: Vec<PathBuf> =
        std::fs::read_dir("/sys/class/drm").into_iter().flatten().flatten().map(|e| e.path()).collect();
    cards.sort();
    let is_card = |p: &&PathBuf| {
        let name = p.file_name().unwrap_or_default().to_string_lossy();
        name.strip_prefix("card").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    let name = |p: PathBuf| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let found = cards.iter().filter(is_card).filter_map(|card| {
        let device = card.join("device").canonicalize().ok()?;
        Some(Gpu {
            vendor: util::read_trim(device.join("vendor")),
            driver: device.join("driver").canonicalize().map(name).unwrap_or_default(),
            boot: util::read_trim(device.join("boot_vga")) == "1",
            address: name(device),
        })
    });
    found.collect()
}

/// Environment that runs a game on the second graphics card.
fn offload(gpus: &[Gpu]) -> Option<Vec<String>> {
    if gpus.len() < 2 {
        return None;
    }
    let others = || gpus.iter().filter(|g| !g.boot);
    if others().any(|g| g.vendor == "0x10de" && g.driver == "nvidia") {
        let nvidia = ["__NV_PRIME_RENDER_OFFLOAD=1", "__GLX_VENDOR_LIBRARY_NAME=nvidia", "__VK_LAYER_NV_optimus=NVIDIA_only"];
        return Some(std::iter::once("env").chain(nvidia).map(String::from).collect());
    }
    let pci = Regex::new(r"^[0-9a-f]{4}_[0-9a-f]{2}_[0-9a-f]{2}_[0-7]$").expect("static regex");
    others()
        .filter(|g| ["amdgpu", "radeon", "nouveau", "i915", "xe"].contains(&g.driver.as_str()))
        .map(|g| g.address.replace([':', '.'], "_"))
        .find(|address| pci.is_match(address))
        .map(|address| vec!["env".into(), format!("DRI_PRIME=pci-{address}")])
}

#[derive(Default)]
pub struct Options {
    pub performance: bool,
    pub boost: bool,
    pub hud: bool,
    pub discrete: bool,
    pub fps: Option<u32>,
}

/// The wrappers for a game, outermost first: only what was asked for.
fn prefix(o: &Options, has_performance: impl Fn() -> bool, gpus: impl Fn() -> Vec<Gpu>, has: impl Fn(&str) -> bool) -> Result<Vec<String>, String> {
    let mut argv: Vec<String> = Vec::new();
    if o.performance {
        if !has_performance() {
            return Err("The performance power profile is unavailable.".into());
        }
        let hold = ["powerprofilesctl", "launch", "--profile", "performance", "--appid", "org.dmon.Gaming", "--reason", "Dmon Gaming Hub", "--"];
        argv.extend(hold.map(String::from));
    }
    if o.discrete {
        argv.extend(offload(&gpus()).ok_or("PRIME offload is unavailable on this graphics setup.")?);
    }
    if let Some(fps) = o.fps {
        if !FPS_LIMITS.contains(&fps) {
            return Err("Unsupported FPS limit.".into());
        }
        let display = if o.hud { "" } else { ",no_display" };
        argv.extend(["env".into(), format!("MANGOHUD_CONFIG=read_cfg,fps_limit={fps}{display}")]);
    }
    for (wanted, program, label) in [(o.boost, "gamemoderun", "GameMode"), (o.hud || o.fps.is_some(), "mangohud", "MangoHud")] {
        if wanted {
            if !has(program) {
                return Err(format!("{label} is unavailable. Install the {} package.", label.to_lowercase()));
            }
            argv.push(program.into());
        }
    }
    Ok(argv)
}

fn performance_profile() -> bool {
    let list = run(&["env", "LC_ALL=C", "powerprofilesctl", "list"]).out;
    list.lines().any(|l| l.trim_start_matches(['*', ' ']).trim_end() == "performance:")
}

pub fn launch(options: &Options, command: &[String], dry: bool) -> i32 {
    let command = command.strip_prefix(&["--".to_string()]).unwrap_or(command);
    if command.is_empty() {
        fail("provide a game command after --", 2);
    }
    let mut argv = prefix(options, performance_profile, gpus, have).unwrap_or_else(|why| fail(why, 1));
    argv.extend_from_slice(command);
    if dry {
        line(argv.iter().map(|w| shell_quoted(w)).collect::<Vec<_>>().join(" "));
        return 0;
    }
    if which(&argv[0]).is_none() {
        fail(format!("{}: command not found", argv[0]), 1);
    }
    become_program(Command::new(&argv[0]).args(&argv[1..]))
}

/// `dmon sdk ...` is the dmon-sdk program.
pub fn sdk(args: &[std::ffi::OsString]) -> ! {
    let here = repo().map(|r| r.join("linux/sdk/dmon-sdk"));
    let Some(program) = here.into_iter().chain([Path::new("/usr/bin/dmon-sdk").into()]).find(|p| p.is_file()) else {
        fail("the Dmon SDK is not installed: sudo pacman -S dmon-sdk", 1)
    };
    become_program(Command::new(program).args(args))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gpu(address: &str, vendor: &str, driver: &str, boot: bool) -> Gpu {
        Gpu { address: address.into(), vendor: vendor.into(), driver: driver.into(), boot }
    }

    #[test]
    fn wrappers_are_ordered_and_checked() {
        let all = Options { performance: true, boost: true, hud: false, discrete: true, fps: Some(60) };
        let cards = || vec![gpu("0000:00:02.0", "0x8086", "i915", true), gpu("0000:01:00.0", "0x10de", "nvidia", false)];
        let argv = prefix(&all, || true, cards, |_| true).unwrap().join(" ");
        assert_eq!(argv, "powerprofilesctl launch --profile performance --appid org.dmon.Gaming --reason Dmon Gaming Hub -- \
            env __NV_PRIME_RENDER_OFFLOAD=1 __GLX_VENDOR_LIBRARY_NAME=nvidia __VK_LAYER_NV_optimus=NVIDIA_only \
            env MANGOHUD_CONFIG=read_cfg,fps_limit=60,no_display gamemoderun mangohud");
        assert!(prefix(&all, || false, cards, |_| true).unwrap_err().contains("power profile"));
        assert!(prefix(&all, || true, Vec::new, |_| true).unwrap_err().contains("PRIME"));
        assert!(prefix(&all, || true, cards, |_| false).unwrap_err().contains("gamemode"));
        assert!(prefix(&Options { fps: Some(61), ..Options::default() }, || true, cards, |_| true).is_err());
        assert!(prefix(&Options::default(), || false, Vec::new, |_| false).unwrap().is_empty());
    }

    #[test]
    fn other_cards_use_dri_prime() {
        let cards = [gpu("0000:00:02.0", "0x8086", "i915", true), gpu("0000:03:00.0", "0x1002", "amdgpu", false)];
        assert_eq!(offload(&cards).unwrap()[1], "DRI_PRIME=pci-0000_03_00_0");
    }

    #[test]
    fn words_are_quoted_for_the_shell() {
        assert_eq!(shell_quoted("/a/b.sh"), "/a/b.sh");
        assert_eq!(shell_quoted("it's"), "'it'\"'\"'s'");
        assert_eq!(shell_quoted(""), "''");
    }
}
