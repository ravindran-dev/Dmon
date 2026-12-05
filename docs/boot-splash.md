# Dmon Awakening (boot splash)

A Plymouth `script` theme in `boot/plymouth/`. `build.py` renders every layer
from `branding/logo.py` at 1x and 2x (4K); `dmon.script.in` is the timeline.

```bash
dmon boot install            # shows the plan + sudo command
dmon boot install --run      # do it (asks, then sudo)
dmon boot install --static --run   # reduced-motion variant
dmon boot uninstall --run    # undo exactly what install changed
dmon boot status
```

What install does (`boot/install-boot-splash.sh`, with `--dry-run` support):
installs `plymouth` if missing (pacman/dnf/apt), copies the theme, adds the
`plymouth` hook after `kms` (mkinitcpio) or rebuilds with dracut /
update-initramfs, adds `quiet splash …` to the kernel cmdline (GRUB or
systemd-boot), sets the theme, rebuilds. Each file is backed up to
`/var/lib/dmon/boot/<timestamp>/`, and a record in `/var/lib/dmon/boot/state`
lets uninstall remove only what install added and restore the previous theme.

Behaviour: boot shows the intro (~1.85 s) then the loader until Plymouth
quits; the loader is indeterminate on purpose (Plymouth's progress value is an
estimate from earlier boots, so no percentage is shown). Shutdown and reboot
show the finished mark with a label. Password prompts (LUKS) hide the loader
and show a field with bullets. Boot messages appear under the loader. **Esc**
toggles the verbose boot log. Without a usable graphics mode Plymouth falls
back to its text splash on its own.

Preview without rebooting: switch to a text console (Ctrl+Alt+F3), log in,
run `sudo ~/.local/share/dmon/boot/install-boot-splash.sh --preview`. An
offline approximation that needs no root is
`boot/plymouth/preview.py OUTDIR --gif` (renders the same timeline with cairo;
it does not run Plymouth's interpreter).

## Unified Kernel Images (UKI)

If mkinitcpio builds a UKI (`default_uki=` in `/etc/mkinitcpio.d/*.preset`,
booted by GRUB or systemd-boot through systemd-stub), the kernel command line
is baked into the image from `/etc/kernel/cmdline`; the loader's cmdline
(`/etc/default/grub`) is ignored. The installer detects this and:

- adds `quiet splash loglevel=3 rd.udev.log_level=3 systemd.show_status=auto
  vt.global_cursor_default=0` to `/etc/kernel/cmdline`,
- removes the `--splash <bmp>` stub logo from the preset (otherwise the Arch
  logo flashes before Dmon Awakening),
- rebuilds the UKI with `mkinitcpio -P`.

Check after reboot: `cat /proc/cmdline` must contain `quiet splash`.

## Hand-off to the login screen

`/etc/systemd/system/plymouth-quit.service.d/dmon-retain-splash.conf` makes
plymouth quit with `--retain-splash`: the last Dmon frame stays on screen
until SDDM's greeter draws, instead of a black or text console in between.
All of this is recorded in `/var/lib/dmon/boot/state`; `--uninstall` reverts
it (cmdline words, stub logo, drop-in) and a re-run keeps earlier records.
