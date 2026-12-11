"""Post-install checks of the target root (spec step 26). Read-only."""
from __future__ import annotations

import re
from pathlib import Path

from .model import InstallPlan
from .storage import StoragePlan


def check(t: Path, plan: InstallPlan, sp: StoragePlan, luks: list[tuple[str, str, str]]) -> list[str]:
    problems: list[str] = []

    def need(cond: bool, msg: str) -> None:
        if not cond:
            problems.append(msg)

    fstab = _read(t / "etc/fstab")
    root_lines = [ln for ln in fstab.splitlines() if ln and not ln.startswith("#")
                  and len(ln.split()) >= 2 and ln.split()[1] == "/"]
    need(bool(root_lines), "fstab has no / entry")
    need(all(ln.startswith(("UUID=", "/dev/mapper/")) for ln in root_lines), "fstab / entry is not UUID-based")
    if sp.esp_mount:
        need(any(len(ln.split()) >= 2 and ln.split()[1] == sp.esp_mount and ln.startswith("UUID=")
                 for ln in fstab.splitlines()), f"fstab has no UUID entry for {sp.esp_mount}")
    k = plan.kernel
    need((t / f"boot/vmlinuz-{k}").is_file(), f"/boot/vmlinuz-{k} is missing")
    need((t / f"boot/initramfs-{k}.img").is_file(), f"/boot/initramfs-{k}.img is missing")
    grub_cfg = _read(t / "boot/grub/grub.cfg")
    need("menuentry" in grub_cfg, "grub.cfg has no boot entries")
    need("dmon-genesis" in grub_cfg, "grub.cfg does not load the Dmon Genesis theme")
    if sp.uefi_install:
        esp = t / sp.esp_mount.lstrip("/")
        efi = esp / ("EFI/BOOT/BOOTX64.EFI" if sp.removable else "EFI/Dmon/grubx64.efi")
        need(_exists_ci(efi), f"GRUB EFI binary missing at {efi}")
    for _, uuid, name in luks:
        need(f"rd.luks.name={uuid}={name}" in grub_cfg, f"kernel command line lacks the {name} LUKS mapping")
    if luks:
        need("sd-encrypt" in _read(t / "etc/mkinitcpio.conf.d/10-dmon.conf"), "initramfs lacks sd-encrypt")
    passwd = _read(t / "etc/passwd")
    need(re.search(rf"^{re.escape(plan.user.username)}:", passwd, re.M) is not None, "user account missing")
    need((t / "home" / plan.user.username).is_dir(), "home directory missing")
    need(_read(t / "etc/hostname").strip() == plan.hostname, "hostname not set")
    need((t / "etc/systemd/system/display-manager.service").exists(), "display manager (SDDM) not enabled")
    need((t / "etc/systemd/system/multi-user.target.wants/NetworkManager.service").exists(),
         "NetworkManager not enabled")
    need("ID=dmon" in _read(t / "etc/os-release"), "os-release does not identify Dmon Linux")
    mid = _read(t / "etc/machine-id").strip()
    need(mid in ("", "uninitialized"), "machine-id was copied instead of generated on first boot")
    need((t / "usr/share/wayland-sessions/dmon.desktop").is_file(), "Dmon session entry missing")
    need((t / "usr/bin/sway").exists(), "SwayFX is not installed")
    return problems


def _read(p: Path) -> str:
    try:
        return p.read_text()
    except OSError:
        return ""


def _exists_ci(p: Path) -> bool:
    """FAT is case-insensitive; match the path ignoring case."""
    if p.exists():
        return True
    cur = Path(p.anchor)
    for part in p.parts[1:]:
        try:
            match = next((c for c in cur.iterdir() if c.name.lower() == part.lower()), None)
        except OSError:
            return False
        if match is None:
            return False
        cur = match
    return True
