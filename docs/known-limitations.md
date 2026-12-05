# Known limitations and roadmap

Done in phase 1: design system + 7 themes, logo system, Dmon Awakening,
CLI, theme integration for sway/waybar/popups/wofi/mako/hyprlock/swaylock/
kitty/foot/btop/fastfetch, wallpapers, rebranded installer and docs, tests.

## Not yet done (later phases)
- **Dmon Gate (login):** SDDM still uses its current theme. A Dmon SDDM/greetd
  theme needs root and a test login; not attempted. Until you reinstall the
  session file (`nvidia/install-nvidia.sh`), SDDM keeps showing the old
  "SwayFX (Graphite · hybrid GPU)" name.
- **Boot splash is untested on hardware:** the Plymouth script was checked
  offline (assets, layout, timing via `preview.py`) but Plymouth was not
  installed on the development machine, so the interpreter never ran it.
  Install it, then preview from a text console before rebooting.
- **Boot → login handoff:** Plymouth quits right before SDDM, so there is
  no cross-fade (Plymouth gives the theme no time after the quit callback).
- **Control centre, onboarding (Welcome to Dmon), cursor theme, full icon
  set, workspace overview, keyboard-shortcut overlay redesign:** not built.
  The existing popups and `Super+h` shortcut list remain.
- **Fonts:** UI is still JetBrains Mono Nerd Font; Inter is optional.
- **Internal identifiers keep the GRAPHITE name** for compatibility with
  root-installed pieces: `graphite-powerd`, `graphite-hotspot-helper`,
  polkit id `org.graphite.hotspot`, `$XDG_RUNTIME_DIR/graphite-*` files,
  `GRAPHITE_*` env vars, `~/.config/sway/graphite/`. Renaming them needs a
  coordinated `sudo install-root.sh` migration.
- `netspeed` gauge and AI-usage provider colours are intentionally not themed
  (data-viz / third-party brand colours).
- Frost (light) themes the shell, but GTK/Qt apps follow their own GTK theme.
- `hotspot.rasi` (rofi) is not templated yet.

## Measurements (2026-12-05, i5-13420H, 1920x1080, Void)
| | before (GRAPHITE, long-running) | after (fresh start) |
|---|---|---|
| waybar RSS / CPU (30 s idle) | 48.1 MiB / 0.07 % | 67.0 MiB / 0.10 % |
| one popup server (bluetooth), both freshly started | 74.7 MiB (old code) | 74.8 MiB (new code) |
| all shell processes CPU (30 s idle) | 0.10 % | 0.13 % |

The memory "increase" in long-running vs fresh processes is the kernel
reclaiming idle pages over hours, not the change: the same popup measured
fresh is identical old vs new. Re-measure waybar after a few hours to compare like with like.
