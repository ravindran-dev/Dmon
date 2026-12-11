"""Package selection for the target system. Pure; every package is listed
explicitly so the review screen shows exactly what will be installed.

Only packages from the official Arch repositories and the Dmon repository are
used; nothing comes from the AUR.
"""
from __future__ import annotations

from .model import InstallPlan

KERNELS = {"linux": "Linux (stable, recommended)", "linux-lts": "Linux LTS (long-term support)",
           "linux-zen": "Linux Zen (desktop-tuned)"}

PROFILES = {
    "minimal": "SwayFX, terminal, panel, launcher, network controls",
    "standard": "the complete Dmon desktop with themes and utilities (recommended)",
    "developer": "standard + Git, compilers, language runtimes, containers",
    "creator": "standard + image, audio and video tools",
    "gaming": "standard + Steam (multilib), GameMode, MangoHud",
}

PROFILE_PACKAGES = {
    "minimal": ["dmon-minimal"],
    "standard": ["dmon-desktop"],
    "developer": ["dmon-desktop", "dmon-developer"],
    "creator": ["dmon-desktop", "gimp", "inkscape", "krita", "darktable", "audacity", "kdenlive",
                "obs-studio", "blender"],
    "gaming": ["dmon-desktop", "steam", "gamemode", "lib32-gamemode", "mangohud", "lib32-mangohud"],
}

# Optional software offered in the installer, each one explicit.
OPTIONAL = {
    "firefox": "Firefox web browser",
    "chromium": "Chromium web browser",
    "thunderbird": "Thunderbird mail",
    "libreoffice-fresh": "LibreOffice office suite",
    "mpv": "mpv media player",
    "vlc": "VLC media player",
    "flatpak": "Flatpak (apps from Flathub; configured by you after install)",
    "timeshift": "Timeshift system snapshots",
    "snapper": "Snapper Btrfs snapshots",
    "cups": "printing (CUPS)",
    "openssh": "OpenSSH client and (disabled) server",
}

GPU_DRIVERS = {
    "mesa": "open-source Mesa (Intel, AMD, virtual GPUs, NVIDIA via nouveau)",
    "nvidia-open": "NVIDIA proprietary, open kernel modules (Turing / GTX 16xx and newer) - best effort",
}

BASE = ["base", "linux-firmware", "sof-firmware", "mkinitcpio", "sudo", "networkmanager", "grub",
        "dosfstools", "e2fsprogs", "man-db", "nano", "less", "bash-completion",
        "pipewire", "pipewire-pulse", "pipewire-alsa", "wireplumber",
        "power-profiles-daemon", "plymouth", "sddm", "xorg-server", "qt6-declarative",
        "mesa", "vulkan-icd-loader", "xdg-user-dirs",
        "dmon-base", "dmon-branding", "dmon-keyring", "dmon-grub-theme", "dmon-plymouth",
        "dmon-sddm-theme", "dmon-recovery", "swayfx"]


def auto_gpu_driver(gpu_vendors: list[str]) -> str:
    """Mesa unless the user explicitly picks NVIDIA's driver. Never everything."""
    return "mesa"


def gpu_packages(driver: str, gpu_vendors: list[str], kernel: str) -> list[str]:
    pkgs = []
    if "intel" in gpu_vendors:
        pkgs += ["vulkan-intel", "intel-media-driver"]
    if "amd" in gpu_vendors:
        pkgs += ["vulkan-radeon"]
    if driver == "nvidia-open":
        # prebuilt modules for the stock kernels, DKMS otherwise
        pkgs += ["nvidia-open" if kernel == "linux" else "nvidia-open-dkms", "nvidia-utils",
                 "libva-nvidia-driver"]
        if kernel != "linux":
            pkgs.append(f"{kernel}-headers")
    return pkgs


def select(plan: InstallPlan, *, cpu_vendor: str, gpu_vendors: list[str], firmware: str,
           bluetooth: bool, laptop: bool) -> list[str]:
    if plan.kernel not in KERNELS:
        raise ValueError(f"unknown kernel {plan.kernel!r}")
    if plan.profile not in PROFILES:
        raise ValueError(f"unknown profile {plan.profile!r}")
    pkgs = list(BASE) + [plan.kernel]
    if cpu_vendor in ("intel", "amd"):
        pkgs.append(f"{cpu_vendor}-ucode")
    if firmware == "uefi":
        pkgs.append("efibootmgr")
    if plan.os_prober:
        pkgs += ["os-prober", "ntfs-3g"]
    if plan.filesystem == "btrfs" or any(m.fstype == "btrfs" for m in plan.manual):
        pkgs.append("btrfs-progs")
    if plan.encrypt or any(m.encrypt for m in plan.manual):
        pkgs.append("cryptsetup")
    if plan.swap == "zram":
        pkgs.append("zram-generator")
    if bluetooth:
        pkgs += ["bluez", "bluez-utils"]
    driver = plan.gpu_driver if plan.gpu_driver != "auto" else auto_gpu_driver(gpu_vendors)
    pkgs += gpu_packages(driver, gpu_vendors, plan.kernel)
    pkgs += PROFILE_PACKAGES[plan.profile]
    for extra in plan.extra_packages:
        if extra not in OPTIONAL:
            raise ValueError(f"{extra!r} is not one of the offered optional packages")
        pkgs.append(extra)
    seen: set[str] = set()
    return [p for p in pkgs if not (p in seen or seen.add(p))]


def needs_multilib(pkgs: list[str]) -> bool:
    return any(p.startswith("lib32-") or p == "steam" for p in pkgs)
