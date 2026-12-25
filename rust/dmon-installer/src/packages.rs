//! Package selection for the target system. Every package is listed explicitly,
//! so the review screen shows exactly what will be installed.
//!
//! Only packages from the official Arch repositories and the Dmon repository are
//! used; nothing comes from the AUR.

pub type Choice = (&'static str, &'static str);

pub const KERNELS: [Choice; 3] = [
    ("linux", "Linux (stable, recommended)"),
    ("linux-lts", "Linux LTS (long-term support)"),
    ("linux-zen", "Linux Zen (desktop-tuned)"),
];

pub const PROFILES: [Choice; 5] = [
    ("minimal", "SwayFX, terminal, panel, launcher, network controls"),
    ("standard", "the complete Dmon desktop with themes and utilities (recommended)"),
    ("developer", "standard + Git, compilers, language runtimes, containers"),
    ("creator", "standard + image, audio and video tools"),
    ("gaming", "standard + Steam (multilib), GameMode, MangoHud"),
];

/// Optional software offered in the installer, each one explicit.
pub const OPTIONAL: [Choice; 11] = [
    ("firefox", "Firefox web browser"),
    ("chromium", "Chromium web browser"),
    ("thunderbird", "Thunderbird mail"),
    ("libreoffice-fresh", "LibreOffice office suite"),
    ("mpv", "mpv media player"),
    ("vlc", "VLC media player"),
    ("flatpak", "Flatpak (apps from Flathub; configured by you after install)"),
    ("timeshift", "Timeshift system snapshots"),
    ("snapper", "Snapper Btrfs snapshots"),
    ("cups", "printing (CUPS)"),
    ("openssh", "OpenSSH client and (disabled) server"),
];

pub const GPU_DRIVERS: [Choice; 2] = [
    ("mesa", "open-source Mesa (Intel, AMD, virtual GPUs, NVIDIA via nouveau)"),
    ("nvidia-open", "NVIDIA proprietary, open kernel modules (Turing / GTX 16xx and newer) - best effort"),
];

const BASE: [&str; 33] = [
    "base", "linux-firmware", "sof-firmware", "mkinitcpio", "sudo", "networkmanager", "grub", "dosfstools", "e2fsprogs", "man-db", "nano",
    "less", "bash-completion", "pipewire", "pipewire-pulse", "pipewire-alsa", "wireplumber", "power-profiles-daemon", "plymouth", "sddm",
    "xorg-server", "qt6-declarative", "mesa", "vulkan-icd-loader", "xdg-user-dirs", "dmon-base", "dmon-branding", "dmon-keyring",
    "dmon-grub-theme", "dmon-plymouth", "dmon-sddm-theme", "dmon-recovery", "swayfx",
];

fn profile_packages(profile: &str) -> &'static [&'static str] {
    match profile {
        "minimal" => &["dmon-minimal"],
        "developer" => &["dmon-desktop", "base-devel", "dmon-developer"],
        "creator" => &["dmon-desktop", "base-devel", "gimp", "inkscape", "krita", "darktable", "audacity", "kdenlive", "obs-studio", "blender"],
        "gaming" => &["dmon-desktop", "base-devel", "steam", "gamemode", "lib32-gamemode", "mangohud", "lib32-mangohud"],
        // base-devel: Archon builds AUR apps with it
        _ => &["dmon-desktop", "base-devel"],
    }
}

/// The choices of a plan that decide its packages, and the machine they are for.
pub struct Wanted<'a> {
    pub kernel: &'a str,
    pub profile: &'a str,
    /// auto, mesa, nvidia-open: never NVIDIA's driver unless it was picked
    pub gpu_driver: &'a str,
    pub extra: &'a [String],
    pub os_prober: bool,
    pub btrfs: bool,
    pub encrypt: bool,
    pub zram: bool,
    pub cpu_vendor: &'a str,
    pub gpu_vendors: &'a [String],
    pub uefi: bool,
    pub bluetooth: bool,
}

