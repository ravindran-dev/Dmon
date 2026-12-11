"""Dmon Recovery - repair an installed Dmon Linux from the live ISO (or from a
broken desktop session with --desktop).

Every action that writes asks first and says what it will change. Nothing is
repaired automatically.
"""
from __future__ import annotations

import argparse
import datetime as dt
import os
import shutil
import subprocess
import sys
import tarfile
import tempfile
from pathlib import Path

MNT = Path(os.environ.get("DMON_RECOVERY_MNT", "/mnt/dmon-recovery"))
LIME, RED, DIM, BOLD, OFF = "\033[38;2;184;245;61m", "\033[38;2;255;92;122m", "\033[2m", "\033[1m", "\033[0m"
if not sys.stdout.isatty():
    LIME = RED = DIM = BOLD = OFF = ""


def sh(cmd: list[str], check: bool = False, **kw) -> subprocess.CompletedProcess:
    print(f"{DIM}$ {' '.join(cmd)}{OFF}")
    return subprocess.run(cmd, check=check, **kw)


def ask(q: str, default: str = "") -> str:
    try:
        v = input(f"{LIME}?{OFF} {q}{f' [{default}]' if default else ''}: ").strip()
    except EOFError:
        raise SystemExit(0)
    return v or default


def confirm(what: str) -> bool:
    print(f"{RED}This will {what}.{OFF}")
    return ask("type yes to continue").lower() == "yes"


def lsblk_parts() -> list[dict]:
    import json
    out = subprocess.run(["lsblk", "-J", "-o", "PATH,TYPE,FSTYPE,LABEL,SIZE,MOUNTPOINTS,PARTTYPENAME"],
                         capture_output=True, text=True)
    if out.returncode:
        return []
    res = []

    def walk(nodes):
        for n in nodes:
            if n.get("type") in ("part", "crypt", "lvm"):
                res.append(n)
            walk(n.get("children") or [])
    walk(json.loads(out.stdout).get("blockdevices", []))
    return res


def pick_partition(prompt: str, fstypes: tuple[str, ...]) -> str | None:
    parts = [p for p in lsblk_parts() if p.get("fstype") in fstypes]
    if not parts:
        print(f"{RED}no matching partitions{OFF}")
        return None
    for i, p in enumerate(parts, 1):
        mps = ",".join(m for m in (p.get("mountpoints") or []) if m)
        print(f"  {i}) {p['path']:<22} {p.get('size', ''):>7}  {p.get('fstype', '')}  {p.get('label') or ''}"
              f"  {p.get('parttypename') or ''}  {('mounted at ' + mps) if mps else ''}")
    v = ask(prompt)
    return parts[int(v) - 1]["path"] if v.isdigit() and 1 <= int(v) <= len(parts) else None


def mounted() -> bool:
    return os.path.ismount(MNT)


# ------------------------------------------------------------------ actions
def mount_system() -> None:
    if mounted():
        print(f"already mounted at {MNT}")
        return
    dev = pick_partition("installed system's root partition", ("ext4", "btrfs", "crypto_LUKS"))
    if not dev:
        return
    fstype = subprocess.run(["blkid", "-s", "TYPE", "-o", "value", dev], capture_output=True, text=True).stdout.strip()
    if fstype == "crypto_LUKS":
        sh(["cryptsetup", "open", dev, "cryptroot"])      # cryptsetup prompts on the terminal
        dev = "/dev/mapper/cryptroot"
        fstype = subprocess.run(["blkid", "-s", "TYPE", "-o", "value", dev], capture_output=True,
                                text=True).stdout.strip()
    MNT.mkdir(parents=True, exist_ok=True)
    opts = ["-o", "subvol=@"] if fstype == "btrfs" else []
    if sh(["mount", *opts, dev, str(MNT)]).returncode and opts:
        sh(["mount", dev, str(MNT)])                      # btrfs without the Dmon subvolume layout
    if not (MNT / "etc/fstab").is_file():
        print(f"{RED}{dev} does not look like an installed system (no /etc/fstab){OFF}")
        return
    # mount the rest from the system's own fstab (boot, ESP, home, subvolumes)
    sh(["mount", "--all", "--fstab", str(MNT / "etc/fstab"), "--target-prefix", str(MNT), "-o", "X-mount.mkdir"])
    osr = (MNT / "etc/os-release").read_text() if (MNT / "etc/os-release").exists() else ""
    name = next((ln.split("=", 1)[1].strip('"') for ln in osr.splitlines() if ln.startswith("PRETTY_NAME=")), "?")
    print(f"{LIME}mounted {name} at {MNT}{OFF}")


def need_mounted() -> bool:
    if not mounted():
        print("mount the installed system first (option 2)")
        return False
    return True


