"""Storage planning for the four installation modes. Pure: no I/O.

    plan_storage(plan, disk, firmware) -> StoragePlan  (errors -> refuse)

Mode A "free"      new partitions only inside one chosen unallocated region;
                   every existing partition is preserved, an existing ESP is
                   reused (mounted, never formatted).
Mode B "portable"  the selected external disk gets its own GPT, ESP (removable
                   EFI path) and a BIOS boot partition; the host's disks are
                   not touched.
Mode C "clean"     the selected disk is wiped and repartitioned.
Mode D "manual"    the user's own assignments, validated.

Nothing is decided by default: the disk and, for mode A, the region must be
named explicitly in the plan.
"""
from __future__ import annotations

from dataclasses import dataclass, field

from .model import (ALIGN, GPT_BIOS_BOOT, GPT_ESP, GPT_HOME, GPT_LINUX, GPT_ROOT_X86_64, GiB, MiB, Disk,
                    FreeRegion, InstallPlan, Partition, human)

ESP_NEW = 1 * GiB
BOOT_SEP = 1 * GiB
BIOS_GRUB = 1 * MiB
MIN_ROOT = {"minimal": 16 * GiB, "standard": 24 * GiB, "developer": 40 * GiB,
            "creator": 48 * GiB, "gaming": 64 * GiB}
BTRFS_SUBVOLS = (("@", "/"), ("@home", "/home"), ("@snapshots", "/.snapshots"),
                 ("@log", "/var/log"), ("@cache", "/var/cache"))
MIN_ESP_REUSE = 100 * MiB


@dataclass
class PartOp:
    action: str                 # create | format | keep
    role: str                   # esp, bios_grub, boot, root, home, swap, other
    number: int = 0             # partition number (create: assigned)
    start: int = 0              # sectors
    size: int = 0               # sectors
    type: str = ""              # GPT GUID
    name: str = ""              # GPT partition name
    fstype: str = ""            # vfat, ext4, btrfs, swap ("" = none, bios_grub)
    mountpoint: str = ""
    encrypt: bool = False
    path: str = ""              # existing partition path (keep/format)


@dataclass
class StoragePlan:
    mode: str
    disk: Disk
    new_table: bool = False             # wipe and create a new GPT
    ops: list[PartOp] = field(default_factory=list)
    esp_mount: str = ""                 # "/boot" or "/boot/efi" (UEFI)
    bios_install: bool = False          # grub i386-pc onto disk
    uefi_install: bool = False
    removable: bool = False             # grub --removable --no-nvram
    btrfs_subvols: list[tuple[str, str]] = field(default_factory=list)
    errors: list[str] = field(default_factory=list)
    warnings: list[str] = field(default_factory=list)

    @property
    def ok(self) -> bool:
        return not self.errors

    def by_role(self, role: str) -> PartOp | None:
        return next((o for o in self.ops if o.role == role), None)

    def creates(self) -> list[PartOp]:
        return [o for o in self.ops if o.action == "create"]

    def formats(self) -> list[PartOp]:
        return [o for o in self.ops if o.action in ("create", "format") and o.fstype]

    def sfdisk_script(self) -> str:
        """Input for sfdisk: a full table (new_table) or --append lines."""
        lines = []
        if self.new_table:
            lines += ["label: gpt", "unit: sectors", ""]
        for o in self.creates():
            lines.append(f'start={o.start}, size={o.size}, type={o.type}, name="{o.name}"')
        return "\n".join(lines) + "\n"

    # ---------------------------------------------------------------- review
    def summary(self) -> list[str]:
        d = self.disk
        out = [f"Disk: {d.title()}"]
        if self.new_table:
            out.append("  ALL DATA ON THIS DISK WILL BE ERASED (new GPT partition table)")
        sec = d.sector_size
        for o in sorted(self.ops, key=lambda o: o.start):
            what = {"create": "create", "format": "FORMAT", "keep": "keep"}[o.action]
            enc = " +LUKS2" if o.encrypt else ""
            loc = o.path or f"partition {o.number}"
            mp = f" -> {o.mountpoint}" if o.mountpoint else ""
            out.append(f"  [{what:^6}] {loc:<22} {human(o.size * sec):>10}  {o.fstype or o.role}{enc}{mp}")
        if self.uefi_install:
            where = "removable path EFI/BOOT/BOOTX64.EFI, no firmware boot entry" if self.removable \
                else "EFI/Dmon on the ESP + a firmware boot entry"
            out.append(f"  Bootloader: GRUB (UEFI) -> {where}")
        if self.bios_install:
            out.append(f"  Bootloader: GRUB (BIOS) -> boot code on {d.path}")
        return out

    def layout_rows(self, after: bool) -> list[str]:
        """Before/after partition map of the disk, in disk order."""
        d, sec = self.disk, self.disk.sector_size
        rows: list[tuple[int, str]] = []
        if not after or not self.new_table:
            touched = {o.path: o for o in self.ops if o.path}
            for p in d.partitions:
                tag = ""
                if after and p.path in touched:
                    o = touched[p.path]
                    if o.action == "format":
                        tag = f"  <- FORMAT as {o.fstype} {o.mountpoint}"
                    elif o.mountpoint:
                        tag = f"  <- mount at {o.mountpoint} (not formatted)"
                    else:
                        tag = "  (preserved)"
                rows.append((p.start, f"  {p.number:>3}  {human(p.size * sec):>10}  {p.describe()}{tag}"))
            for f in d.free:
                used = after and any(o.action == "create" and f.start <= o.start < f.end for o in self.ops)
                if not used:
                    rows.append((f.start, f"   --  {human(f.size * sec):>10}  unallocated"))
        if after:
            for o in self.creates():
                rows.append((o.start, f"  {o.number:>3}  {human(o.size * sec):>10}  NEW {o.fstype or o.role}"
                                      f"{' (LUKS2)' if o.encrypt else ''}  {o.mountpoint}"))
            if not self.new_table:
                for f in d.free:
                    used_end = max((o.start + o.size for o in self.creates() if f.start <= o.start < f.end),
                                   default=None)
                    if used_end is not None and f.end - used_end >= ALIGN // sec:
                        rows.append((used_end, f"   --  {human((f.end - used_end) * sec):>10}  unallocated"))
        return [r for _, r in sorted(rows)]


