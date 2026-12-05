<p align="center"><img src="assets/brand/svg/dmon-lockup-vertical-tagline.svg" width="260" alt="dmon - own your space."></p>

<h3 align="center">Dmon Desktop · Own your space.</h3>
<p align="center"><i>Built for flow. Designed for freedom.</i></p>

Dmon is an independently branded desktop experience **powered by Sway** on
Wayland: a cohesive shell, theme system, boot splash, lock screen and CLI on
top of the Sway compositor (swayfx when installed). It is not a compositor
or a Linux distribution; your distro and Sway stay exactly what they are.

<p align="center"><img src="assets/preview/dmon-awakening.gif" width="480" alt="Dmon Awakening boot animation"></p>

## What you get

| Component | What it is |
| --- | --- |
| **Dmon Design System** | One token set (`branding/themes/*.json`) driving every surface. 7 themes: Void (default), Frost, AMOLED, Aurora, Carbon, Ember, Mono. All pass WCAG AA for body text. |
| **Dmon Awakening** | Plymouth boot splash: a point of light, four tiles, the mark drawing itself, then a four-segment loader for as long as boot actually runs. Shutdown/reboot splash, LUKS prompt, Esc for verbose boot. |
| **Dmon Panel** | waybar with the monogram as launcher button, accent-marked active workspace, themed popups (Wi-Fi, Bluetooth, volume, calendar, media, notifications, power, hotspot, net speed). |
| **Dmon Lock** | hyprlock on ext-session-lock (a real secure lock) with the Dmon mark, theme colours, caps-lock and failure feedback. swaylock fallback. |
| **Dmon Notify** | mako, themed; accent reserved for critical/progress. |
| **Dmon Shell** | Sway with an accent focus border, restrained accent halo on swayfx, Super+Space launcher. |
| **Terminal** | kitty, foot and btop follow the theme; `dmon fetch` shows the real host OS with the Dmon logo. |
| **Dmon CLI** | `dmon theme`, `status`, `doctor`, `reload`, `backup`/`restore`, `boot`, `wallpaper`, … with `--json` and shell completions. |
| **Brand assets** | SVG masters + PNG 16-1024, small-size mark, symbolic/tray icons, ASCII logo, favicon, animated SVG. |
| **Wallpapers** | Void, Geometry, Minimal (branded + logo-free), rendered at your exact output resolution. |

## Install (Arch Linux)

```bash
./install-dmon.sh --check     # missing packages (never runs sudo)
./install-dmon.sh             # deploy; backs up to ~/.config/dmon-backup-<timestamp>/
dmon doctor                   # verify
dmon boot install --run       # optional: boot splash (asks, backs up, needs sudo)
```

Upgrading from GRAPHITE: just run `./install-dmon.sh` (the old
`install-graphite.sh` forwards to it). Your previous look is the **Dmon Mono**
theme: `dmon theme set mono`.

Uninstall: `./install-dmon.sh --uninstall` (and `dmon boot uninstall --run` if
you installed the splash). Backups are never deleted.

## Everyday use

```bash
dmon theme list               # swatches of every theme
dmon theme set aurora         # re-render + live reload sway, panel, mako, kitty
dmon motion reduced           # swayfx animations off
dmon wallpaper set dmon-geometry-1920x1080.png
dmon backup                   # ~/.local/state/dmon/backups/
dmon fetch                    # fastfetch with the Dmon logo
```

## Keybindings

| Binding | Action |
| --- | --- |
| `Super + Return` | Kitty |
| `Super + Space` / `Super + d` | Dmon Launch (app launcher) · click the panel monogram |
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

## Documentation

- [Design system](docs/design-system.md) - tokens, themes, typography, spacing, motion (Dmon Flow), logo usage
- [CLI reference](docs/cli.md)
- [Boot splash](docs/boot-splash.md) - Dmon Awakening install, preview, uninstall
- [Configuration](docs/configuration.md) - files, XDG paths, schema
- [Architecture](docs/architecture.md)
- [Known limitations and roadmap](docs/known-limitations.md)

## Troubleshooting

```bash
dmon doctor                   # everything Dmon depends on, with fixes
dmon logs                     # session log (sway and its children)
sway --validate -c ~/.config/sway/config
waybar -l debug -c ~/.config/sway/waybar/config -s ~/.config/sway/waybar/style.css
```

Dmon is a desktop on Sway: Sway © its contributors (MIT). Fonts, icons and
third-party tools keep their own licences.

## Author — Ravindran S

> Developer · ML Enthusiast · Neovim Customizer · Linux Power User

Hi, I'm **Ravindran S**, an engineering student passionate about:

- **Linux & System Engineering**
- **AIML** (Artificial Intelligence & Machine Learning)
- **Full-stack Web Development**
- **Hackathon-grade Project Development**

`R NVIM` is my personal Neovim distribution — built to be fast, minimal, and productive.

## Connect

| Channel | Link |
| --- | --- |
| **GitHub** | [github.com/ravindran-dev](https://github.com/ravindran-dev) |
| **LinkedIn** | [linkedin.com/in/ravindran-s-982702327](https://www.linkedin.com/in/ravindran-s-982702327) |
| **Portfolio** | [ravindran-dev.github.io](https://ravindran-dev.github.io) |
| **Email** | [ravindrans.dev@gmail.com](mailto:ravindrans.dev@gmail.com) |

## License

This project is licensed under the [MIT License](LICENSE).
