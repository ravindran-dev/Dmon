# GRAPHITE · SwayFX developer desktop

![SwayFX](https://img.shields.io/badge/WM-SwayFX-8a8a90?style=for-the-badge&logo=wayland&logoColor=white)
![Wayland](https://img.shields.io/badge/Session-Wayland-2e2e31?style=for-the-badge&logo=linux&logoColor=white)
![Arch](https://img.shields.io/badge/Distro-Arch-55555a?style=for-the-badge&logo=archlinux&logoColor=white)
![License](https://img.shields.io/github/license/ravindran-dev/swayfx?style=for-the-badge)

A monochrome **SwayFX** desktop for developers: everything is grey, with no
bright accent colours. The frosted-glass look comes from SwayFX blur, rounded
corners and soft grey shadows. One command turns a fresh Arch + sway install
into this desktop. The palette is in [THEME.md](THEME.md).

## Preview

| Desktop | Network Popup |
| --- | --- |
| ![Sway desktop preview](./assets/preview/desktop.png) | ![Waybar network popup preview](./assets/preview/network-popup.png) |

| Lock Screen | Notifications |
| --- | --- |
| ![Lock screen preview](./assets/preview/lockscreen.png) | ![Mako notification preview](./assets/preview/notifications.png) |

## Quick setup (fresh sway → GRAPHITE swayfx)

```bash
git clone https://github.com/ravindran-dev/swayfx.git ~/swayfx
cd ~/swayfx
./setup.sh             # add --nvidia on hybrid Intel/AMD + NVIDIA laptops
```

Then log out and pick **Sway** at the login screen; with `--nvidia`, pick
**SwayFX (Graphite · hybrid GPU)** instead. To list every step without
changing anything, run `./setup.sh --dry-run`.

`setup.sh` asks for your sudo password once, then:

1. installs the packages from the official repos (`pacman --needed`)
2. builds **swayfx** from the AUR (paru, yay or plain `makepkg`); it replaces `sway`
3. enables NetworkManager, bluetooth and PipeWire
4. clones the companion repo [`~/dotfiles`](https://github.com/ravindran-dev/dotfiles), which has the hotspot rofi menu and the OpenWhispr env (`--no-dotfiles` skips it)
5. creates `~/Pictures/wallpapers` (Super+W picks from it)
6. runs `install-graphite.sh`, which deploys every config; anything it replaces is first copied to `~/.config/graphite-backup-<time>/`
7. installs the AI usage monitor (`ai-usage/`, a user systemd service)
8. installs the hotspot root helper + polkit policy
9. sets default apps, adds `SWAY_UNSUPPORTED_GPU` on NVIDIA machines and, with `--nvidia`, the hybrid-GPU layer

It is safe to run again. To update configs only, without packages or sudo,
run `./install-graphite.sh`. The Hyprland setup (`~/.config/hypr`,
`~/.config/waybar`) is never touched: the sway bar is installed to
`~/.config/sway/waybar`. Paths are rewritten for your own `$HOME` during
install.

## Features

- **SwayFX glass**: blur, 12 px corners, a grey glow around the focused window, 10 % dimming of unfocused windows, translucent Firefox, and dwindle autotiling (`sway/autotiling.py`).
- **Waybar**: grouped modules, a clickable window title with a circular loader (opening the Active Window + Notification Center popup), a media visualizer, connectivity/system groups, AI usage logos, hotspot, OpenWhispr and GPU.
- **Native GTK popups** for Wi-Fi, Bluetooth, volume, calendar, hotspot, wallpapers, and Active Window + Notification Center (`notifications-popup/`). They open cleanly and start instantly because they stay loaded in the background.
- **Hotspot** that stays online while sharing (hostapd + NAT through the root helper), including 5 GHz where the channel allows it.
- **Lock screen** (`lock/hyprlock.conf`): round password ring, clock, date, greeting, and battery/Wi-Fi/uptime. It is power-aware: the screen dims at 4:30, locks at 5:00 and turns off at 5:30, and goes off 30 s after a manual lock. swaylock is the fallback.
- **Notifications & Center** (`mako` + `waybar/notifications-popup/`): separate cards with a grey frame under the bar, plus a combined Active Window + Notification Center popup on `custom/window` click (per-notification clear, Clear All, and Do Not Disturb mode).
- **Clipboard history** (`Super + v`): `cliphist` + `wofi` supporting both text and image thumbnails (`wl-paste --type text/image`).
- **Volume OSD**: a pill drawn by the app itself, not the compositor.
- **Wallpaper picker** (Super+W): awww transitions, an optional mono filter, and a lock-screen image regenerated to match.
- **AI usage monitor**: logo-only bar buttons for **Claude Code**, **Codex**, and **Antigravity** (`group/ai-usage`), each opening its own individual quota popup (activity rings, 5-hour/weekly limits, reset countdowns, and low-limit alerts). See [ai-usage/README.md](ai-usage/README.md).
- **NVIDIA hybrid layer** (`nvidia/`, optional): the dGPU sleeps on battery, plus `nvidia-offload <cmd>` and a GPU bar module.
- Themed kitty, foot, btop, wofi, rofi and Thunar, and a "Clean Mic" PipeWire echo-cancel source.

## Project structure

```text
setup.sh               one-command autosetup (packages, swayfx, services, everything)
install-graphite.sh    deploy configs only (no sudo), with backups
sway/                  config, swayfx.conf, idle/lock/lid scripts, volume OSD, autotiling
waybar/                bar config + CSS, popups (wifi/bluetooth/volume/calendar/hotspot/wallpaper), scripts
lock/                  hyprlock lock screen + lockinfo.sh
mako/ swaylock/ wofi/  notifications, fallback locker, launcher
kitty/ foot/ btop/     terminal + monitor themes
wallpaper/             wallpaper.py (awww, Super+W picker backend)
hotspot/               root helper + polkit policy for the hotspot
ai-usage/              Claude Code / Codex usage monitor (own README)
nvidia/                optional hybrid-GPU layer
applications/          mimeapps.list, imv + thunar desktop entries
THEME.md               the GRAPHITE palette
```

## Keybindings

| Binding | Action |
| --- | --- |
| `Super + Return` | Kitty |
| `Super + d` | Launcher (wofi) |
| `Super + e` | Files (Thunar) |
| `Super + b` | Firefox |
| `Super + w` | Wallpaper picker · `Ctrl + Alt + w` random wallpaper |
| `Super + v` | Clipboard history |
| `Super + h` | Searchable list of all shortcuts |
| `Super + Escape` / `Super + Ctrl + l` | Lock |
| `Super + q` | Close window |
| `Super + f` | Fullscreen · `Super + Shift + Space` floating |
| `Super + t` / `Super + s` | Tabbed / stacking layout · `Super + Shift + f` toggle split |
| `Super + 1..5` / `Super + Shift + 1..5` | Workspace / move window there |
| `Super + Shift + h` | Hotspot popup |
| ``Super + ` `` / `Ctrl + Shift + Space` | OpenWhispr dictation / agent |
| `Super + Shift + n` | Dismiss notifications |
| `Print` / `Shift + Print` / `Super + Shift + s` | Screenshot full / area / area to clipboard |
| `Super + Shift + c` | Reload · `Super + Shift + e` exit |

## Wi-Fi Popup

Clicking the Waybar network module launches the macOS-style GTK popup:

```bash
python3 ~/.config/waybar/wifi-popup/wifi_popup.py
```

It reads NetworkManager directly through `libnm`'s GObject introspection binding and reacts to its D-Bus signals - there's no polling loop anywhere. Shows the connected network under "Known Network" with a checkmark, lists nearby APs under "Other Networks" with signal/lock icons, and has a real `Gtk.Switch` toggle for radio on/off. Right-click a known network to forget it; click one you're not on to connect (secured + not-yet-saved networks get an inline password prompt instead of failing silently). Clicking the module again, pressing `Escape`, or clicking anywhere else closes it.

The older Wofi/`nmcli` popup is still in the repo as a lighter-weight fallback:

```bash
~/.config/waybar/scripts/network-popup.sh
```

## Preview GIF Recording

Use `wf-recorder` to create the GIF source video:

```bash
mkdir -p assets/preview
wf-recorder -f /tmp/sway-preview.mp4
```

Convert it to a GIF:

```bash
ffmpeg -i /tmp/sway-preview.mp4 \
  -vf "fps=15,scale=1280:-1:flags=lanczos" \
  assets/preview/desktop.gif
```

Record focused previews for:

```text
assets/preview/desktop.gif
assets/preview/network-popup.gif
assets/preview/lockscreen.gif
assets/preview/notifications.gif
```

After recording real GIFs, update the preview image paths in this README from `.png` to `.gif`.

## Troubleshooting

Check Sway configuration:

```bash
sway -C -c ~/.config/sway/config
```

Check Waybar directly:

```bash
waybar -l trace -c ~/.config/waybar/config -s ~/.config/waybar/style.css
```

Check Mako:

```bash
makoctl mode
notify-send "Mako" "Notification test"
```

Check Swaylock:

```bash
swaylock -f -C ~/.config/swaylock/config
```

Check MIME defaults:

```bash
xdg-mime query default image/png
xdg-mime query default video/mp4
xdg-mime query default text/html
```

##  Author - **Ravindran S** 


Developer • ML Enthusiast • Neovim Customizer • Linux Power User  

Hi! I'm **Ravindran S**, an engineering student passionate about:

-  Linux & System Engineering  
-  AIML (Artificial Intelligence & Machine Learning)  
-  Full-stack Web Development  
-  Hackathon-grade project development  

R NVIM is my personal Neovim distribution - built to be fast, beautiful, and productive.



## 🔗 Connect With Me

You can reach me here:

###  **Socials**
<a href="www.linkedin.com/in/ravindran-s-982702327" target="_blank">
  <img src="https://img.shields.io/badge/LinkedIn-0A66C2?style=for-the-badge&logo=linkedin&logoColor=white">
</a>


<a href="https://github.com/ravindran-dev" target="_blank">
  <img src="https://img.shields.io/badge/GitHub-111111?style=for-the-badge&logo=github&logoColor=white">
</a>


###  **Contact**
<a href="mailto:ravindrans.dev@gmail.com" target="_blank">
  <img src="https://img.shields.io/badge/Gmail-D14836?style=for-the-badge&logo=gmail&logoColor=white">
</a>


## License

This project is licensed under the [MIT License](LICENSE).