def _align(n: int, sec: int) -> int:
    a = ALIGN // sec
    return -(-n // a) * a


def _carve(sp: StoragePlan, region: FreeRegion, specs: list[tuple], next_num: int) -> int:
    """Lay out (role, bytes|None, type, name, fstype, mount, encrypt) inside region; None = rest."""
    sec = sp.disk.sector_size
    cursor = region.start
    fixed = sum(s[1] for s in specs if s[1])
    for role, size, ptype, name, fstype, mount, enc in specs:
        if size is None:
            sectors = (region.end - cursor) // (ALIGN // sec) * (ALIGN // sec)
            if role == "root":
                # leave room for a home partition that follows the root
                rest = sum(s[1] for s in specs[specs.index((role, size, ptype, name, fstype, mount, enc)) + 1:]
                           if s[1])
                sectors -= _align(rest // sec, sec)
        else:
            sectors = _align(size // sec, sec)
        if sectors <= 0 or cursor + sectors > region.end:
            sp.errors.append(f"not enough space in the selected region for {role} "
                             f"(needs {human(fixed)} plus the root filesystem)")
            return next_num
        sp.ops.append(PartOp("create", role, next_num, cursor, sectors, ptype, name, fstype, mount, enc))
        cursor += sectors
        next_num += 1
    return next_num


def _common_checks(sp: StoragePlan, disk: Disk, destructive_whole_disk: bool) -> None:
    if disk.live_medium:
        sp.errors.append(f"{disk.path} holds the running Dmon live system; choose another disk")
    if disk.readonly:
        sp.errors.append(f"{disk.path} is read-only")
    mounted = disk.mounted()
    if mounted:
        sp.errors.append(f"{disk.path} has mounted filesystems ({', '.join(mounted)}); unmount them first")
    if disk.partitions and any(p.size == 0 for p in disk.partitions):
        sp.errors.append(f"partition geometry of {disk.path} could not be read (run the installer as root)")
    if disk.holders:
        if destructive_whole_disk:
            sp.warnings.append("this disk contains complex storage that will be destroyed: " + "; ".join(disk.holders))
        else:
            sp.warnings.append("complex storage on this disk is left untouched: " + "; ".join(disk.holders))


def _root_specs(plan: InstallPlan) -> list[tuple]:
    specs = [("root", None, GPT_ROOT_X86_64, "Dmon root", plan.filesystem, "/", plan.encrypt)]
    if plan.separate_home_gib:
        specs.append(("home", plan.separate_home_gib * GiB, GPT_HOME, "Dmon home", plan.filesystem, "/home",
                      plan.encrypt))
    return specs


def _min_bytes(plan: InstallPlan) -> int:
    return MIN_ROOT.get(plan.profile, MIN_ROOT["standard"]) + plan.separate_home_gib * GiB + \
        (plan.swap_file_gib * GiB if plan.swap == "file" else 0)


def plan_storage(plan: InstallPlan, disk: Disk, firmware: str) -> StoragePlan:
    sp = StoragePlan(mode=plan.storage_mode, disk=disk)
    sec = disk.sector_size
    if plan.disk != disk.path:
        sp.errors.append("the plan names a different disk than the one being planned")
        return sp
    if plan.filesystem not in ("ext4", "btrfs"):
        sp.errors.append(f"unsupported filesystem {plan.filesystem!r} (ext4 or btrfs)")
    if plan.filesystem == "btrfs":
        sp.btrfs_subvols = list(BTRFS_SUBVOLS)
        if plan.separate_home_gib:
            sp.btrfs_subvols = [s for s in sp.btrfs_subvols if s[0] != "@home"]
    mode = plan.storage_mode

    if mode in ("clean", "portable"):
        _common_checks(sp, disk, destructive_whole_disk=True)
        sp.new_table = True
        total = disk.size // sec
        region = FreeRegion(start=2048 * 512 // sec, size=0)
        region.size = (total - 34 - region.start) // (ALIGN // sec) * (ALIGN // sec)
        if region.size * sec < _min_bytes(plan) + ESP_NEW + BIOS_GRUB:
            sp.errors.append(f"{disk.path} is too small: {human(disk.size)}; the {plan.profile} profile needs "
                             f"at least {human(_min_bytes(plan) + ESP_NEW)}")
            return sp
        specs: list[tuple] = []
        if mode == "portable":
            if not disk.external:
                sp.warnings.append(f"{disk.path} is not reported as USB/removable; portable mode still only "
                                   "writes to this disk")
            sp.removable = True
            sp.uefi_install = True
            sp.bios_install = True
            specs.append(("bios_grub", BIOS_GRUB, GPT_BIOS_BOOT, "BIOS boot", "", "", False))
            specs.append(("esp", ESP_NEW, GPT_ESP, "EFI system", "vfat", "/boot", False))
            sp.esp_mount = "/boot"
        elif firmware == "uefi":
            sp.uefi_install = True
            specs.append(("esp", ESP_NEW, GPT_ESP, "EFI system", "vfat", "/boot", False))
            sp.esp_mount = "/boot"
        else:
            sp.bios_install = True
            specs.append(("bios_grub", BIOS_GRUB, GPT_BIOS_BOOT, "BIOS boot", "", "", False))
            if plan.encrypt:
                specs.append(("boot", BOOT_SEP, GPT_LINUX, "Dmon boot", "ext4", "/boot", False))
        specs += _root_specs(plan)
        _carve(sp, region, specs, 1)
        return _finish(sp, plan)

    if mode == "free":
        _common_checks(sp, disk, destructive_whole_disk=False)
        if firmware != "uefi":
            sp.errors.append("installing into free space is supported on UEFI systems only in this release")
        if disk.pttype != "gpt":
            sp.errors.append(f"{disk.path} has a {disk.pttype or 'missing'} partition table; free-space "
                             "installation needs GPT (partitions are never converted or moved)")
        region = next((f for f in disk.free if f.start == plan.free_region_start), None)
        if region is None:
            sp.errors.append("choose one of the disk's unallocated regions (none was selected, or it changed)")
        if sp.errors:
            return sp
        assert region is not None
        sp.uefi_install = True
        esps = [p for p in disk.partitions if p.is_esp]
        specs = []
        usable = [p for p in esps if p.size * sec >= MIN_ESP_REUSE and p.fstype in ("vfat", "")]
        if usable:
            esp = usable[0]
            sp.ops.append(PartOp("keep", "esp", esp.number, esp.start, esp.size, esp.type, esp.partlabel,
                                 "vfat", "/boot/efi", False, esp.path))
            sp.esp_mount = "/boot/efi"
            sp.warnings.append(f"the existing EFI partition {esp.path} is reused (not formatted); GRUB adds "
                               "EFI/Dmon next to the other systems' boot files")
            if plan.encrypt:
                specs.append(("boot", BOOT_SEP, GPT_LINUX, "Dmon boot", "ext4", "/boot", False))
        else:
            if esps:
                sp.warnings.append("the existing EFI partition is too small or not FAT; Dmon creates its own")
            specs.append(("esp", ESP_NEW, GPT_ESP, "Dmon EFI", "vfat", "/boot", False))
            sp.esp_mount = "/boot"
        specs += _root_specs(plan)
        need = _min_bytes(plan) + sum(s[1] for s in specs if s[1])
        if region.size * sec < need:
            sp.errors.append(f"the selected region is {human(region.size * sec)}; this installation needs at "
                             f"least {human(need)} of contiguous free space. Nothing has been changed. Free up "
                             "space with the other system's own tools (e.g. Windows Disk Management) first.")
            return sp
        next_num = max((p.number for p in disk.partitions), default=0) + 1
        if disk.pttype == "gpt" and next_num > 128:
            sp.errors.append("the GPT has no free partition entries")
            return sp
        _carve(sp, region, specs, next_num)
        for p in disk.partitions:
            if not any(o.path == p.path for o in sp.ops):
                sp.ops.append(PartOp("keep", "other", p.number, p.start, p.size, p.type, p.partlabel,
                                     p.fstype, "", False, p.path))
        return _finish(sp, plan)

    if mode == "manual":
        return _plan_manual(sp, plan, disk, firmware)

    sp.errors.append(f"unknown storage mode {mode!r}")
    return sp


def _plan_manual(sp: StoragePlan, plan: InstallPlan, disk: Disk, firmware: str) -> StoragePlan:
    _common_checks(sp, disk, destructive_whole_disk=False)
    sec = disk.sector_size
    by_path = {p.path: p for p in disk.partitions}
    seen: dict[str, str] = {}
    new_spans: list[tuple[int, int]] = []
    next_num = max((p.number for p in disk.partitions), default=0) + 1
    for a in plan.manual:
        mp = a.mountpoint
        if mp != "swap" and not mp.startswith("/"):
            sp.errors.append(f"invalid mount point {mp!r}")
            continue
        if mp != "swap" and (".." in mp.split("/") or "//" in mp):
            sp.errors.append(f"invalid mount point {mp!r}")
            continue
        if mp in seen:
            sp.errors.append(f"{mp} is assigned twice")
        seen[mp] = a.partition or "new"
        if a.fstype not in ("ext4", "btrfs", "vfat", "swap"):
            sp.errors.append(f"{mp}: unsupported filesystem {a.fstype!r}")
        if mp in ("/boot/efi",) and a.fstype != "vfat":
            sp.errors.append("/boot/efi must be FAT (vfat)")
        if mp == "/" and not a.format:
            sp.errors.append("the root filesystem (/) must be formatted")
        if a.encrypt and mp not in ("/", "/home"):
            sp.errors.append(f"{mp}: only / and /home can be encrypted in this release")
        role = {"/": "root", "/home": "home", "/boot": "boot", "/boot/efi": "esp", "swap": "swap"}.get(mp, "other")
        if a.partition:
            p = by_path.get(a.partition)
            if p is None:
                sp.errors.append(f"{a.partition} is not a partition of {disk.path}")
                continue
            if a.format and p.fstype in ("LVM2_member", "linux_raid_member", "zfs_member", "BitLocker"):
                sp.errors.append(f"{p.path} is a {p.describe()}; formatting it is not supported")
            if not a.format and a.fstype != (p.fstype or a.fstype):
                sp.errors.append(f"{p.path} holds {p.fstype}; keeping it as {a.fstype} is not possible")
            if role == "esp" or (mp == "/boot" and a.fstype == "vfat"):
                role = "esp"
                if not p.is_esp:
                    sp.errors.append(f"{p.path} is not marked as an EFI system partition")
                if a.format:
                    sp.warnings.append(f"FORMATTING the EFI partition {p.path} deletes every system's boot "
                                       "files on it (Windows included)")
            sp.ops.append(PartOp("format" if a.format else "keep", role, p.number, p.start, p.size, p.type,
                                 p.partlabel, a.fstype, mp, a.encrypt, p.path))
        else:
            if a.new_size <= 0:
                sp.errors.append(f"{mp}: new partitions need a size")
                continue
            region = next((f for f in disk.free if f.start <= a.new_start and a.new_start + a.new_size <= f.end),
                          None)
            if region is None:
                sp.errors.append(f"{mp}: the new partition must lie entirely inside unallocated space")
                continue
            if a.new_start % (ALIGN // sec):
                sp.errors.append(f"{mp}: new partition start is not 1 MiB aligned")
            for s, e in new_spans:
                if a.new_start < e and s < a.new_start + a.new_size:
                    sp.errors.append(f"{mp}: new partitions overlap")
            new_spans.append((a.new_start, a.new_start + a.new_size))
            ptype = {"root": GPT_ROOT_X86_64, "home": GPT_HOME, "esp": GPT_ESP}.get(role, GPT_LINUX)
            if mp == "/boot" and a.fstype == "vfat":
                role, ptype = "esp", GPT_ESP
            sp.ops.append(PartOp("create", role, next_num, a.new_start, a.new_size, ptype,
                                 f"Dmon {mp}", a.fstype, mp, a.encrypt))
            next_num += 1
    if "/" not in seen:
        sp.errors.append("assign a partition to / (root)")
    root = sp.by_role("root")
    if root and root.size * sec < MIN_ROOT["minimal"]:
        sp.errors.append(f"the root partition is smaller than {human(MIN_ROOT['minimal'])}")
    esp = sp.by_role("esp")
    if firmware == "uefi":
        if esp is None:
            sp.errors.append("UEFI systems need an EFI system partition mounted at /boot or /boot/efi")
        else:
            sp.uefi_install = True
            sp.esp_mount = esp.mountpoint
    else:
        sp.bios_install = True
        if disk.pttype == "gpt" and not any(p.type.upper() == GPT_BIOS_BOOT for p in disk.partitions):
            sp.errors.append("BIOS boot from GPT needs a 1 MiB BIOS boot partition (type 21686148-...)")
    if root and root.encrypt and not any(o.mountpoint == "/boot" for o in sp.ops):
        sp.errors.append("an encrypted / needs an unencrypted /boot (a separate ext4 partition or the ESP)")
    if root and root.fstype not in ("ext4", "btrfs"):
        sp.errors.append("/ must be ext4 or btrfs")
    if plan.filesystem != (root.fstype if root else plan.filesystem):
        plan.filesystem = root.fstype if root else plan.filesystem
        sp.btrfs_subvols = list(BTRFS_SUBVOLS) if plan.filesystem == "btrfs" else []
    if sp.btrfs_subvols and "/home" in seen:
        sp.btrfs_subvols = [s for s in sp.btrfs_subvols if s[0] != "@home"]
    if not sp.creates() and not any(o.action == "format" for o in sp.ops):
        sp.errors.append("nothing to install onto: format or create at least the root partition")
    for p in disk.partitions:
        if not any(o.path == p.path for o in sp.ops):
            sp.ops.append(PartOp("keep", "other", p.number, p.start, p.size, p.type, p.partlabel, p.fstype, "",
                                 False, p.path))
    return _finish(sp, plan)


def _finish(sp: StoragePlan, plan: InstallPlan) -> StoragePlan:
    """Final cross-checks shared by every mode."""
    sec = sp.disk.sector_size
    spans = sorted((o.start, o.start + o.size, o) for o in sp.ops if o.size)
    for (s1, e1, o1), (s2, e2, o2) in zip(spans, spans[1:]):
        if s2 < e1:
            sp.errors.append(f"partitions overlap: {o1.path or o1.role} and {o2.path or o2.role}")
    last = sp.disk.last_lba or (sp.disk.size // sec - 34)
    for o in sp.creates():
        if o.start < 34 or o.start + o.size - 1 > last:
            sp.errors.append(f"{o.role}: partition lies outside the usable area of the disk")
        if o.start % (ALIGN // sec):
            sp.errors.append(f"{o.role}: partition is not 1 MiB aligned")
    if plan.swap == "file" and plan.swap_file_gib <= 0:
        sp.errors.append("choose a swap file size")
    if plan.encrypt and sp.uefi_install and sp.esp_mount == "/boot/efi" and not sp.by_role("boot"):
        sp.errors.append("an encrypted root with a reused ESP needs a separate /boot partition")
    if plan.swap == "file" and plan.filesystem == "btrfs":
        sp.btrfs_subvols.append(("@swap", "/swap"))
    return sp
