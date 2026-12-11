"""Hardware discovery. Read-only: nothing here writes to any device.

Disks come from `lsblk` (metadata, mounts, holders) merged with `sfdisk -J`
(exact partition geometry in sectors). sfdisk needs read access to the device,
so geometry is only complete when run as root (the live environment). Disk
image files (VM fixtures, tests) are read the same way, without root.
"""
from __future__ import annotations

import json
import os
import re
import shutil
import socket
import subprocess
from dataclasses import dataclass, field
from pathlib import Path

from .model import ALIGN, GPT_ESP, Disk, FreeRegion, Partition

COMPLEX_FSTYPES = {"LVM2_member": "LVM physical volume", "linux_raid_member": "software RAID member",
                   "crypto_LUKS": "LUKS-encrypted volume", "BitLocker": "BitLocker-encrypted volume",
                   "zfs_member": "ZFS pool member", "bcache": "bcache device"}
LSBLK_COLS = ("NAME,PATH,SIZE,TYPE,TRAN,RM,HOTPLUG,ROTA,RO,MODEL,SERIAL,WWN,PTTYPE,PTUUID,FSTYPE,"
              "LABEL,UUID,PARTLABEL,PARTTYPE,PARTN,MOUNTPOINTS,LOG-SEC,PKNAME")
PCI_VENDORS = {"0x8086": "intel", "0x1002": "amd", "0x10de": "nvidia", "0x1af4": "virtio",
               "0x1234": "qemu", "0x15ad": "vmware", "0x80ee": "virtualbox", "0x1b36": "qxl"}


def _run_json(cmd: list[str]) -> dict | None:
    try:
        out = subprocess.run(cmd, capture_output=True, text=True, timeout=20)
    except (OSError, subprocess.TimeoutExpired):
        return None
    if out.returncode != 0 or not out.stdout.strip():
        return None
    try:
        return json.loads(out.stdout)
    except ValueError:
        return None