def chroot_shell() -> None:
    if need_mounted():
        print("Entering the installed system. Type 'exit' to come back.")
        sh(["arch-chroot", str(MNT)])


def fsck() -> None:
    dev = pick_partition("partition to check (must be unmounted)", ("ext4", "btrfs", "vfat"))
    if not dev:
        return
    if any(m for p in lsblk_parts() if p["path"] == dev for m in (p.get("mountpoints") or []) if m):
        print(f"{RED}{dev} is mounted; unmount it first (option 9){OFF}")
        return
    fstype = subprocess.run(["blkid", "-s", "TYPE", "-o", "value", dev], capture_output=True, text=True).stdout.strip()
    if fstype == "btrfs":
        sh(["btrfs", "check", "--readonly", dev])
        print("Read-only check done. Repairs (btrfs check --repair) can lose data: back up first and read "
              "/usr/share/doc/dmon/recovery.md")
        return
    sh(["fsck", "-n", dev])
    if confirm(f"repair the filesystem on {dev} (fsck -y)"):
        sh(["fsck", "-y", dev])


def network() -> None:
    sh(["ip", "-br", "address"])
    ok = sh(["ping", "-c", "2", "-W", "3", "archlinux.org"], capture_output=True).returncode == 0
    print(f"internet: {LIME + 'reachable' + OFF if ok else RED + 'unreachable' + OFF}")
    if not ok and shutil.which("nmtui") and ask("open nmtui to connect (y/n)", "y") == "y":
        sh(["nmtui"])


def repair_boot() -> None:
    if not need_mounted():
        return
    esp_dirs = [d for d in ("boot/efi", "boot") if (MNT / d / "EFI").is_dir()]
    removable = any((MNT / d / "EFI/BOOT").is_dir() and not (MNT / d / "EFI/Dmon").is_dir() for d in esp_dirs)
    print(f"ESP: {('/' + esp_dirs[0]) if esp_dirs else 'not found'}   portable layout: {removable}")
    if not confirm("rebuild the boot image (mkinitcpio -P), reinstall GRUB and regenerate grub.cfg on the "
                   "installed system"):
        return
    sh(["arch-chroot", str(MNT), "mkinitcpio", "-P"])
    if esp_dirs:
        cmd = ["grub-install", "--target=x86_64-efi", f"--efi-directory=/{esp_dirs[0]}"]
        cmd += ["--removable", "--no-nvram"] if removable else ["--bootloader-id=Dmon"]
        sh(["arch-chroot", str(MNT), *cmd])
    else:
        disk = ask("BIOS system: disk to install GRUB boot code on (e.g. /dev/sda)")
        if disk.startswith("/dev/") and confirm(f"write GRUB boot code to {disk}"):
            sh(["arch-chroot", str(MNT), "grub-install", "--target=i386-pc", disk])
    sh(["arch-chroot", str(MNT), "grub-mkconfig", "-o", "/boot/grub/grub.cfg"])


def packages() -> None:
    if not need_mounted():
        return
    sh(["arch-chroot", str(MNT), "pacman", "-Dk"])
    print("1) full system upgrade (pacman -Syu)   2) reinstall Dmon packages   3) remove a stale pacman lock")
    v = ask("choice")
    if v == "1" and confirm("upgrade every package on the installed system"):
        sh(["arch-chroot", str(MNT), "pacman", "-Syu"])
    elif v == "2":
        q = subprocess.run(["arch-chroot", str(MNT), "pacman", "-Qq"], capture_output=True, text=True).stdout
        dmon = [p for p in q.split() if p.startswith("dmon-") or p == "swayfx"]
        if dmon and confirm(f"reinstall {len(dmon)} packages ({' '.join(dmon)})"):
            sh(["arch-chroot", str(MNT), "pacman", "-S", "--noconfirm", *dmon])
    elif v == "3":
        lock = MNT / "var/lib/pacman/db.lck"
        if lock.exists() and confirm(f"delete {lock} (only if no pacman is running on that system)"):
            lock.unlink()


def reset_desktop(user: str | None = None, in_session: bool = False) -> None:
    if in_session:
        if confirm("move your Dmon desktop configuration to a backup and restore the defaults"):
            sh(["/usr/lib/dmon/dmon-seed", "--reset", "--yes"])
            print("Log out and back in to load the defaults.")
        return
    if not need_mounted():
        return
    users = [d.name for d in (MNT / "home").iterdir() if d.is_dir()] if (MNT / "home").is_dir() else []
    user = user or ask(f"user ({', '.join(users)})")
    if user not in users:
        print("unknown user")
        return
    if confirm(f"move {user}'s Dmon desktop configuration to a backup and restore the defaults"):
        sh(["arch-chroot", str(MNT), "runuser", "-u", user, "--", "/usr/lib/dmon/dmon-seed", "--reset", "--yes"])


