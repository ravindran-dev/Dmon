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
