"""Data model: disks as discovered, the declarative plan, and secrets.

The InstallPlan is plain data: it can be saved, reviewed and replayed, and it
never contains a password. Passwords live only in Secrets, which refuses to be
serialised, printed or logged.
"""
from __future__ import annotations

import json
from dataclasses import asdict, dataclass, field
from typing import Literal

MiB = 1024 * 1024
GiB = 1024 * MiB
ALIGN = 1 * MiB                      # partition alignment

# GPT partition type GUIDs (Discoverable Partitions Specification)
GPT_ESP = "C12A7328-F81F-11D2-BA4B-00A0C93EC93B"
GPT_BIOS_BOOT = "21686148-6449-6E6F-744E-656564454649"
GPT_ROOT_X86_64 = "4F68BCE3-E8CD-4DB1-96E7-FBCAF984B709"
GPT_HOME = "933AC7E1-2EB4-4F13-B844-0E14E2AEF915"
GPT_XBOOTLDR = "BC13C2FF-59E6-4262-A352-B275FD6F7172"
GPT_LINUX = "0FC63DAF-8483-4772-8E79-3D69D8477DE4"
GPT_SWAP = "0657FD6D-A4AB-43C4-84E5-0933C84B4F4F"
GPT_MS_BASIC = "EBD0A0A2-B9E5-4433-87C0-68B6B72699C7"
GPT_MS_RESERVED = "E3C9E316-0B5C-4DB8-817D-F92DF00215AE"
GPT_WIN_RECOVERY = "DE94BBA4-06D1-4D40-A16A-BFD50179D6AC"

StorageMode = Literal["free", "portable", "clean", "manual"]
Filesystem = Literal["ext4", "btrfs"]


def human(n: int) -> str:
    for unit, size in (("TiB", 1024 * GiB), ("GiB", GiB), ("MiB", MiB), ("KiB", 1024)):
        if abs(n) >= size:
            return f"{n / size:.1f} {unit}"
    return f"{n} B"


def parse_size(text: str) -> int:
    """'512M', '20G', '1.5T', '30GiB' -> bytes."""
    t = text.strip().upper().removesuffix("IB").removesuffix("B")
    mult = {"K": 1024, "M": MiB, "G": GiB, "T": 1024 * GiB}
    if t and t[-1] in mult:
        return int(float(t[:-1]) * mult[t[-1]])
    return int(t)


@dataclass
class Partition:
    path: str                 # /dev/nvme0n1p3 (or "<image>#3" in tests)
    number: int
    start: int                # sectors
    size: int                 # sectors
    type: str                 # GPT GUID or MBR id (upper case)
    fstype: str = ""
    label: str = ""
    uuid: str = ""
    partlabel: str = ""
    mountpoints: list[str] = field(default_factory=list)
    bootable: bool = False

    @property
    def end(self) -> int:     # exclusive
        return self.start + self.size

    @property
    def is_esp(self) -> bool:
        return self.type.upper() == GPT_ESP or self.type.upper() in ("EF",)

    def describe(self) -> str:
        kind = self.fstype or "unformatted"
        tags = []
        if self.is_esp:
            tags.append("EFI system")
        elif self.type.upper() == GPT_MS_BASIC or self.fstype in ("ntfs", "BitLocker"):
            tags.append("Windows data")
        elif self.type.upper() == GPT_MS_RESERVED:
            tags.append("Microsoft reserved")
        elif self.type.upper() == GPT_WIN_RECOVERY:
            tags.append("Windows recovery")
        elif self.fstype in ("ext4", "btrfs", "xfs", "f2fs"):
            tags.append("Linux")
        elif self.fstype in ("LVM2_member", "linux_raid_member", "crypto_LUKS", "BitLocker"):
            tags.append({"LVM2_member": "LVM", "linux_raid_member": "RAID",
                         "crypto_LUKS": "encrypted", "BitLocker": "BitLocker"}[self.fstype])
        if self.label:
            tags.append(repr(self.label))
        return f"{kind}{' · ' + ', '.join(tags) if tags else ''}"


@dataclass
class FreeRegion:
    start: int                # sectors, aligned
    size: int                 # sectors

    @property
    def end(self) -> int:
        return self.start + self.size


