# Dmon Gate

Dmon Gate is a native Qt 6 SDDM theme. The default Arch Rise preset pairs a compact sign-in card with a blue accent
and original angular wallpaper. The session selector lives inside the card. The greeter uses SDDM's account and
session models, authentication proxy, and power actions. Use Tab to move
between controls and Enter from the password field to sign in. Restart
and shutdown require confirmation. [SDDM theming API](https://github.com/sddm/sddm/blob/develop/docs/THEMING.md)

SDDM can remember the last successful user and session when its
`RememberLastUser` and `RememberLastSession` settings are enabled. The
theme follows that system policy. Passwords are passed only to SDDM for
the current sign-in attempt.

## Preview and install

```sh
bash session/sddm/preview.sh
sudo bash session/sddm/install.sh --theme arch-rise
```

Preview uses SDDM test mode. The test proxy cannot sign in or power off
the computer. The installer leaves the running display manager alone.
When installing for the first time, use `--activate` to add a drop-in.
If `/etc/sddm.conf` already selects a theme, SDDM gives it priority and
the installer will ask you to edit that selection directly.

## Appearance and system integration

The default is `--theme arch-rise`. Use `--theme frost` or any shared palette in `branding/themes/`. Apply a
local image with `--wallpaper /path/to/wallpaper.webp`. The installer copies
the file to the theme directory so the greeter can read it before sign-in.
Use `--accent '#B8F53D'` or `--reduced-motion` when needed.

Copy `theme.conf.user.example` to `theme.conf.user` in the installed theme
directory for persistent overrides. It lists opacity, blur, typography,
status visibility, date and clock formats, geometry, animation, and avatar
options. Blur uses Qt Quick Effects when the rendering backend supports it.
The translucent surfaces also work with software rendering.

The top bar shows the date, clock and battery when available. The battery
indicator uses the optional KDE Qt power module. The theme bundles Inter
so the greeter can render it before loading any user fonts. Keyboard layout uses
SDDM's native keyboard model when it reports multiple layouts. The on-screen
keyboard uses KWin’s input method on Wayland or Qt Virtual Keyboard on X11.

## Mouse cursor

```sh
sudo bash session/sddm/install-cursor.sh
```

This copies the Dmon cursor of your active theme to the login screen. Run it
again after switching themes; `--remove` restores the stock cursor.

## Recovery and uninstall

The installer prints a backup path under `/var/lib/dmon/sddm/`. To restore
the previous theme files and drop-in, pass that path to:

```sh
sudo bash session/sddm/restore.sh /var/lib/dmon/sddm/backup.ID
```

Restoring the backup from the first install removes Dmon Gate from the theme
directory. If `/etc/sddm.conf` explicitly selects Dmon Gate, choose another
installed theme in that file before removing it. These steps also work from
a text console if the greeter is unavailable.

## Preview results

- [Arch Rise preview](../assets/preview/dmon-gate-arch-rise.jpg) at 1920 × 1080. The previous design is shown below for comparison.

- [Desktop preview](../assets/preview/dmon-gate-desktop.jpg) at 1920 × 1080
  with power capabilities simulated so all controls could be shown.
- [Compact preview](../assets/preview/dmon-gate-compact.jpg) at 800 × 600
  using software rendering and reduced motion.
- SDDM's Qt 6 greeter also loaded inside Wayland at 3840 × 2160 with 2× scale.
  A second run opened greeter views on a 2560 × 1080 ultrawide display and
  a 900 × 1440 portrait display at the same time.
- The isolated SDDM preview verified account and session population. A test
  proxy verified duplicate submission prevention, field clearing, failed
  sign-in recovery, and opening the restart confirmation. Live login,
  shutdown, restart, and physical display hot-plug require separate checks.
