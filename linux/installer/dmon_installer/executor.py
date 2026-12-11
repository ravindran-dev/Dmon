"""Install executor: performs a validated plan against its explicit target.

Safety rules enforced here (spec sections 11-17):
  * nothing runs unless the plan validates and the user confirmed it;
  * the target disk's identity and partition table are re-read and compared
    to what was reviewed immediately before the first destructive command;
  * commands are argument lists, never shell strings;
  * passwords reach cryptsetup / chpasswd on stdin only, and are redacted
    from every log line;
  * all configuration is written below the target root (or run through
    arch-chroot), never into the live system;
  * the live system's machine-id, keyring, SSH keys, users and network
    secrets are not copied (pacstrap -G; no NetworkManager connections).
"""
from __future__ import annotations

import datetime as dt
import json
import logging
import os
import re
import shutil
import subprocess
import tempfile
import time
from dataclasses import dataclass, field
from pathlib import Path
from typing import Callable

from . import hardware, packages, targetconf, validate
from .model import Disk, InstallPlan, Secrets
from .storage import StoragePlan

log = logging.getLogger("dmon-installer")
TARGET = Path(os.environ.get("DMON_TARGET", "/mnt/dmon"))
LOG_DIR = Path(os.environ.get("DMON_INSTALL_LOG_DIR", "/var/log/dmon-installer"))
OFFLINE_REPO = Path("/opt/dmon/repo")          # on the Full ISO
LIVE_PACMAN_CONF = Path("/etc/dmon/installer/pacman-online.conf")
OFFLINE_PACMAN_CONF = Path("/etc/dmon/installer/pacman-offline.conf")


class InstallError(RuntimeError):
    pass


class Redactor(logging.Filter):
    def __init__(self, secrets: Secrets):
        super().__init__()
        self.secrets = secrets

    def filter(self, record: logging.LogRecord) -> bool:
        msg = record.getMessage()
        for s in self.secrets.values():
            msg = msg.replace(s, "********")
        record.msg, record.args = msg, ()
        return True


@dataclass
class Runner:
    """Runs commands for real. Every command is logged; stdin never is."""
    dry_run: bool = False
    history: list[list[str]] = field(default_factory=list)

    def run(self, cmd: list[str], *, input: str | None = None, check: bool = True,
            capture: bool = False, timeout: float | None = None) -> subprocess.CompletedProcess:
        assert all(isinstance(c, str) for c in cmd), cmd
        self.history.append(list(cmd))
        log.info("$ %s%s", " ".join(cmd), "   [stdin: hidden]" if input is not None else "")
        if self.dry_run:
            return subprocess.CompletedProcess(cmd, 0, "", "")
        proc = subprocess.run(cmd, input=input, text=True, capture_output=True, timeout=timeout)
        for line in (proc.stdout or "").splitlines()[-40:]:
            log.debug("  | %s", line)
        if proc.returncode and check:
            tail = (proc.stderr or proc.stdout or "").strip().splitlines()[-8:]
            raise InstallError(f"{cmd[0]} failed ({proc.returncode}): " + " / ".join(tail))
        return proc

    def chroot(self, target: Path, cmd: list[str], **kw) -> subprocess.CompletedProcess:
        return self.run(["arch-chroot", str(target), *cmd], **kw)

    def write(self, path: Path, text: str, mode: int = 0o644) -> None:
        log.info("write %s (%d bytes)", path, len(text))
        self.history.append(["write", str(path)])
        if self.dry_run:
            return
        path.parent.mkdir(parents=True, exist_ok=True)
        tmp = path.with_name(f".{path.name}.dmon-tmp")
        tmp.write_text(text)
        tmp.chmod(mode)
        os.replace(tmp, path)

    def read(self, path: Path, default: str = "") -> str:
        try:
            return path.read_text()
        except OSError:
            return default


def in_live_environment() -> bool:
    """True only when booted from the Dmon ISO (archiso mounts + our marker)."""
    return Path("/run/archiso/bootmnt").is_dir() and Path("/etc/dmon/live").is_file()


def partition_path(disk: str, number: int) -> str:
    return f"{disk}p{number}" if disk[-1].isdigit() else f"{disk}{number}"


ProgressFn = Callable[[int, int, str], None]