@dataclass
class Disk:
    path: str
    size: int                 # bytes
    sector_size: int = 512
    model: str = ""
    serial: str = ""
    wwn: str = ""
    transport: str = ""       # nvme, sata, usb, virtio, ...
    removable: bool = False
    rotational: bool = False
    readonly: bool = False
    pttype: str = ""          # gpt, dos, "" (none)
    ptuuid: str = ""
    first_lba: int = 2048
    last_lba: int = 0         # inclusive, 0 = unknown
    partitions: list[Partition] = field(default_factory=list)
    free: list[FreeRegion] = field(default_factory=list)
    is_image: bool = False    # a disk image file (tests, VM fixtures)
    live_medium: bool = False
    holders: list[str] = field(default_factory=list)   # lvm/raid/crypt/mounted notes

    @property
    def external(self) -> bool:
        return self.transport == "usb" or self.removable

    def identity(self) -> dict:
        """What must still match right before a destructive operation."""
        return {"path": self.path, "size": self.size, "serial": self.serial,
                "wwn": self.wwn, "model": self.model}

    def mounted(self) -> list[str]:
        return [m for p in self.partitions for m in p.mountpoints if m]

    def title(self) -> str:
        bits = [self.path, human(self.size)]
        if self.model:
            bits.append(self.model)
        if self.transport:
            bits.append(self.transport.upper())
        if self.serial:
            bits.append(f"S/N {self.serial}")
        return "  ".join(bits)


@dataclass
class ManualAssignment:
    """Mode D: one existing partition or one new partition in a free region."""
    mountpoint: str           # "/", "/home", "/boot", "/boot/efi", "swap"
    fstype: str               # ext4, btrfs, vfat, swap
    format: bool
    partition: str = ""       # existing partition path, or "" for new
    new_start: int = 0        # sectors (new partitions only)
    new_size: int = 0         # sectors
    encrypt: bool = False


@dataclass
class UserAccount:
    username: str = ""
    full_name: str = ""
    admin: bool = True


@dataclass
class InstallPlan:
    """Everything the installer will do, minus secrets. Saved as JSON."""
    plan_version: int = 1
    language: str = "en_US.UTF-8"
    keyboard: str = "us"              # console keymap
    xkb_layout: str = "us"            # Wayland/X keyboard layout
    timezone: str = "UTC"
    mirror_region: str = ""
    hostname: str = "dmon"
    user: UserAccount = field(default_factory=UserAccount)
    root_password: bool = False       # False = root account locked, admin uses sudo
    kernel: str = "linux"
    gpu_driver: str = "auto"          # auto, mesa, nvidia-open, nouveau
    profile: str = "standard"         # minimal, standard, developer, creator, gaming
    extra_packages: list[str] = field(default_factory=list)
    storage_mode: str = "clean"
    disk: str = ""                    # target disk path
    disk_identity: dict = field(default_factory=dict)
    free_region_start: int = 0        # mode A: chosen region start sector
    filesystem: str = "ext4"
    btrfs_compress: str = "zstd:3"
    separate_home_gib: int = 0        # 0 = home inside root
    encrypt: bool = False
    swap: str = "zram"                # none, zram, file
    swap_file_gib: int = 0
    manual: list[ManualAssignment] = field(default_factory=list)
    bootloader: str = "grub"
    os_prober: bool = False
    install_source: str = "auto"      # auto, offline, online
    firmware: str = "uefi"            # uefi, bios (filled from hardware)
    kernel_console: str = ""          # e.g. "ttyS0,115200": extra serial console (VM tests, servers)

    def to_json(self) -> str:
        return json.dumps(asdict(self), indent=2, sort_keys=True)

    @classmethod
    def from_json(cls, text: str) -> "InstallPlan":
        raw = json.loads(text)
        if raw.get("plan_version") != 1:
            raise ValueError(f"unsupported plan_version {raw.get('plan_version')}")
        for banned in ("password", "passphrase", "root_password_value", "luks_passphrase"):
            if banned in raw:
                raise ValueError(f"plans must not contain secrets ({banned})")
        user = UserAccount(**raw.pop("user", {}))
        manual = [ManualAssignment(**m) for m in raw.pop("manual", [])]
        known = set(cls.__dataclass_fields__)
        unknown = set(raw) - known
        if unknown:
            raise ValueError(f"unknown plan fields: {sorted(unknown)}")
        return cls(user=user, manual=manual, **raw)


class Secrets:
    """Passwords, held in memory only. Never serialisable or printable."""

    __slots__ = ("_user", "_root", "_luks")

    def __init__(self, user: str = "", root: str = "", luks: str = ""):
        self._user, self._root, self._luks = user, root, luks

    @property
    def user(self) -> str:
        return self._user

    @property
    def root(self) -> str:
        return self._root

    @property
    def luks(self) -> str:
        return self._luks

    def values(self) -> list[str]:
        return [v for v in (self._user, self._root, self._luks) if v]

    def __repr__(self) -> str:
        return "Secrets(<redacted>)"

    __str__ = __repr__

    def __reduce__(self):
        raise TypeError("Secrets cannot be pickled")

    def __getstate__(self):
        raise TypeError("Secrets cannot be serialised")
