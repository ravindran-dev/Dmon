# Dmon Awakening (boot splash)

A Plymouth `script` theme in `boot/plymouth/`. `rust/dmon-build/run.sh plymouth`
renders every layer from `rust/dmon-build/src/logo.rs` at 1x and 2x (4K); `dmon.script.in` is the timeline.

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
`rust/dmon-build/run.sh plymouth-preview OUTDIR --gif` (renders the same timeline with cairo;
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

## Fast mode (`dmon boot install --fast`)

For mkinitcpio UKI systems with an Intel display GPU, where the splash appears
late after the boot menu.

| Change | Why |
|---|---|
| `MODULES=(i915)`, `kms` hook removed | NVIDIA module + GSP firmware and nouveau firmware made the boot image ~300 MB; test builds without them are ~40 MB (whole UKI). NVIDIA loads from the root disk shortly after. |
| UKI `--splash dmon-stub.bmp` | systemd-stub holds the complete Dmon mark and wordmark in the hand-off gaps before Plymouth starts and while SDDM takes over. |
| `plymouth.use-simpledrm` | plymouth starts on the firmware framebuffer instead of waiting for a native driver. |
| `/boot/EFI/dmon-rescue/` + `/etc/grub.d/41_dmon_rescue` | GRUB entry "Arch Linux (before Dmon fast boot)" boots the previous image. |

After the rebuild the installer checks the new image for i915, uas, plymouthd
and the theme, and puts the old image back if anything is missing.

Limits: nothing can animate while GRUB itself is reading the image (shorter
with the smaller image). The last frame is held still while SDDM's compositor
takes over the display. NVIDIA-only display outputs show no splash.

To refresh an already installed fast-boot image after updating the mark, run
`sudo bash boot/update-boot-stub.sh`. It backs up the current UKI and installed
stub image, installs the new artwork and Plymouth handoff, and rebuilds the
configured preset; it does not edit the bootloader or kernel command line. The firmware displays one
static bitmap. Its black pixels blend into the firmware background, and
Plymouth starts with that same logo before dissolving it into the formation.

## Lion roar

After installing or updating the Plymouth theme, run
`sudo bash boot/install-boot-roar.sh` from the Dmon checkout. On a systemd
boot with `splash`, the service opens the speakers through ALSA and cues the
animated lion reveal just before playback. It temporarily enables the built-in
speaker mixer at a modest level before the desktop sound service starts.
The usual animation still runs if audio is unavailable. To mute the cue,
disable `dmon-boot-roar.service`.

The roar mixes an edited excerpt of [a public-domain male lion recording by
த*உழவன்](https://commons.wikimedia.org/wiki/File:Lion_raring-sound1TamilNadu178.ogg)
with a low cinematic tone.

## Shutdown and restart

The plymouth package's `plymouth-poweroff/reboot/halt` services show the theme:
the finished logo, the running four-segment loader and "powering off" or
"restarting". It needs `splash` on the running kernel's command line.

From a text console, preview either presentation without shutting down or
restarting the machine:

```bash
dmon boot preview --mode shutdown --run
dmon boot preview --mode reboot --run
```

The preview runs for 12 seconds. On a real shutdown or restart, Plymouth
shows the animation for the time the system needs to finish. Dmon adds no delay.