pub fn select(w: &Wanted) -> Result<Vec<String>, String> {
    let offered = |list: &[Choice], name: &str| list.iter().any(|(n, _)| *n == name);
    if !offered(&KERNELS, w.kernel) {
        return Err(format!("unknown kernel '{}'", w.kernel));
    }
    if !offered(&PROFILES, w.profile) {
        return Err(format!("unknown profile '{}'", w.profile));
    }
    if let Some(extra) = w.extra.iter().find(|e| !offered(&OPTIONAL, e)) {
        return Err(format!("'{extra}' is not one of the offered optional packages"));
    }
    let microcode = match w.cpu_vendor {
        "intel" => "intel-ucode",
        "amd" => "amd-ucode",
        _ => "",
    };
    let has_gpu = |vendor: &str| w.gpu_vendors.iter().any(|v| v == vendor);
    let headers = format!("{}-headers", w.kernel);
    let mut all: Vec<&str> = BASE.to_vec();
    all.push(w.kernel);
    let mut when = |wanted: bool, packages: &[&'static str]| {
        if wanted {
            all.extend(packages);
        }
    };
    when(!microcode.is_empty(), &[microcode]);
    when(w.uefi, &["efibootmgr"]);
    when(w.os_prober, &["os-prober", "ntfs-3g"]);
    when(w.btrfs, &["btrfs-progs"]);
    when(w.encrypt, &["cryptsetup"]);
    when(w.zram, &["zram-generator"]);
    when(w.bluetooth, &["bluez", "bluez-utils"]);
    when(has_gpu("intel"), &["vulkan-intel", "intel-media-driver"]);
    when(has_gpu("amd"), &["vulkan-radeon"]);
    if w.gpu_driver == "nvidia-open" {
        // prebuilt modules for the stock kernel, DKMS otherwise
        let stock = w.kernel == "linux";
        all.extend([if stock { "nvidia-open" } else { "nvidia-open-dkms" }, "nvidia-utils", "libva-nvidia-driver"]);
        if !stock {
            all.push(&headers);
        }
    }
    all.extend(profile_packages(w.profile));
    all.extend(w.extra.iter().map(String::as_str));
    let mut selected: Vec<String> = Vec::new();
    for package in all {
        if !selected.iter().any(|s| s == package) {
            selected.push(package.into());
        }
    }
    Ok(selected)
}

pub fn needs_multilib(packages: &[String]) -> bool {
    packages.iter().any(|p| p.starts_with("lib32-") || p == "steam")
}

/// What the Full ISO carries: everything the installer offers without internet,
/// for every kernel and Mesa driver with the standard and minimal profiles.
pub fn offline() -> Vec<String> {
    let mut all: Vec<String> = BASE.iter().map(|p| p.to_string()).collect();
    for (kernel, _) in KERNELS {
        all.extend([kernel.to_string(), format!("{kernel}-headers")]);
    }
    let hardware = ["intel-ucode", "amd-ucode", "efibootmgr", "os-prober", "ntfs-3g", "btrfs-progs", "cryptsetup", "zram-generator",
                    "bluez", "bluez-utils", "vulkan-intel", "intel-media-driver", "vulkan-radeon"];
    all.extend(hardware.iter().chain(profile_packages("standard")).chain(profile_packages("minimal")).map(|p| p.to_string()));
    all.extend(OPTIONAL.iter().map(|(p, _)| p.to_string()));
    all.sort();
    all.dedup();
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    const WANTED: Wanted = Wanted {
        kernel: "linux", profile: "standard", gpu_driver: "auto", extra: &[], os_prober: false, btrfs: true, encrypt: true, zram: true,
        cpu_vendor: "intel", gpu_vendors: &[], uefi: true, bluetooth: false,
    };

    #[test]
    fn profiles_and_drivers() {
        let gpus = ["intel".to_string(), "nvidia".to_string()];
        let plain = select(&Wanted { gpu_vendors: &gpus, ..WANTED }).unwrap();
        for want in ["dmon-desktop", "base-devel", "swayfx", "intel-ucode", "btrfs-progs", "cryptsetup", "vulkan-intel"] {
            assert!(plain.iter().any(|p| p == want), "{want}");
        }
        assert!(!plain.iter().any(|p| p.starts_with("nvidia")), "never NVIDIA's driver unless it was chosen");
        let nvidia = select(&Wanted { gpu_vendors: &gpus, gpu_driver: "nvidia-open", kernel: "linux-lts", ..WANTED }).unwrap();
        assert!(["nvidia-open-dkms", "linux-lts-headers"].iter().all(|w| nvidia.iter().any(|p| p == w)));
        assert!(needs_multilib(&select(&Wanted { profile: "gaming", ..WANTED }).unwrap()) && !needs_multilib(&plain));
    }

    #[test]
    fn only_offered_packages() {
        assert!(select(&Wanted { extra: &["yay".to_string()], ..WANTED }).is_err());
        assert!(select(&Wanted { kernel: "linux-hardened", ..WANTED }).is_err());
        assert!(select(&Wanted { profile: "server", ..WANTED }).is_err());
    }

    #[test]
    fn the_full_iso_has_what_an_offline_install_selects() {
        let offline = offline();
        let gpus = ["amd".to_string(), "intel".to_string()];
        let extra: Vec<String> = OPTIONAL.iter().map(|(p, _)| p.to_string()).collect();
        for (kernel, profile, cpu) in [("linux", "standard", "intel"), ("linux-lts", "minimal", "amd"), ("linux-zen", "standard", "amd")] {
            let wanted = Wanted { kernel, profile, cpu_vendor: cpu, gpu_vendors: &gpus, extra: &extra, os_prober: true, bluetooth: true, ..WANTED };
            let missing: Vec<_> = select(&wanted).unwrap().into_iter().filter(|p| !offline.contains(p)).collect();
            assert!(missing.is_empty(), "{missing:?}");
        }
    }
}