def free_regions(first_lba: int, last_lba: int, parts: list[Partition], sector: int) -> list[FreeRegion]:
    """Aligned gaps of at least 1 MiB between partitions, within the usable LBA range."""
    align = max(1, ALIGN // sector)
    regions = []
    cursor = first_lba
    for p in sorted(parts, key=lambda p: p.start):
        if p.start > cursor:
            regions.append((cursor, p.start))
        cursor = max(cursor, p.end)
    if last_lba >= cursor:
        regions.append((cursor, last_lba + 1))
    out = []
    for start, end in regions:
        a_start = -(-start // align) * align
        a_end = (end // align) * align
        if a_end - a_start >= align:
            out.append(FreeRegion(start=a_start, size=a_end - a_start))
    return out


def parse_sfdisk(data: dict, disk: Disk) -> None:
    """Fill geometry, partitions and free regions from `sfdisk -J` output."""
    pt = data["partitiontable"]
    disk.pttype = pt.get("label", "")
    disk.ptuuid = pt.get("id", "")
    disk.sector_size = int(pt.get("sectorsize", disk.sector_size))
    total = disk.size // disk.sector_size
    disk.first_lba = int(pt.get("firstlba", 2048))
    disk.last_lba = int(pt.get("lastlba", total - 1))
    known = {p.number: p for p in disk.partitions}
    parts = []
    for raw in pt.get("partitions", []):
        node = raw["node"]
        m = re.search(r"(\d+)$", node)
        num = int(m.group(1)) if m else len(parts) + 1
        prev = known.get(num)
        parts.append(Partition(
            path=prev.path if prev else node, number=num, start=int(raw["start"]), size=int(raw["size"]),
            type=str(raw.get("type", "")).upper(), fstype=prev.fstype if prev else "",
            label=prev.label if prev else "", uuid=prev.uuid if prev else "",
            partlabel=raw.get("name", "") or (prev.partlabel if prev else ""),
            mountpoints=prev.mountpoints if prev else [], bootable=bool(raw.get("bootable"))))
    disk.partitions = parts
    disk.free = free_regions(disk.first_lba, disk.last_lba, parts, disk.sector_size)


def blank_disk_free(disk: Disk) -> None:
    """A disk with no partition table: all of it is available for a new GPT."""
    total = disk.size // disk.sector_size
    disk.first_lba, disk.last_lba = 2048, total - 34       # GPT backup header at the end
    disk.free = free_regions(disk.first_lba, disk.last_lba, [], disk.sector_size)


def read_image(path: str | os.PathLike) -> Disk:
    """A disk image file as a Disk (VM fixtures and tests; no root needed)."""
    p = Path(path)
    disk = Disk(path=str(p), size=p.stat().st_size, model="disk image", is_image=True,
                serial=f"inode-{p.stat().st_ino}")
    data = _run_json(["sfdisk", "-J", str(p)])
    if data:
        parse_sfdisk(data, disk)
        for part in disk.partitions:
            part.path = f"{p}#{part.number}"
    else:
        blank_disk_free(disk)
    return disk


def _live_medium_ids() -> set[str]:
    """Device paths/UUIDs that hold the running live system."""
    ids: set[str] = set()
    try:
        cmdline = Path("/proc/cmdline").read_text()
    except OSError:
        cmdline = ""
    for key in ("archisosearchuuid", "archisodevice", "img_dev"):
        m = re.search(rf"\b{key}=(\S+)", cmdline)
        if m:
            ids.add(m.group(1).removeprefix("UUID="))
    for mnt in ("/run/archiso/bootmnt", "/run/archiso/img_dev"):
        out = subprocess.run(["findmnt", "-n", "-o", "SOURCE", mnt], capture_output=True, text=True)
        if out.returncode == 0 and out.stdout.strip():
            ids.add(out.stdout.strip())
    return ids


def list_disks(include_sfdisk: bool = True) -> list[Disk]:
    data = _run_json(["lsblk", "-J", "-b", "-o", LSBLK_COLS])
    if not data:
        return []
    live = _live_medium_ids()
    disks = []
    for dev in data.get("blockdevices", []):
        if dev.get("type") != "disk" or str(dev.get("name", "")).startswith(("zram", "loop", "sr", "ram")):
            continue
        disk = Disk(path=dev["path"], size=int(dev.get("size") or 0),
                    sector_size=int(dev.get("log-sec") or 512),
                    model=(dev.get("model") or "").strip(), serial=(dev.get("serial") or "").strip(),
                    wwn=dev.get("wwn") or "", transport=dev.get("tran") or "",
                    removable=bool(dev.get("rm")) or bool(dev.get("hotplug")),
                    rotational=bool(dev.get("rota")), readonly=bool(dev.get("ro")),
                    pttype=dev.get("pttype") or "", ptuuid=dev.get("ptuuid") or "")
        if live & {disk.path, dev.get("uuid") or "-", dev.get("ptuuid") or "-"}:
            disk.live_medium = True
        for child in dev.get("children") or []:
            if child.get("type") != "part":
                continue
            mps = [m for m in (child.get("mountpoints") or []) if m]
            part = Partition(path=child["path"], number=int(child.get("partn") or 0), start=0, size=0,
                             type=(child.get("parttype") or "").upper(), fstype=child.get("fstype") or "",
                             label=child.get("label") or "", uuid=child.get("uuid") or "",
                             partlabel=child.get("partlabel") or "", mountpoints=mps)
            disk.partitions.append(part)
            if live & {child["path"], child.get("uuid") or "-"} or any(m.startswith("/run/archiso") for m in mps):
                disk.live_medium = True
            if part.fstype in COMPLEX_FSTYPES:
                disk.holders.append(f"{part.path}: {COMPLEX_FSTYPES[part.fstype]}")
            for holder in child.get("children") or []:
                disk.holders.append(f"{part.path}: in use by {holder.get('type')} {holder.get('name')}")
                mps += [m for m in (holder.get("mountpoints") or []) if m]
            part.mountpoints = mps
        if include_sfdisk and disk.pttype:
            geo = _run_json(["sfdisk", "-J", disk.path])
            if geo:
                parse_sfdisk(geo, disk)
        elif include_sfdisk and not disk.pttype and not disk.partitions:
            blank_disk_free(disk)
        disks.append(disk)
    return disks


def geometry_known(disk: Disk) -> bool:
    return not disk.partitions or all(p.size > 0 for p in disk.partitions)


@dataclass
class Hardware:
    firmware: str = "bios"            # uefi | bios
    efi_bits: int = 0                 # 64 or 32 (UEFI only)
    secure_boot: bool | None = None
    cpu_vendor: str = ""              # intel | amd | other
    cpu_model: str = ""
    memory: int = 0                   # bytes
    gpus: list[dict] = field(default_factory=list)   # {"vendor": "intel", "id": "0x8086:0x46a6", "name": ...}
    battery: bool = False
    bluetooth: bool = False
    wireless: bool = False
    virtual: str = ""                 # systemd-detect-virt value, "" for bare metal
    disks: list[Disk] = field(default_factory=list)

    @property
    def gpu_vendors(self) -> list[str]:
        return sorted({g["vendor"] for g in self.gpus})


def detect(include_disks: bool = True) -> Hardware:
    hw = Hardware()
    efi = Path("/sys/firmware/efi")
    if efi.is_dir():
        hw.firmware = "uefi"
        try:
            hw.efi_bits = int((efi / "fw_platform_size").read_text())
        except (OSError, ValueError):
            hw.efi_bits = 64
        sb = list((efi / "efivars").glob("SecureBoot-*")) if (efi / "efivars").is_dir() else []
        if sb:
            try:
                hw.secure_boot = sb[0].read_bytes()[-1] == 1
            except OSError:
                hw.secure_boot = None
    try:
        cpuinfo = Path("/proc/cpuinfo").read_text()
        vendor = re.search(r"vendor_id\s*:\s*(\S+)", cpuinfo)
        model = re.search(r"model name\s*:\s*(.+)", cpuinfo)
        hw.cpu_vendor = {"GenuineIntel": "intel", "AuthenticAMD": "amd"}.get(vendor.group(1) if vendor else "", "other")
        hw.cpu_model = model.group(1).strip() if model else ""
    except OSError:
        pass
    try:
        m = re.search(r"MemTotal:\s+(\d+) kB", Path("/proc/meminfo").read_text())
        hw.memory = int(m.group(1)) * 1024 if m else 0
    except OSError:
        pass
    for dev in sorted(Path("/sys/bus/pci/devices").glob("*")):
        try:
            if not (dev / "class").read_text().startswith("0x03"):
                continue
            vendor = (dev / "vendor").read_text().strip()
            device = (dev / "device").read_text().strip()
        except OSError:
            continue
        hw.gpus.append({"vendor": PCI_VENDORS.get(vendor, vendor), "id": f"{vendor}:{device}",
                        "slot": dev.name})
    hw.battery = any(p.name.startswith("BAT") for p in Path("/sys/class/power_supply").glob("*"))
    hw.bluetooth = Path("/sys/class/bluetooth").is_dir() and any(Path("/sys/class/bluetooth").iterdir())
    hw.wireless = any((n / "wireless").exists() for n in Path("/sys/class/net").glob("*"))
    if shutil.which("systemd-detect-virt"):
        out = subprocess.run(["systemd-detect-virt"], capture_output=True, text=True)
        hw.virtual = out.stdout.strip() if out.returncode == 0 else ""
    if include_disks:
        hw.disks = list_disks()
    return hw


def internet_ok(host: str = "archlinux.org", port: int = 443, timeout: float = 4.0) -> bool:
    try:
        with socket.create_connection((host, port), timeout=timeout):
            return True
    except OSError:
        return False


def esp_candidates(disk: Disk) -> list[Partition]:
    return [p for p in disk.partitions if p.type.upper() == GPT_ESP and p.fstype in ("vfat", "")]
