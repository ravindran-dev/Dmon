"""Terminal frontend for the Dmon Installer (archinstall-style menu).

Every setting is a menu entry, so the user can go back and change anything
until they choose Install. Install shows the complete review (packages,
before/after partition map, bootloader and EFI changes) and needs explicit
confirmation; wiping a disk needs its name typed out. Plain line input keeps it
working on any terminal, including a serial console.
"""
from __future__ import annotations

import getpass
import logging
import os
import sys
from pathlib import Path

from . import VERSION, executor, hardware, menu, packages, storage, targetconf
from .model import GiB, Disk, InstallPlan, Secrets, human

LIME, DIM, BOLD, RED, OFF = "\033[38;2;184;245;61m", "\033[2m", "\033[1m", "\033[38;2;255;92;122m", "\033[0m"
if not sys.stdout.isatty() or os.environ.get("NO_COLOR"):
    LIME = DIM = BOLD = RED = OFF = ""

LANGS = ["en_US.UTF-8", "en_GB.UTF-8", "en_IN.UTF-8", "de_DE.UTF-8", "fr_FR.UTF-8", "es_ES.UTF-8",
         "pt_BR.UTF-8", "it_IT.UTF-8", "ta_IN.UTF-8", "hi_IN.UTF-8", "ja_JP.UTF-8", "zh_CN.UTF-8"]
KEYMAPS = ["us", "uk", "de", "fr", "es", "it", "br-abnt2", "jp106", "dvorak"]
XKB = {"us": "us", "uk": "gb", "de": "de", "fr": "fr", "es": "es", "it": "it", "br-abnt2": "br",
       "jp106": "jp", "dvorak": "us(dvorak)"}

HELP = {
    "storage": ("free      install into existing unallocated space; every partition is kept\n"
                "portable  install onto an external SSD/USB disk with its own bootloader\n"
                "clean     erase one whole disk and install Dmon on it\n"
                "manual    choose partitions, mount points and formatting yourself"),
    "filesystem": "ext4: simple and proven.  btrfs: compression and snapshots (@, @home, @snapshots, @log, @cache).",
    "swap": "zram: compressed swap in RAM (recommended).  file: a swap file on disk.  none.",
    "encrypt": "LUKS2 full-disk encryption of / (and /home). You type the passphrase at every boot. "
               "If you lose it, the data cannot be recovered.",
    "gpu": "Mesa covers Intel, AMD and virtual GPUs. NVIDIA's own driver is offered best-effort only.",
}


def out(s: str = "") -> None:
    print(s)


def ask(prompt: str, default: str = "") -> str:
    d = f" [{default}]" if default else ""
    try:
        v = input(f"{LIME}?{OFF} {prompt}{d}: ").strip()
    except EOFError:
        raise SystemExit(1)
    return v or default


def choose(prompt: str, options: list[tuple[str, str]], default: str = "") -> str:
    out(f"\n{BOLD}{prompt}{OFF}")
    if menu.interactive():
        keys = [k for k, _ in options]
        picked = menu.select([k or "(off)" for k in keys], [(desc, DIM) for _, desc in options],
                             keys.index(default) if default in keys else 0)
        return keys[picked]
    for i, (key, desc) in enumerate(options, 1):
        mark = f"{LIME}*{OFF}" if key == default else " "
        out(f" {mark} {i:>2}) {key:<14} {DIM}{desc}{OFF}")
    while True:
        v = ask("number", str(next((i for i, (k, _) in enumerate(options, 1) if k == default), 1)))
        if v.isdigit() and 1 <= int(v) <= len(options):
            return options[int(v) - 1][0]
        out(f"{RED}enter 1-{len(options)}{OFF}")


def pause() -> None:
    """Keep a message on screen until it is read; the menu clears the screen."""
    if menu.interactive():
        ask("press Enter to continue")


def yes(prompt: str, default: bool = False) -> bool:
    v = ask(f"{prompt} (y/n)", "y" if default else "n").lower()
    return v.startswith("y")


def password(prompt: str, min_len: int = 1) -> str:
    while True:
        a = getpass.getpass(f"{LIME}?{OFF} {prompt}: ")
        if len(a) < min_len:
            out(f"{RED}at least {min_len} characters{OFF}")
            continue
        if a != getpass.getpass(f"{LIME}?{OFF} again to confirm: "):
            out(f"{RED}they do not match{OFF}")
            continue
        return a