def export_logs() -> None:
    dest = Path(ask("save the diagnostics archive to directory", "/tmp"))
    if not dest.is_dir():
        print("not a directory")
        return
    stamp = dt.datetime.now().strftime("%Y%m%d-%H%M%S")
    out = dest / f"dmon-diagnostics-{stamp}.tar.gz"
    with tempfile.TemporaryDirectory() as tmp:
        t = Path(tmp)
        cmds = {"lsblk.txt": ["lsblk", "-f"], "dmesg.txt": ["dmesg"], "ip.txt": ["ip", "address"],
                "lspci.txt": ["lspci", "-k"], "journal-live.txt": ["journalctl", "-b", "-n", "3000"]}
        if mounted() and (MNT / "var/log/journal").is_dir():
            cmds["journal-installed-lastboot.txt"] = ["journalctl", "-D", str(MNT / "var/log/journal"), "-b", "-1",
                                                      "-n", "5000"]
        for name, cmd in cmds.items():
            if shutil.which(cmd[0]):
                (t / name).write_text(subprocess.run(cmd, capture_output=True, text=True).stdout)
        for logdir in (Path("/var/log/dmon-installer"), MNT / "var/log/dmon-installer"):
            if logdir.is_dir():
                shutil.copytree(logdir, t / logdir.as_posix().strip("/").replace("/", "_"), dirs_exist_ok=True)
        with tarfile.open(out, "w:gz") as tar:
            tar.add(tmp, arcname=f"dmon-diagnostics-{stamp}")
    os.chmod(out, 0o600)
    print(f"{LIME}saved {out}{OFF}\nIt contains system logs (hostnames, device names, maybe usernames); "
          "review it before sharing.")


def unmount() -> None:
    sh(["umount", "-R", str(MNT)])
    if Path("/dev/mapper/cryptroot").exists():
        sh(["cryptsetup", "close", "cryptroot"])


MENU = [("Terminal (shell in the live system)", lambda: sh([os.environ.get("SHELL", "/bin/bash")])),
        ("Mount an installed Dmon system", mount_system),
        ("Enter the installed system (chroot)", chroot_shell),
        ("Disks and partitions", lambda: sh(["lsblk", "-o", "NAME,SIZE,FSTYPE,LABEL,MOUNTPOINTS,MODEL"])),
        ("Check / repair a filesystem", fsck),
        ("Network troubleshooting", network),
        ("Repair the bootloader", repair_boot),
        ("Package recovery", packages),
        ("Reset a user's Dmon desktop", reset_desktop),
        ("Export diagnostic logs", export_logs),
        ("Unmount the installed system", unmount)]


def desktop_menu() -> int:
    """From the Dmon fallback session: user-level repairs only."""
    state = Path(os.environ.get("XDG_STATE_HOME") or Path.home() / ".local/state") / "dmon"
    print(f"{BOLD}Dmon desktop repair{OFF}")
    val = state / "validate.log"
    if val.exists():
        print(f"Sway config errors ({val}):")
        print(val.read_text()[-2000:])
    print("1) reset my Dmon desktop configuration to the defaults   2) run dmon doctor   3) quit")
    v = ask("choice", "3")
    if v == "1":
        reset_desktop(in_session=True)
    elif v == "2":
        sh(["dmon", "doctor"])
    return 0


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(prog="dmon-recovery", description="Dmon Linux recovery tools")
    ap.add_argument("--desktop", action="store_true", help="user-level desktop repair (no root)")
    a = ap.parse_args(argv)
    if a.desktop:
        return desktop_menu()
    if os.geteuid() != 0:
        print("dmon-recovery needs root (sudo dmon-recovery), or use --desktop for desktop repairs")
        return 1
    print(f"\n{LIME}{BOLD}  Dmon Recovery{OFF}  {DIM}nothing changes without your confirmation{OFF}")
    while True:
        print(f"\n{BOLD}{'mounted: ' + str(MNT) if mounted() else 'no system mounted'}{OFF}")
        for i, (label, _) in enumerate(MENU, 1):
            print(f"  {i:>2}) {label}")
        print("   0) Quit (reboot with: systemctl reboot)")
        v = ask("choice")
        if v == "0":
            return 0
        if v.isdigit() and 1 <= int(v) <= len(MENU):
            try:
                MENU[int(v) - 1][1]()
            except KeyboardInterrupt:
                print()
            except (OSError, subprocess.SubprocessError) as e:
                print(f"{RED}{e}{OFF}")
