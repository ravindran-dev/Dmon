# Installing Dmon Linux

Boot the ISO and choose **Start Dmon Installer** (or open it from the live
desktop: Super+I, or run `sudo dmon-install`). The installer is a terminal
wizard; every step can be revisited from its main menu before anything is
written.

Steps: language and keyboard → network → hardware detection → **storage mode**
→ target disk → layout → filesystem → encryption → swap → hostname, timezone,
locale → user and passwords → profile (standard, minimal, developer, creator, gaming) →
kernel → GPU driver → optional software → bootloader → **review** → install →
finish.

The Full ISO supports Standard and Minimal installations with Mesa without a
network connection. Use the Net ISO with an internet connection for Developer,
Creator, Gaming or the optional NVIDIA driver. The installer checks package
availability before writing the partition table.

## Storage modes

| Mode | What happens | Keeps existing data |
| --- | --- | --- |
| **A. Free space** (dual boot) | Uses an unallocated region; reuses the existing EFI system partition if it has room (else creates one in the free space) | Yes: no existing partition is moved, resized or formatted |
| **B. External / portable** | Whole external disk; GRUB installed to the removable path, no NVRAM entry, generic initramfs: boots on other computers | Erases that external disk only |
| **C. Clean install** | Erases the selected disk | No |
| **D. Manual** | You assign existing partitions/free regions to mount points; validated before review | Only partitions you mark "format" are formatted |

### Free space next to Windows (mode A)

1. In Windows: Disk Management → shrink the Windows volume (e.g. 60 GiB). Do
   not create a new partition. Disable *Fast Startup* (Control Panel → Power
   Options) so the NTFS volume is cleanly closed. Have your BitLocker recovery
   key.
2. Boot the ISO → installer → *Free space* → pick the unallocated region.
3. The review shows the partition table **before and after**; Windows partitions
   are marked *(preserved)*.
4. With `os-prober` enabled (default in this mode), the Dmon Genesis menu lists
   Windows Boot Manager.

Before writing, the installer re-reads the disk and aborts if its identity
(size, serial, WWN, partition-table UUID) or partition table changed since the
plan was made.

### External SSD (mode B)

Pick the external disk. The live USB itself is never offered as a target.
Because no firmware boot entry is written, the internal disk's boot setup is
untouched: choose the external disk from the firmware boot menu.

### Encryption

Tick *Encrypt* to put the root filesystem in **LUKS2** (argon2id). `/boot` stays
unencrypted (on the ESP for clean/portable installs; a separate 1 GiB ext4
`/boot` in free-space mode when the existing ESP is small). The passphrase is
asked for at boot by systemd (`sd-encrypt`) with Plymouth.

### Filesystems

- **ext4**: simple, default.
- **btrfs**: subvolumes `@`, `@home`, `@snapshots`, `@log`, `@cache`, mounted
  `noatime,compress=zstd:3`.

Swap: zram (default, half of RAM, zstd), a swapfile, or none.

## Passwords and logs

Passwords and the LUKS passphrase are held in memory only, passed to
`chpasswd` / `cryptsetup` on stdin, and never written to the plan, the log
(`/var/log/dmon-installer/install.log`, copied to the new system) or the saved
plan. `--plan` files are rejected if they contain secrets.

## Unattended

    dmon-install --plan plan.json --check                 # validate on this machine
    dmon-install --plan plan.json --secrets-fd 3 3<secrets.json

## Safety rules the installer enforces

- Real disks can only be written from the Dmon live environment; elsewhere
  only disk **image files** (`--image`) are accepted.
- The boot medium is never a target.
- Destructive modes require typing the disk's name on the review screen.
- `--dry-run` prints every command and changes nothing.
