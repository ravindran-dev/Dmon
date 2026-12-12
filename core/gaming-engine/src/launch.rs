use regex::Regex;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::LazyLock;

const FPS_LIMITS: [i64; 8] = [30, 45, 60, 90, 120, 144, 165, 240];
static PCI: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[0-9a-f]{4}_[0-9a-f]{2}_[0-9a-f]{2}_[0-7]$").unwrap());

#[derive(Deserialize)]
pub struct Device {
    vendor: String,
    driver: String,
    device: PathBuf,
    boot_vga: bool,
}

#[derive(Deserialize)]
pub struct Options {
    performance: bool,
    boost: bool,
    hud: bool,
    discrete: bool,
    fps: Option<i64>,
    devices: Vec<Device>,
    profiles: Vec<String>,
    gamemode_available: bool,
    mangohud_available: bool,
}

fn offload(devices: &[Device]) -> Vec<String> {
    if devices.len() < 2 {
        return Vec::new();
    }
    let candidates = devices.iter().filter(|gpu| !gpu.boot_vga);
    if candidates
        .clone()
        .any(|gpu| gpu.vendor == "0x10de" && gpu.driver == "nvidia")
    {
        return [
            "env",
            "__NV_PRIME_RENDER_OFFLOAD=1",
            "__GLX_VENDOR_LIBRARY_NAME=nvidia",
            "__VK_LAYER_NV_optimus=NVIDIA_only",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
    }
    for gpu in candidates {
        if matches!(
            gpu.driver.as_str(),
            "amdgpu" | "radeon" | "nouveau" | "i915" | "xe"
        ) {
            let address = gpu
                .device
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default()
                .replace([':', '.'], "_");
            if PCI.is_match(&address) {
                return vec!["env".to_owned(), format!("DRI_PRIME=pci-{address}")];
            }
        }
    }
    Vec::new()
}

fn prefix(options: Options) -> Result<Vec<String>, &'static str> {
    let mut argv = Vec::new();
    if options.performance {
        if !options
            .profiles
            .iter()
            .any(|profile| profile == "performance")
        {
            return Err("The performance power profile is unavailable.");
        }
        argv.extend(
            [
                "powerprofilesctl",
                "launch",
                "--profile",
                "performance",
                "--appid",
                "org.dmon.Gaming",
                "--reason",
                "Dmon Gaming Hub",
                "--",
            ]
            .into_iter()
            .map(str::to_owned),
        );
    }
    if options.discrete {
        let gpu = offload(&options.devices);
        if gpu.is_empty() {
            return Err("PRIME offload is unavailable on this graphics setup.");
        }
        argv.extend(gpu);
    }
    if let Some(fps) = options.fps {
        if !FPS_LIMITS.contains(&fps) {
            return Err("Unsupported FPS limit.");
        }
        let display = if options.hud { "" } else { ",no_display" };
        argv.extend([
            "env".to_owned(),
            format!("MANGOHUD_CONFIG=read_cfg,fps_limit={fps}{display}"),
        ]);
    }
    if options.boost {
        if !options.gamemode_available {
            return Err("GameMode is unavailable. Install the gamemode package.");
        }
        argv.push("gamemoderun".to_owned());
    }
    if options.hud || options.fps.is_some() {
        if !options.mangohud_available {
            return Err("MangoHud is unavailable. Install the mangohud package.");
        }
        argv.push("mangohud".to_owned());
    }
    Ok(argv)
}

pub fn launch_prefix(options: Options) -> Value {
    match prefix(options) {
        Ok(argv) => json!({"argv": argv}),
        Err(error) => json!({"error": error}),
    }
}
