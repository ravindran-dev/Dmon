//! Checks of the installed target root. Read-only.
use crate::model::InstallPlan;
use crate::storage::StoragePlan;
use crate::targetconf::Luks;
use std::fs;
use std::path::{Path, PathBuf};

fn read(path: PathBuf) -> String {
    fs::read(path).map(|d| String::from_utf8_lossy(&d).into_owned()).unwrap_or_default()
}

pub fn check(target: &Path, plan: &InstallPlan, sp: &StoragePlan, luks: &[Luks]) -> Vec<String> {
    let mut problems = Vec::new();
    let mut need = |ok: bool, problem: &str| {
        if !ok {
            problems.push(problem.to_string());
        }
    };
    let file = |path: &str| target.join(path);
    // a link counts even though what it points to is inside the target
    let present = |path: &str| file(path).symlink_metadata().is_ok();

    let fstab = read(file("etc/fstab"));
    let mounted_at = |at: &str| {
        let lines = fstab.lines().filter(|l| !l.starts_with('#') && l.split_whitespace().nth(1) == Some(at));
        lines.map(String::from).collect::<Vec<_>>()
    };
    let root = mounted_at("/");
    need(!root.is_empty(), "fstab has no / entry");
    need(root.iter().all(|l| l.starts_with("UUID=") || l.starts_with("/dev/mapper/")), "fstab / entry is not UUID-based");
    if !sp.esp_mount.is_empty() {
        need(mounted_at(&sp.esp_mount).iter().any(|l| l.starts_with("UUID=")), &format!("fstab has no UUID entry for {}", sp.esp_mount));
    }
    for image in [format!("boot/vmlinuz-{}", plan.kernel), format!("boot/initramfs-{}.img", plan.kernel)] {
        need(file(&image).is_file(), &format!("/{image} is missing"));
    }
    let grub = read(file("boot/grub/grub.cfg"));
    need(grub.contains("menuentry"), "grub.cfg has no boot entries");
    need(grub.contains("dmon-genesis"), "grub.cfg does not load the Dmon Genesis theme");
    if sp.uefi_install {
        // the second name is what 32-bit firmware loads
        let programs = if sp.removable { ["EFI/BOOT/BOOTX64.EFI", "EFI/BOOT/BOOTIA32.EFI"] } else { ["EFI/Dmon/grubx64.efi", "EFI/Dmon/grubia32.efi"] };
        let paths = programs.map(|p| format!("{}/{p}", sp.esp_mount.trim_start_matches('/')));
        need(paths.iter().any(|p| exists_in_any_case(target, p)), &format!("GRUB EFI binary missing at {}", file(&paths[0]).display()));
    }
    for l in luks {
        need(grub.contains(&format!("rd.luks.name={}={}", l.uuid, l.name)), &format!("kernel command line lacks the {} LUKS mapping", l.name));
    }
    if !luks.is_empty() {
        need(read(file("etc/mkinitcpio.conf.d/10-dmon.conf")).contains("sd-encrypt"), "initramfs lacks sd-encrypt");
    }
    let user = &plan.user.username;
    need(read(file("etc/passwd")).lines().any(|l| l.split(':').next() == Some(user)), "user account missing");
    need(file(&format!("home/{user}")).is_dir(), "home directory missing");
    need(read(file("etc/hostname")).trim() == plan.hostname, "hostname not set");
    need(present("etc/systemd/system/display-manager.service"), "display manager (SDDM) not enabled");
    need(present("etc/systemd/system/multi-user.target.wants/NetworkManager.service"), "NetworkManager not enabled");
    need(read(file("etc/os-release")).contains("ID=dmon"), "os-release does not identify Dmon Linux");
    need(["", "uninitialized"].contains(&read(file("etc/machine-id")).trim()), "machine-id was copied instead of generated on first boot");
    need(file("usr/share/wayland-sessions/dmon.desktop").is_file(), "Dmon session entry missing");
    need(file("usr/bin/sway").exists(), "SwayFX is not installed");
    problems
}

/// FAT ignores upper and lower case in names. At each step the exact name wins,
/// so boot/efi is never mistaken for a boot/EFI next to it.
fn exists_in_any_case(base: &Path, path: &str) -> bool {
    path.split('/').try_fold(base.to_path_buf(), |dir, name| {
        let exact = dir.join(name);
        if exact.exists() {
            return Some(exact);
        }
        let mut entries = fs::read_dir(dir).ok()?.flatten();
        entries.find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name)).map(|e| e.path())
    }).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boot_files_are_found_whatever_the_case() {
        let dir = tempfile::tempdir().unwrap();
        for folder in ["boot/efi/EFI/Dmon", "boot/EFI"] {
            fs::create_dir_all(dir.path().join(folder)).unwrap();
        }
        fs::write(dir.path().join("boot/efi/EFI/Dmon/grubx64.efi"), "").unwrap();
        assert!(exists_in_any_case(dir.path(), "boot/efi/EFI/Dmon/grubx64.efi"));
        assert!(exists_in_any_case(dir.path(), "boot/efi/efi/DMON/GRUBX64.EFI"));
        assert!(exists_in_any_case(dir.path(), "BOOT/efi/EFI/Dmon/grubx64.efi"));
        assert!(!exists_in_any_case(dir.path(), "boot/efi/EFI/BOOT/BOOTX64.EFI"));
    }
}
