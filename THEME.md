# GRAPHITE — developer edition

One monochrome theme across the whole sway desktop. No hue, no vibrant
accents: hierarchy comes from **luminance**, and the "liquid" feel comes from
swayfx's **desaturated blur** (`blur_saturation 0`), soft shadows and rounded
corners, not from colour.

| token     | hex       | used for                                  |
|-----------|-----------|-------------------------------------------|
| bg-deep   | `#0a0a0b` | wallpaper fallback, placeholders          |
| bg        | `#111112` | panels (at 78–80 % alpha → blurred glass) |
| surface   | `#1a1a1c` | unfocused borders, meters                 |
| raised    | `#222225` | inactive focus, tab backgrounds           |
| line      | `#2e2e31` | selection, rings, box outlines            |
| faint     | `#55555a` | off / muted / disabled states             |
| dim       | `#7d7d83` | secondary text                            |
| text      | `#a8a8ad` | primary text                              |
| hi        | `#cfcfd2` | focus, active state, clock                |
| max       | `#e4e4e6` | warnings / critical (brighter = urgent)   |

Glass recipe for any surface: `rgba(17,17,18,0.78)` fill, `1px rgba(255,255,255,0.07)`
hairline, `inset 0 1px rgba(255,255,255,0.05)` top sheen, radius 12–14 px, plus a
`layer_effects` line in `sway/swayfx.conf` for its layer-shell namespace.

## Where it applies

| component            | file(s)                                                 |
|----------------------|---------------------------------------------------------|
| swayfx               | `sway/config` (colours), `sway/swayfx.conf` (blur, shadows, corners, dim) |
| waybar               | `waybar/style.css` → `~/.config/sway/waybar/`           |
| wifi/bt/volume popups| `waybar/*-popup/styles.css`, `wifi-popup/config.py`     |
| calendar / hotspot   | `waybar/calendar-popup/`, `waybar/hotspot-popup/` (GTK, backend `~/dotfiles/hotspot/hotspot.py`) |
| volume OSD           | `sway/volume-osd-gtk.py`                                |
| launcher / clipboard | `wofi/style.css`                                        |
| notifications        | `mako/config`                                           |
| lock screen          | `swaylock/config` + generated `lockscreen.png`          |
| terminal / monitor   | `kitty/graphite.conf`, `btop/graphite.theme`            |
| hotspot menu         | `~/dotfiles/hotspot/hotspot.rasi`, `hotspot.py`         |
| wallpaper            | generated from a monochrome photo by `install-graphite.sh` |

## Install

```sh
./install-graphite.sh --check   # what's missing (never runs sudo)
./install-graphite.sh           # deploy; backs up to ~/.config/graphite-backup-<ts>/
nvidia/install-nvidia.sh        # optional: hybrid Intel + RTX support
```

The Hyprland setup (`~/.config/hypr`, `~/.config/waybar`) is never touched.

## NVIDIA (hybrid Intel + RTX)

`nvidia/swayfx-session` composites on the Intel iGPU and defaults clients to
Mesa so the RTX can power down. Run things on the RTX with `nvidia-offload <cmd>`,
`$mod+g` (app launcher) or `$mod+Shift+Return` (terminal). The bar's `󰢮` module
reads the dGPU's power state from sysfs and only calls `nvidia-smi` when it is
already awake. Set `GRAPHITE_GPU_MODE=external` in `~/.config/sway/gpu.env` to
drive the dGPU-wired HDMI port, which keeps the RTX awake.