class Executor:
    def __init__(self, plan: InstallPlan, storage: StoragePlan, secrets: Secrets, hw: hardware.Hardware,
                 runner: Runner | None = None, target: Path = TARGET,
                 progress: ProgressFn | None = None):
        if not storage.ok:
            raise InstallError("refusing to run an invalid storage plan: " + "; ".join(storage.errors))
        self.plan, self.sp, self.secrets, self.hw = plan, storage, secrets, hw
        self.r = runner or Runner()
        self.t = target
        self.progress = progress or (lambda i, n, msg: None)
        self.dev: dict[str, str] = {}        # role -> block device (after LUKS: the mapper)
        self.raw: dict[str, str] = {}        # role -> partition device
        self.luks: list[tuple[str, str, str]] = []   # (role, uuid, mapper name)
        self.packages: list[str] = []
        self.install_conf: Path | None = None
        self.mounted_target = False
        self.active_swaps: list[str] = []
        self.started = dt.datetime.now()

    # ------------------------------------------------------------ steps
    def steps(self) -> list[tuple[str, Callable[[], None]]]:
        return [
            ("Checking the target disk", self.preflight),
            ("Checking package availability", self.check_packages),
            ("Backing up the partition table", self.backup_table),
            ("Partitioning", self.partition),
            ("Setting up encryption", self.encrypt),
            ("Creating filesystems", self.mkfs),
            ("Mounting the target", self.mount),
            ("Installing packages", self.pacstrap),
            ("Writing fstab", self.fstab),
            ("Configuring the system", self.configure),
            ("Creating the user account", self.users),
            ("Configuring package updates", self.pacman_config),
            ("Building the boot image", self.initramfs),
            ("Installing the bootloader", self.bootloader),
            ("Preparing and checking the installed system", self.check_target),
            ("Finishing", self.finish),
        ]

    def run(self) -> None:
        steps = self.steps()
        try:
            for i, (title, fn) in enumerate(steps, 1):
                self.progress(i, len(steps), title)
                log.info("== [%d/%d] %s", i, len(steps), title)
                fn()
        finally:
            self.unmount()

    # ------------------------------------------------------------ 1 preflight
    def preflight(self) -> None:
        if not self.sp.disk.is_image and not self.r.dry_run and not in_live_environment():
            # Development/host safety: an installed system (e.g. the developer's
            # laptop) can only ever install into disk image files.
            raise InstallError("real disks can only be installed to from the Dmon live environment; "
                               "on an installed system use a disk image (--image) or --dry-run")
        if not self.r.dry_run and os.geteuid() != 0:
            raise InstallError("the installer must run as root")
        for tool in ("sfdisk", "pacstrap", "arch-chroot", "genfstab", "mkfs.ext4", "mkfs.fat", "lsblk"):
            if not self.r.dry_run and not shutil.which(tool):
                raise InstallError(f"missing tool: {tool}")
        self.verify_disk()
        if not self.r.dry_run and self.t.exists() and os.path.ismount(self.t):
            raise InstallError(f"{self.t} is already mounted; unmount it first")
        errors = targetconf.validate_identity(self.plan)
        if errors:
            raise InstallError("; ".join(errors))
        if not self.secrets.user:
            raise InstallError("a user password is required")
        if self.plan.root_password and not self.secrets.root:
            raise InstallError("a root password was selected but not supplied")
        if not self.plan.root_password and not self.plan.user.admin:
            raise InstallError("with the root account locked, the user must be an administrator")
        if any(op.encrypt for op in self.sp.formats()) and not self.secrets.luks:
            raise InstallError("an encryption passphrase is required")
        if any(not isinstance(s, str) or any(ch in s for ch in ("\r", "\n", "\0"))
               for s in self.secrets.values()):
            raise InstallError("passwords and passphrases must be text without line breaks or NUL bytes")
        self.packages = packages.select(self.plan, cpu_vendor=self.hw.cpu_vendor, gpu_vendors=self.hw.gpu_vendors,
                                        firmware=self.hw.firmware, bluetooth=self.hw.bluetooth,
                                        laptop=self.hw.battery)

    def verify_disk(self) -> None:
        """Re-read the disk and compare with what the user reviewed."""
        planned = self.sp.disk
        if self.r.dry_run:
            return
        if planned.is_image:
            current = hardware.read_image(planned.path)
        else:
            current = next((d for d in hardware.list_disks() if d.path == planned.path), None)
        if current is None:
            raise InstallError(f"{planned.path} has disappeared")
        if current.identity() != self.plan.disk_identity:
            raise InstallError(f"{planned.path} is not the disk that was reviewed (identity changed)")
        if current.live_medium:
            raise InstallError(f"{planned.path} holds the live system")
        if current.mounted():
            raise InstallError(f"{planned.path} has mounted filesystems: {current.mounted()}")
        layout = lambda d: [(p.number, p.start, p.size) for p in d.partitions]  # noqa: E731
        if (current.ptuuid, layout(current)) != (planned.ptuuid, layout(planned)):
            raise InstallError(f"the partition table of {planned.path} changed since it was reviewed")

    # ------------------------------------------------------------ 2 backup
    def backup_table(self) -> None:
        d = self.sp.disk
        if not d.pttype:
            log.info("no partition table to back up")
            return
        stamp = self.started.strftime("%Y%m%d-%H%M%S")
        name = Path(d.path).name
        out = LOG_DIR / f"ptable-{name}-{stamp}.sfdisk"
        proc = self.r.run(["sfdisk", "--dump", d.path], capture=True)
        self.r.write(out, proc.stdout or "", 0o600)
        log.info("partition table backup: %s (restore: sfdisk %s < %s). This is NOT a backup of files.",
                 out, d.path, out)
        self.table_backup = out

    # ------------------------------------------------------------ 3 partition
    def partition(self) -> None:
        d = self.sp.disk
        self.verify_disk()
        if not self.sp.creates():
            log.info("no new partitions")
        else:
            args = ["sfdisk", "--lock", "--wipe-partitions", "always"]
            if not self.sp.new_table:
                args.append("--append")
            else:
                args += ["--wipe", "always"]
            if d.is_image:
                args.append("--no-reread")
            self.r.run([*args, d.path], input=self.sp.sfdisk_script())
            if not d.is_image:
                self.r.run(["partx", "-u", d.path], check=False)
                self.r.run(["udevadm", "settle", "--timeout=30"], check=False)
        for op in self.sp.ops:
            if op.action == "keep" and not op.mountpoint:
                continue
            path = op.path if op.action != "create" else partition_path(d.path, op.number)
            self.raw[op.role] = path
            self.dev[op.role] = path
        if not self.r.dry_run and not d.is_image:
            for role, path in self.raw.items():
                for _ in range(20):
                    if Path(path).exists():
                        break
                    time.sleep(0.25)
                else:
                    raise InstallError(f"{path} ({role}) did not appear after partitioning")

    # ------------------------------------------------------------ 4 encrypt
    def encrypt(self) -> None:
        enc = [o for o in self.sp.ops if o.encrypt and o.action in ("create", "format")]
        if not enc:
            log.info("no encryption")
            return
        if not self.secrets.luks:
            raise InstallError("an encryption passphrase is required")
        for op in enc:
            raw = self.raw[op.role]
            name = "cryptroot" if op.role == "root" else f"crypt{op.role}"
            self.r.run(["cryptsetup", "luksFormat", "--type", "luks2", "--batch-mode", "--key-file=-", raw],
                       input=self.secrets.luks)
            uuid = self.blkid(raw, "UUID")
            self.r.run(["cryptsetup", "open", "--key-file=-", raw, name], input=self.secrets.luks)
            self.luks.append((op.role, uuid, name))
            self.dev[op.role] = f"/dev/mapper/{name}"

    def blkid(self, dev: str, tag: str) -> str:
        if self.r.dry_run:
            return f"<{tag.lower()}-of-{Path(dev).name}>"
        out = self.r.run(["blkid", "-s", tag, "-o", "value", dev], capture=True)
        value = (out.stdout or "").strip()
        if not value:
            raise InstallError(f"could not read {tag} of {dev}")
        return value

    # ------------------------------------------------------------ 5 mkfs
    def mkfs(self) -> None:
        for op in self.sp.formats():
            dev = self.dev[op.role]
            if op.fstype == "vfat":
                self.r.run(["mkfs.fat", "-F", "32", "-n", "DMON-EFI", dev])
            elif op.fstype == "ext4":
                self.r.run(["mkfs.ext4", "-F", "-L", f"dmon-{op.role}", dev])
            elif op.fstype == "btrfs":
                self.r.run(["mkfs.btrfs", "-f", "-L", f"dmon-{op.role}", dev])
            elif op.fstype == "swap":
                self.r.run(["mkswap", "-L", "dmon-swap", dev])

    # ------------------------------------------------------------ 6 mount
    def mount(self) -> None:
        t = self.t
        root = self.dev["root"]
        self.r.run(["mkdir", "-p", str(t)])
        btrfs = self.sp.btrfs_subvols and self.sp.by_role("root").fstype == "btrfs"
        if btrfs:
            self.r.run(["mount", root, str(t)])
            self.mounted_target = True
            for sub, _ in self.sp.btrfs_subvols:
                self.r.run(["btrfs", "subvolume", "create", str(t / sub)])
            self.r.run(["umount", str(t)])
            self.mounted_target = False
            opts = f"noatime,compress={self.plan.btrfs_compress}" if self.plan.btrfs_compress else "noatime"
            self.r.run(["mount", "-o", f"subvol=@,{opts}", root, str(t)])
            self.mounted_target = True
            for sub, mp in self.sp.btrfs_subvols:
                if sub == "@":
                    continue
                self.r.run(["mkdir", "-p", str(t / mp.lstrip("/"))])
                sub_opts = "noatime" if sub == "@swap" else opts
                self.r.run(["mount", "-o", f"subvol={sub},{sub_opts}", root, str(t / mp.lstrip("/"))])
        else:
            self.r.run(["mount", root, str(t)])
            self.mounted_target = True
        # parents before children: /boot before /boot/efi
        for op in sorted(self.sp.ops, key=lambda o: o.mountpoint.count("/")):
            if op.role == "root" or not op.mountpoint or op.mountpoint == "swap":
                continue
            target = t / op.mountpoint.lstrip("/")
            self.r.run(["mkdir", "-p", str(target)])
            args = ["mount"]
            if op.fstype == "vfat":
                args += ["-o", "umask=0077"]
            self.r.run([*args, self.dev[op.role], str(target)])
        for op in self.sp.ops:
            if op.mountpoint == "swap":
                device = self.dev[op.role]
                if self.r.run(["swapon", device], check=False).returncode == 0:
                    self.active_swaps.append(device)

    # ------------------------------------------------------------ 7 pacstrap
    def pacman_conf_for_install(self) -> Path:
        source = self.plan.install_source
        if source == "auto":
            source = "offline" if (OFFLINE_REPO / "offline").is_dir() else "online"
        conf = OFFLINE_PACMAN_CONF if source == "offline" else LIVE_PACMAN_CONF
        if not self.r.dry_run and not conf.is_file():
            raise InstallError(f"installer pacman config {conf} is missing (is this the Dmon live ISO?)")
        if source == "online" and not self.r.dry_run and not hardware.internet_ok():
            raise InstallError("no internet connection, and this ISO has no offline package repository")
        log.info("package source: %s (%s)", source, conf)
        return conf

    def check_packages(self) -> None:
        self.install_conf = self.pacman_conf_for_install()
        if not self.r.dry_run:
            # Use an empty database so a package installed on the live image
            # cannot hide a missing target dependency.
            with tempfile.TemporaryDirectory(prefix="dmon-package-check-") as db:
                args = ["pacman", "--config", str(self.install_conf), "--dbpath", db]
                self.r.run([*args, "-Sy", "--noconfirm"])
                self.r.run([*args, "-Sp", "--print-format", "%n", *self.packages])

    def pacstrap(self) -> None:
        if self.install_conf is None:
            raise InstallError("package availability was not checked")
        # -G: do not copy the live keyring (it holds the live system's local key)
        self.r.run(["pacstrap", "-C", str(self.install_conf), "-G", str(self.t), *self.packages])

    # ------------------------------------------------------------ 8 fstab
    def fstab(self) -> None:
        proc = self.r.run(["genfstab", "-U", str(self.t)], capture=True)
        text = proc.stdout or ""
        if self.plan.swap == "file":
            path = "/swap/swapfile" if self.plan.filesystem == "btrfs" else "/swapfile"
            text += f"\n{path}\tnone\tswap\tdefaults\t0 0\n"
        fstab = self.t / "etc/fstab"
        self.r.write(fstab, self.r.read(fstab) + "\n# Written by the Dmon installer (UUID-based)\n" + text)

    # ------------------------------------------------------------ 9 configure
    def configure(self) -> None:
        t, p = self.t, self.plan
        errs = targetconf.validate_identity(p)
        if errs:
            raise InstallError("; ".join(errs))
        self.r.run(["ln", "-sf", f"/usr/share/zoneinfo/{p.timezone}", str(t / "etc/localtime")])
        self.r.chroot(t, ["hwclock", "--systohc"], check=False)
        locales = sorted({p.language, "en_US.UTF-8"})
        self.r.write(t / "etc/locale.gen", targetconf.locale_gen(self.r.read(t / "etc/locale.gen"), locales))
        self.r.chroot(t, ["locale-gen"])
        self.r.write(t / "etc/locale.conf", f"LANG={p.language}\n")
        self.r.write(t / "etc/vconsole.conf", f"KEYMAP={p.keyboard}\n")
        self.r.write(t / "etc/X11/xorg.conf.d/00-keyboard.conf", targetconf.xorg_keyboard(p.xkb_layout))
        self.r.write(t / "etc/dmon/sway.d/20-keyboard.conf", targetconf.sway_keyboard(p.xkb_layout))
        self.r.write(t / "etc/hostname", p.hostname + "\n")
        self.r.write(t / "etc/hosts", targetconf.hosts(p.hostname))
        self.r.write(t / "etc/sddm.conf.d/10-dmon.conf", targetconf.sddm_conf())
        self.r.write(t / "etc/plymouth/plymouthd.conf", targetconf.plymouth_conf())
        if p.swap == "zram":
            self.r.write(t / "etc/systemd/zram-generator.conf", targetconf.zram_conf())
        elif p.swap == "file":
            if p.filesystem == "btrfs":
                self.r.chroot(t, ["btrfs", "filesystem", "mkswapfile", "--size", f"{p.swap_file_gib}g",
                                  "/swap/swapfile"])
            else:
                self.r.chroot(t, ["mkswap", "--file", "/swapfile", "--size", f"{p.swap_file_gib}G"])
        services = ["NetworkManager.service", "sddm.service", "systemd-timesyncd.service",
                    "power-profiles-daemon.service"]
        if self.hw.bluetooth:
            services.append("bluetooth.service")
        if not self.sp.disk.rotational:
            services.append("fstrim.timer")
        self.r.chroot(t, ["systemctl", "enable", *services])
        self.r.chroot(t, ["systemctl", "--global", "enable", "pipewire.socket", "pipewire-pulse.socket",
                          "wireplumber.service"], check=False)

    # ------------------------------------------------------------ 10 users
    def users(self) -> None:
        t, u = self.t, self.plan.user
        if not self.secrets.user:
            raise InstallError("a user password is required")
        groups = "wheel" if u.admin else ""
        cmd = ["useradd", "-m", "-s", "/bin/bash"]
        if groups:
            cmd += ["-G", groups]
        if u.full_name:
            cmd += ["-c", u.full_name]
        self.r.chroot(t, [*cmd, u.username])
        self.r.chroot(t, ["chpasswd"], input=f"{u.username}:{self.secrets.user}\n")
        if self.plan.root_password and self.secrets.root:
            self.r.chroot(t, ["chpasswd"], input=f"root:{self.secrets.root}\n")
        else:
            self.r.chroot(t, ["passwd", "-l", "root"])
        if u.admin:
            sud = t / "etc/sudoers.d/10-dmon-wheel"
            self.r.write(sud, targetconf.sudoers_wheel(), 0o440)
            self.r.chroot(t, ["visudo", "-cf", "/etc/sudoers.d/10-dmon-wheel"])
        if not self.plan.root_password and not u.admin:
            raise InstallError("with the root account locked, the user must be an administrator")

    # ------------------------------------------------------------ 11 pacman
    def pacman_config(self) -> None:
        t = self.t
        conf = t / "etc/pacman.conf"
        text = self.r.read(conf)
        if packages.needs_multilib(self.packages):
            text = targetconf.pacman_enable_multilib(text)
        mirror = self.r.read(t / "etc/pacman.d/dmon-mirrorlist")
        if targetconf.mirrorlist_has_server(mirror) or self.r.dry_run:
            text = targetconf.pacman_dmon_section(text)
        else:
            log.warning("no Dmon repository server is configured; the [dmon] repository is not enabled. "
                        "Arch packages update normally; see /usr/share/doc/dmon/repository.md")
        self.r.write(conf, text)
        self.r.chroot(t, ["pacman-key", "--init"])
        self.r.chroot(t, ["pacman-key", "--populate", "archlinux", "dmon"])

    # ------------------------------------------------------------ 12 initramfs
    def initramfs(self) -> None:
        enc = bool(self.luks)
        self.r.write(self.t / "etc/mkinitcpio.conf.d/10-dmon.conf",
                     targetconf.mkinitcpio_dropin(encrypt=enc, portable=self.sp.removable))
        self.r.chroot(self.t, ["mkinitcpio", "-P"])

    # ------------------------------------------------------------ 13 bootloader
    def bootloader(self) -> None:
        t = self.t
        nvidia = any(pk.startswith("nvidia-open") for pk in self.packages)
        luks = [(uuid, name) for _, uuid, name in self.luks]
        cmdline = targetconf.kernel_cmdline(luks=luks, btrfs=self.plan.filesystem == "btrfs", nvidia=nvidia,
                                            console=self.plan.kernel_console)
        # GRUB reads its theme from /boot, which stays readable even with an encrypted root.
        self.r.run(["mkdir", "-p", str(t / "boot/grub/themes")])
        self.r.run(["cp", "-r", "--", str(t / "usr/share/grub/themes/dmon-genesis"), str(t / "boot/grub/themes/")])
        theme = "/boot/grub/themes/dmon-genesis/theme.txt"
        grub_default = t / "etc/default/grub"
        self.r.write(grub_default, targetconf.edit_default_grub(
            self.r.read(grub_default), targetconf.grub_settings(cmdline, self.plan.os_prober, theme)))
        if self.sp.uefi_install:
            target = "i386-efi" if self.hw.efi_bits == 32 else "x86_64-efi"
            cmd = ["grub-install", f"--target={target}", f"--efi-directory={self.sp.esp_mount}"]
            if self.sp.removable:
                cmd += ["--removable", "--no-nvram"]
            else:
                cmd += ["--bootloader-id=Dmon"]
            self.r.chroot(t, cmd)
        if self.sp.bios_install:
            self.r.chroot(t, ["grub-install", "--target=i386-pc", self.sp.disk.path])
        self.r.chroot(t, ["grub-mkconfig", "-o", "/boot/grub/grub.cfg"])

    # ------------------------------------------------------------ 14 validate
    def check_target(self) -> None:
        if self.r.dry_run:
            return
        # Package hooks can initialize this file during pacstrap. An empty file
        # lets systemd assign a new identity while preserving installed presets.
        self.r.write(self.t / "etc/machine-id", "", 0o444)
        problems = validate.check(self.t, self.plan, self.sp, self.luks)
        for p in problems:
            log.error("target check: %s", p)
        if problems:
            raise InstallError("the installed system failed validation: " + "; ".join(problems))

    # ------------------------------------------------------------ 15 finish
    def finish(self) -> None:
        t = self.t
        dest = t / "var/log/dmon-installer"
        self.r.run(["mkdir", "-p", str(dest)])
        saved = self.plan.to_json()
        self.r.write(dest / "plan.json", saved, 0o600)
        for f in sorted(LOG_DIR.glob("*")) if LOG_DIR.is_dir() else []:
            if f.is_file():
                self.r.run(["install", "-m600", str(f), str(dest / f.name)])

    def unmount(self) -> None:
        for device in reversed(self.active_swaps):
            self.r.run(["swapoff", device], check=False)
        self.active_swaps.clear()
        if self.mounted_target:
            self.r.run(["umount", "-R", str(self.t)], check=False)
            self.mounted_target = False
        for _, _, name in reversed(self.luks):
            self.r.run(["cryptsetup", "close", name], check=False)
        self.luks.clear()


def summary_json(plan: InstallPlan, sp: StoragePlan, pkgs: list[str]) -> str:
    return json.dumps({"plan": json.loads(plan.to_json()), "storage": sp.summary(), "packages": pkgs}, indent=2)


def sanitize_for_log(text: str) -> str:
    return re.sub(r"(passw(or)?d|passphrase)=\S+", r"\1=********", text, flags=re.I)
