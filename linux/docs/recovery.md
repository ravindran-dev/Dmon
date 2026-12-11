# Troubleshooting and recovery

## Desktop problems (no root needed)

    dmon doctor                 # diagnose
    dmon repair                 # check and repair this user's desktop
    dmon repair --reset-desktop # restore defaults (backup first)
    dmon logs                   # session log

If SwayFX rejects your config, `dmon-session` starts the minimal fallback
desktop; press **Super+Shift+R** there to run `dmon-recovery --desktop`.

| Symptom | Fix |
| --- | --- |
| Black screen after login | Boot with `dmon.safe-graphics` (press `e` in Dmon Genesis) |
| NVIDIA: session exits at once | Check `nvidia_drm.modeset=1` is on the kernel line |
| Panel missing | `dmon reload` |
| No Windows entry in GRUB | `sudo os-prober && sudo grub-mkconfig -o /boot/grub/grub.cfg` |

## Recovery environment (from the ISO)

Boot **Recovery environment**; `dmon-recovery` starts on tty1 and offers:

- mount the installed system (finds LUKS, btrfs subvolumes)
- chroot into it
- filesystem check (unmounted filesystems only)
- network setup (NetworkManager)
- repair boot: reinstall GRUB (or removable GRUB for portable installs),
  regenerate initramfs and `grub.cfg`
- reinstall Dmon packages
- reset a user's desktop configuration
- export logs to a USB stick
