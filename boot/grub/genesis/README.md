# Dmon Genesis

Dmon Genesis uses the Dmon Gate lakeside wallpaper, the official Dmon lockup,
Inter bitmap fonts, and GRUB's native menu, timeout and pixmap components.
The selection moves with the real boot entries. The artwork has no clock.
Plymouth provides the animation after a boot entry starts.

[UEFI preview](../../../assets/preview/dmon-genesis.jpg) ·
[Compact Void preview](../../../assets/preview/dmon-genesis-void.jpg)

## Build and preview

The repository includes the built standard profile in `theme/`. Python 3,
ImageMagick, librsvg and `grub-mkfont` are required to rebuild the assets locally.

```sh
python3 boot/grub/genesis/build.py /tmp/genesis-void --profile compact --wallpaper void
python3 boot/grub/genesis/validate.py /tmp/genesis-void
bash boot/grub/genesis/preview-vm.sh /tmp/genesis-void /tmp/genesis-test 1024x768
```

The preview requires QEMU, OVMF and `grub-mkstandalone` for x86_64 EFI.
Its menu contains demonstration entries only. To supply an image, use
`--wallpaper /path/to/image.jpg`. GRUB crops the image to fit while preserving
its aspect ratio. The graphite overlay is rendered into the menu pixmaps.

| Profile | Use |
|---|---|
| compact | 1024 × 768 or 1280 × 720 |
| standard | 1920 × 1080, 2560 × 1440 and ultrawide |
| hidpi | 3840 × 2160 when the firmware exposes that mode |

GRUB uses fixed pixel fonts and pixmaps within each profile. The layout
uses relative positions and scrolls longer boot lists. Boot entry icons use
the first matching menu class. Entries without a recognized class can appear
without an icon. The selection, text, and keyboard shortcuts work without one.

## Install and restore

```sh
sudo bash boot/grub/genesis/install.sh boot/grub/genesis/theme
```

The installer targets an existing `grub-mkconfig` configuration with gfxterm
and `/etc/default/grub.d` support. It detects the canonical file under
`/boot/grub` or `/boot/grub2`. Use `--config` if both exist. The installer
reports the boot filesystem and firmware mode before confirming the change.
Arch Linux with UEFI is the reference host.

Genesis is installed beside the active GRUB configuration. The installer
validates a configuration with the host's generator, then adds only the
appearance directives to the existing `grub.cfg`. The original entry blocks
are preserved byte for byte. The generator's theme drop-in also keeps the
theme selected after future system regeneration. The installer preserves
the timeout and video mode by default. Use `--timeout 10` to change the countdown
or `--gfxmode 1920x1080,1280x720,1024x768,auto` to prefer specific firmware
modes. The default entry, kernel arguments and EFI entries stay intact.

To uninstall or roll back an upgrade, use the backup path printed at install:

```sh
sudo bash boot/grub/genesis/restore.sh /var/lib/dmon/grub/backup.ID
```

Rollback restores the saved complete GRUB configuration. If you upgraded
the kernel since the backup, review that older configuration before restoring.
From the GRUB command line, `unset theme` and `terminal_output console` switch
to the console. Use an existing recovery entry or live environment if needed.

## Validation

QEMU with OVMF ran the native graphical menu at 1024 × 768, 1920 × 1080,
and 3840 × 2160. Tests exercised the changing native countdown, arrow
navigation, Windows and Linux class icons, the advanced submenu, and the
recovery entry display. The VM used demonstration entries. It did not boot
a physical operating system or validate the real disk unlock or firmware
settings. The live host must still be checked after reboot.

Inter 4.1 is distributed under SIL OFL 1.1 in `branding/fonts/inter/Inter-OFL.txt`.
Distribution icons are from Simple Icons 15.0.0 under CC0
(`sources/icons/CC0.txt`). Third-party marks retain their owners' trademarks.
