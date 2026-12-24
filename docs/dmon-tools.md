# Dmon Tools

The Tools button on the bar, left of the power button (`Super+Alt+E`), and the hub's Settings.
Shield, Focus, Text grab and the Hotspot doctor are in
[their own page](shield-focus-textgrab.md).

| Feature | How | By hand |
|---|---|---|
| Screen recorder | `Super+Alt+R` starts and stops the whole screen; Tools for an area, a window and sound; click the time on the bar to pause or end it, right click pauses | `dmon-run.sh record start screen\|area\|window`, `pause`, `stop` |
| Window switcher | hold `Alt`, press `Tab` | `popup.sh switcher` |
| Quick look | `Space` on a file in Dmon Files or GNOME Files; arrows go on, `Enter` opens it | `dmon-run.sh quick-look FILE` |
| Phone | Tools, Phone | `popup.sh tools phone` |
| Screens | Tools, Screens | `dmon-run.sh displays list`, `forget NAME` |
| Restore points | Tools, Restore points | `sudo /usr/local/libexec/dmon-restore create`, `undo ID` |
| App permissions | Tools, App permissions | `popup.sh tools privacy` |
| Accessibility | Tools, Accessibility; magnifier `Super+Alt+M` | `dmon-run.sh magnifier` |

**Recorder.** Saves to `Videos/Recordings` as MP4. While it runs it writes an MKV that
survives a crash. Encodes on the integrated graphics when it can.

**Switcher.** If the desktop ended while previews were shown, the next session shows icons
instead. Delete `~/.local/state/dmon/switcher-pictures` to get the previews back.

**Phone.** Uses Dmon Plus, or KDE Connect: both answer to the same D-Bus name, and only one
of them can be installed. With Dmon Shield on, "Let phones in" opens ports 1714 to 1764.

**Screens.** Every set of monitors has its own arrangement in `~/.config/dmon/displays.json`.
A change made on the page goes back by itself after 12 seconds unless you keep it. The power
profile decides the refresh rate of the built-in screen.

**Restore points.** Needs `sudo ./install-root.sh` once. A pacman hook saves the list of
packages, hard links to their files and a copy of `/etc` before every upgrade, and keeps
four points. Going back reinstalls those versions. It does not touch your files, and does
not put `/etc` back: `etc.tar.zst` in `/var/lib/dmon/restore/ID` is there for you. It cannot
help a computer that no longer starts, other than from a rescue system.

**App permissions.** Only Flatpak apps can really be limited. Programs from pacman run with
all your rights, on any Linux desktop; the page shows which of them use the camera or
microphone now.

**Accessibility.** The magnifier enlarges a still picture of the screen, and does not work on
a turned screen. The screen reader needs the `orca` package.
