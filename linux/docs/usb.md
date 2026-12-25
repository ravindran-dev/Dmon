# Download, verify and write a bootable USB

Two ISOs are published per release:

| ISO | Size | Use |
| --- | --- | --- |
| `dmon-linux-YYYY.MM.DD-x86_64-full.iso` | ~4.5 GiB | Installs with no network (offline repository on the medium) |
| `dmon-linux-YYYY.MM.DD-x86_64-net.iso` | ~1.6 GiB | Downloads Arch packages during installation |

## Verify

    sha256sum -c dmon-linux-*-x86_64-full.iso.sha256
    gpg --verify dmon-linux-*-x86_64-full.iso.sig    # once release signing is configured

## Write the USB

**Everything on the USB stick is erased.** Identify the stick first; it is the
device that appears when you plug it in:

    lsblk -o NAME,SIZE,MODEL,TRAN      # e.g. sdb  14.9G  SanDisk  usb

Linux:

    sudo dd if=dmon-linux-*-full.iso of=/dev/sdX bs=4M status=progress oflag=sync

Windows / macOS: use Ventoy, Rufus (DD mode) or balenaEtcher.

Then boot from the USB (firmware boot menu: usually F12, F8, F11 or Esc) and
pick an entry:

| Entry | What it does |
| --- | --- |
| Start Dmon Installer | Live desktop; installer opens automatically |
| Try Dmon Desktop | Live desktop only; nothing on the computer changes |
| Safe graphics mode | Firmware framebuffer + software rendering |
| Recovery environment | Text console with `dmon-recovery` |
| Memory test | Memtest86+ |
| Firmware setup | Reboot into UEFI setup |
| Reboot / Power off | |