class Wizard:
    def __init__(self, hw: hardware.Hardware, plan: InstallPlan | None = None, images: list[str] | None = None,
                 dry_run: bool = False):
        self.hw = hw
        self.plan = plan or InstallPlan()
        self.plan.firmware = hw.firmware
        self.images = images or []
        self.dry_run = dry_run
        self.secrets = Secrets()
        self._pw_user = self._pw_root = self._pw_luks = ""

    # ------------------------------------------------------------ disks
    def disks(self) -> list[Disk]:
        ds = [d for d in self.hw.disks if not d.live_medium]
        ds += [hardware.read_image(p) for p in self.images]
        return ds

    def disk(self) -> Disk | None:
        return next((d for d in self.disks() if d.path == self.plan.disk), None)

    # ------------------------------------------------------------ screens
    def welcome(self) -> None:
        out(f"\n{LIME}{BOLD}  Dmon Linux installer {VERSION}{OFF}   {DIM}Own your space.{OFF}")
        out(f"  {DIM}Based on Arch Linux. Nothing is written to any disk until you confirm the review.{OFF}\n")

    def requirements(self) -> list[str]:
        """Step 2-4: requirement checks, hardware and firmware discovery."""
        hw, notes = self.hw, []
        out(f"{BOLD}System{OFF}")
        out(f"  firmware   {hw.firmware.upper()}{f' ({hw.efi_bits}-bit)' if hw.efi_bits else ''}"
            f"{'  Secure Boot ON' if hw.secure_boot else ''}")
        out(f"  cpu        {hw.cpu_model or hw.cpu_vendor}")
        out(f"  memory     {human(hw.memory)}")
        out(f"  graphics   {', '.join(g['vendor'] + ' ' + g['id'] for g in hw.gpus) or 'none found'}")
        out(f"  {'virtual machine: ' + hw.virtual if hw.virtual else 'bare metal'}"
            f"{'  battery' if hw.battery else ''}{'  wifi' if hw.wireless else ''}"
            f"{'  bluetooth' if hw.bluetooth else ''}")
        if hw.memory and hw.memory < 2 * GiB:
            notes.append("less than 2 GiB of RAM: the desktop will be slow")
        if hw.secure_boot:
            notes.append("Secure Boot is enabled; Dmon is not signed for Secure Boot. Disable it in firmware "
                         "settings, or the installed system will not start")
        if hw.firmware == "bios":
            notes.append("legacy BIOS: only the clean and manual storage modes are available")
        if "nvidia" in hw.gpu_vendors:
            notes.append("NVIDIA GPU: Mesa (nouveau) is the default; NVIDIA's driver is best-effort on SwayFX")
        for n in notes:
            out(f"  {RED}!{OFF} {n}")
        return notes

    def menu(self) -> bool:
        """Main menu. Returns True when the user chose Install and confirmed."""
        last = 0
        while True:
            p, d = self.plan, self.disk()
            rows = [
                ("Language", p.language), ("Keyboard", f"{p.keyboard} (desktop: {p.xkb_layout})"),
                ("Internet", "connected" if self._net() else "offline"),
                ("Mirrors region", p.mirror_region or "automatic"), ("Timezone", p.timezone),
                ("Disk", d.title() if d else "not chosen"), ("Storage mode", p.storage_mode),
                ("Filesystem", p.filesystem + (f" (compress {p.btrfs_compress})" if p.filesystem == "btrfs" else "")),
                ("Encryption", "LUKS2" if p.encrypt else "off"),
                ("Swap", p.swap + (f" {p.swap_file_gib} GiB" if p.swap == "file" else "")),
                ("Hostname", p.hostname), ("User", p.user.username or "not set"),
                ("Passwords", "set" if self._pw_user else "not set"),
                ("Administrator", "yes (sudo)" if p.user.admin else "no"),
                ("Kernel", p.kernel), ("Graphics driver", p.gpu_driver), ("Profile", p.profile),
                ("Optional software", ", ".join(p.extra_packages) or "none"),
                ("Bootloader", f"GRUB{' + other OS detection' if p.os_prober else ''}"),
            ]
            entries = rows + [("Review and install", ""), ("Save plan to a file", ""), ("Quit", "")]
            n = self.pick(entries, last) + 1
            if not n:
                continue
            last = n - 1
            menu.clear()
            if n == len(rows) + 1:
                if self.review():
                    return True
                pause()
            elif n == len(rows) + 2:
                path = ask("save to", "/root/dmon-plan.json")
                Path(path).write_text(self.plan.to_json() + "\n")
                os.chmod(path, 0o600)
                out(f"saved (passwords are never saved): {path}")
                pause()
            elif n == len(rows) + 3:
                return False
            else:
                self.edit(rows[n - 1][0])
            if menu.interactive():
                menu.clear()
                self.welcome()

    def pick(self, entries: list[tuple[str, str]], last: int) -> int:
        """Show the main menu; returns the chosen row, or -1 for unusable input."""
        out(f"\n{BOLD}Dmon installation{OFF}  {DIM}(choose a setting to change it){OFF}")
        values = [(v, RED if "not" in v else LIME) for _, v in entries]
        if menu.interactive():
            return menu.select([k for k, _ in entries], values, last)
        for i, ((k, v), (_, colour)) in enumerate(zip(entries, values), 1):
            out(f"  {i:>2}) {k:<18} {colour}{v}{OFF}")
        v = ask("choice")
        return int(v) - 1 if v.isdigit() and 1 <= int(v) <= len(entries) else -1

    def _net(self) -> bool:
        if not hasattr(self, "_net_cache"):
            self._net_cache = hardware.internet_ok()
        return self._net_cache

    def edit(self, key: str) -> None:
        p = self.plan
        if key == "Language":
            p.language = choose("Language", [(x, "") for x in LANGS], p.language)
        elif key == "Keyboard":
            p.keyboard = choose("Console keyboard layout", [(x, "") for x in KEYMAPS], p.keyboard)
            p.xkb_layout = XKB.get(p.keyboard, p.keyboard)
            if os.geteuid() == 0 and not self.dry_run:
                os.system(f"loadkeys {p.keyboard} >/dev/null 2>&1")   # noqa: S605 (validated choice)
        elif key == "Internet":
            out("Connect with:  nmtui  (or the network icon on the live desktop).  Wired networks connect"
                " automatically. The Full ISO can install without internet.")
            pause()
            self.__dict__.pop("_net_cache", None)
        elif key == "Mirrors region":
            p.mirror_region = ask("country for mirror ranking (empty = automatic)", p.mirror_region)
        elif key == "Timezone":
            tz = ask("timezone (Region/City)", p.timezone)
            if Path("/usr/share/zoneinfo", tz).is_file():
                p.timezone = tz
            else:
                out(f"{RED}unknown timezone{OFF}")
                pause()
        elif key == "Disk":
            self.pick_disk()
        elif key == "Storage mode":
            out(DIM + HELP["storage"] + OFF)
            modes = [("free", "keep everything, use unallocated space"), ("portable", "external SSD / USB disk"),
                     ("clean", "erase one disk"), ("manual", "advanced")]
            p.storage_mode = choose("Storage mode", modes, p.storage_mode)
            if p.storage_mode == "free":
                self.pick_region()
            elif p.storage_mode == "manual":
                self.manual()
        elif key == "Filesystem":
            out(DIM + HELP["filesystem"] + OFF)
            p.filesystem = choose("Filesystem", [("ext4", ""), ("btrfs", "")], p.filesystem)
            if p.filesystem == "btrfs":
                p.btrfs_compress = choose("Compression", [("zstd:3", "balanced"), ("zstd:1", "fastest"),
                                                          ("", "off")], p.btrfs_compress)
            p.separate_home_gib = int(ask("separate /home partition size in GiB (0 = inside /)",
                                          str(p.separate_home_gib)) or 0)
        elif key == "Encryption":
            out(DIM + HELP["encrypt"] + OFF)
            p.encrypt = yes("encrypt the installation", p.encrypt)
            if p.encrypt:
                self._pw_luks = password("encryption passphrase", 8)
        elif key == "Swap":
            out(DIM + HELP["swap"] + OFF)
            p.swap = choose("Swap", [("zram", ""), ("file", ""), ("none", "")], p.swap)
            if p.swap == "file":
                p.swap_file_gib = int(ask("swap file size in GiB", str(p.swap_file_gib or 4)))
        elif key == "Hostname":
            p.hostname = ask("hostname", p.hostname).lower()
        elif key in ("User", "Passwords"):
            if key == "User":
                p.user.username = ask("username", p.user.username).lower()
                p.user.full_name = ask("full name (optional)", p.user.full_name)
            self._pw_user = password(f"password for {p.user.username or 'the user'}", 1)
            p.root_password = yes("set a separate root password (otherwise root is locked)", p.root_password)
            self._pw_root = password("root password", 1) if p.root_password else ""
        elif key == "Administrator":
            p.user.admin = yes("allow this user to administer the system with sudo", p.user.admin)
        elif key == "Kernel":
            p.kernel = choose("Kernel", list(packages.KERNELS.items()), p.kernel)
        elif key == "Graphics driver":
            out(DIM + HELP["gpu"] + OFF)
            opts = [("auto", f"detected: {', '.join(self.hw.gpu_vendors) or 'none'} -> Mesa")]
            opts += list(packages.GPU_DRIVERS.items())
            p.gpu_driver = choose("Graphics driver", opts, p.gpu_driver)
        elif key == "Profile":
            p.profile = choose("Desktop profile", list(packages.PROFILES.items()), p.profile)
        elif key == "Optional software":
            out("Toggle by number, empty line when done.")
            items = list(packages.OPTIONAL.items())
            while True:
                for i, (k, dsc) in enumerate(items, 1):
                    out(f"  [{'x' if k in p.extra_packages else ' '}] {i:>2}) {k:<18} {DIM}{dsc}{OFF}")
                v = ask("toggle")
                if not v:
                    break
                if v.isdigit() and 1 <= int(v) <= len(items):
                    k = items[int(v) - 1][0]
                    (p.extra_packages.remove if k in p.extra_packages else p.extra_packages.append)(k)
        elif key == "Bootloader":
            out("GRUB with the Dmon Genesis theme is used. Detecting other systems adds them to the boot menu.")
            p.os_prober = yes("add other operating systems (Windows, other Linux) to the boot menu", p.os_prober)

    def pick_disk(self) -> None:
        ds = self.disks()
        if not ds:
            out(f"{RED}no installable disks found (the live USB itself is never offered){OFF}")
            pause()
            return
        out(f"\n{BOLD}Disks{OFF} {DIM}(the live USB is not listed){OFF}")
        for i, d in enumerate(ds, 1):
            out(f"  {i}) {d.title()}  {DIM}{d.pttype or 'no partition table'}"
                f"{'  external' if d.external else ''}{OFF}")
            for part in d.partitions:
                out(f"       {part.path:<18} {human(part.size * d.sector_size) if part.size else '?':>10}  "
                    f"{part.describe()}{'  MOUNTED' if part.mountpoints else ''}")
            for f in d.free:
                out(f"       {'unallocated':<18} {human(f.size * d.sector_size):>10}")
            for h in d.holders:
                out(f"       {RED}! {h}{OFF}")
        v = ask("disk number")
        if v.isdigit() and 1 <= int(v) <= len(ds):
            d = ds[int(v) - 1]
            self.plan.disk = d.path
            self.plan.disk_identity = d.identity()
            if d.external and self.plan.storage_mode == "clean":
                out(f"{DIM}tip: for a disk you carry between computers choose the 'portable' mode{OFF}")

    def pick_region(self) -> None:
        d = self.disk()
        if not d:
            out(f"{RED}choose a disk first{OFF}")
            pause()
            return
        if not d.free:
            out(f"{RED}{d.path} has no unallocated space. Nothing will be changed. Shrink a partition with "
                f"its own operating system's tools first.{OFF}")
            pause()
            return
        opts = [(str(f.start), f"{human(f.size * d.sector_size)} at sector {f.start}") for f in d.free]
        self.plan.free_region_start = int(choose("Unallocated region", opts, str(self.plan.free_region_start)))

    def manual(self) -> None:
        from .model import ManualAssignment, parse_size
        d = self.disk()
        if not d:
            out(f"{RED}choose a disk first{OFF}")
            pause()
            return
        out(f"Manual partitioning of {d.path}. Add assignments; empty mount point when done.")
        self.plan.manual = []
        while True:
            mp = ask("mount point (/, /home, /boot, /boot/efi, swap)")
            if not mp:
                break
            src = ask("existing partition path, or 'new'", "new")
            fs = ask("filesystem (ext4, btrfs, vfat, swap)", "vfat" if "efi" in mp else "ext4")
            if src == "new":
                region = d.free[0] if d.free else None
                if region is None:
                    out(f"{RED}no unallocated space{OFF}")
                    continue
                used = sum(a.new_size for a in self.plan.manual if not a.partition)
                size = parse_size(ask("size (e.g. 1G, 40G)")) // d.sector_size
                self.plan.manual.append(ManualAssignment(mp, fs, True, "", region.start + used, size,
                                                         mp in ("/", "/home") and yes("encrypt", False)))
            else:
                fmt = yes(f"FORMAT {src} (erases it)", mp == "/")
                self.plan.manual.append(ManualAssignment(mp, fs, fmt, src, 0, 0,
                                                         fmt and mp in ("/", "/home") and yes("encrypt", False)))
        if any(a.encrypt for a in self.plan.manual) and not self._pw_luks:
            self._pw_luks = password("encryption passphrase", 8)

    # ------------------------------------------------------------ review
    def build(self) -> tuple[storage.StoragePlan | None, list[str], list[str]]:
        errs = targetconf.validate_identity(self.plan)
        d = self.disk()
        if not d:
            return None, ["choose a disk"] + errs, []
        sp = storage.plan_storage(self.plan, d, self.hw.firmware)
        errs += sp.errors
        if not self._pw_user:
            errs.append("set the user's password")
        if (self.plan.encrypt or any(a.encrypt for a in self.plan.manual)) and not self._pw_luks:
            errs.append("set the encryption passphrase")
        if not self.plan.user.admin and not self.plan.root_password:
            errs.append("with no root password, the user must be an administrator")
        try:
            pkgs = packages.select(self.plan, cpu_vendor=self.hw.cpu_vendor, gpu_vendors=self.hw.gpu_vendors,
                                   firmware=self.hw.firmware, bluetooth=self.hw.bluetooth, laptop=self.hw.battery)
        except ValueError as e:
            errs.append(str(e))
            pkgs = []
        return sp, errs, pkgs

    def review(self) -> bool:
        sp, errs, pkgs = self.build()
        out(f"\n{BOLD}Review{OFF}")
        if sp:
            out(f"{BOLD}Before{OFF}")
            out("\n".join(sp.layout_rows(after=False)) or "  (empty disk)")
            out(f"{BOLD}After{OFF}")
            out("\n".join(sp.layout_rows(after=True)))
            out("")
            out("\n".join(sp.summary()))
            for w in sp.warnings:
                out(f"  {RED}!{OFF} {w}")
            out(f"  Partition table backup: {executor.LOG_DIR}/ptable-*.sfdisk "
                f"{DIM}(restores the table, NOT your files){OFF}")
        p = self.plan
        out(f"\n  {p.hostname} · {p.user.username} · {p.language} · {p.keyboard} · {p.timezone} · {p.kernel}")
        out(f"  Packages ({len(pkgs)}): {DIM}{' '.join(pkgs)}{OFF}")
        if errs:
            out(f"\n{RED}Cannot install yet:{OFF}")
            for e in errs:
                out(f"  {RED}-{OFF} {e}")
            return False
        assert sp is not None
        if sp.new_table:
            out(f"\n{RED}{BOLD}EVERYTHING on {sp.disk.title()} will be erased.{OFF}")
            if ask(f"type the disk name {sp.disk.path!r} to confirm") != sp.disk.path:
                out("not confirmed; nothing was changed")
                return False
        elif not yes("Install Dmon Linux now", False):
            return False
        self.secrets = Secrets(self._pw_user, self._pw_root, self._pw_luks)
        return self.install(sp)

    def install(self, sp: storage.StoragePlan) -> bool:
        def progress(i: int, n: int, title: str) -> None:
            bar = "█" * (i * 24 // n) + "░" * (24 - i * 24 // n)
            out(f"{LIME}{bar}{OFF} {i}/{n} {title}")

        logging.getLogger("dmon-installer").addFilter(executor.Redactor(self.secrets))
        ex = executor.Executor(self.plan, sp, self.secrets, self.hw,
                               runner=executor.Runner(dry_run=self.dry_run), progress=progress)
        try:
            ex.run()
        except executor.InstallError as e:
            out(f"\n{RED}Installation failed:{OFF} {e}")
            out(f"Log: {executor.LOG_DIR}/install.log.  Recovery guide: /usr/share/doc/dmon/recovery.md")
            ex.unmount()
            return False
        if self.dry_run:
            out(f"\n{LIME}Dry run complete{OFF}: {len(ex.r.history)} commands planned, none executed.")
            return True
        out(f"\n{LIME}{BOLD}Dmon Linux is installed.{OFF} Remove the installation USB and reboot.")
        if sp.removable:
            out("Portable disk: select it in your computer's boot menu (often F12, F8 or Esc).")
        if yes("reboot now", False):
            os.system("systemctl reboot")   # noqa: S605
        return True
