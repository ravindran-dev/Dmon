<p align="center">
  <img src="assets/brand/svg/dmon-lockup-horizontal.svg" width="300" alt="Dmon">
</p>

<h1 align="center">Dmon Desktop</h1>
<p align="center"><strong>Own your space.</strong><br>Built for flow. Designed for freedom.</p>

<p align="center">
  <a href="#install-arch-linux">Install</a> ·
  <a href="#startup-preview">Startup preview</a> ·
  <a href="#documentation">Documentation</a>
</p>

Dmon Desktop brings a keyboard-first shell, a shared design system, and a
branded startup experience to Linux. It runs on Wayland and is powered by
Sway, with SwayFX support where available.

## Startup preview

<p align="center">
  <img src="assets/preview/dmon-lofi.jpg" alt="Dmon Lofi SDDM login screen with digital clock, passcode prompt, and warm desk illustration">
</p>

<p align="center">
  <img src="assets/preview/dmon-genesis-spotlight.jpg" alt="Dmon Genesis Spotlight GRUB boot menu with Dmon lockup, Arch Linux selection, and countdown bar">
</p>

[**Dmon Gate** desktop preview](assets/preview/dmon-gate-desktop.jpg) ·
[**Dmon Gate** compact preview](assets/preview/dmon-gate-compact.jpg) ·
[**Dmon Genesis** classic boot menu](assets/preview/dmon-genesis.jpg) ·
[**Dmon Awakening** boot animation](assets/preview/dmon-awakening.gif)

## What you get

| Component | What it is |
| --- | --- |
| **Dmon Design System** | One token set (`branding/themes/*.json`) driving every surface. 12 themes: Void (default), AMOLED, Aurora, Carbon, Cyberpunk, Dune, Dusk, Ember, Minimal, Mono, and the light Clay and Frost. `Super+S` opens the picker. All pass WCAG AA for body text. |
| **Dmon Genesis** | GRUB boot menu with Inter typography, a live countdown, and a shared wallpaper with Dmon Gate. |
| **Dmon Gate** | SDDM login theme with translucent panels, keyboard navigation, and a session picker. |
| **Dmon Awakening** | Plymouth boot splash: a point of light, the lion's lime mane gathering, the lion wiping in around it, then a four-segment loader for as long as boot actually runs. Shutdown/reboot splash, LUKS prompt, Esc for verbose boot. |
| **Dmon Panel** | Waybar with the Dmon lion opening Dmon Command Hub, accent-marked workspaces, and themed system popups. |
| **Dmon Gaming Hub** | Game shortcuts, live hardware stats, power profiles, and per-game GPU offload, GameMode, and MangoHud options. |
| **Dmon Lock** | hyprlock using the Wayland session lock protocol with the Dmon mark, theme colours, caps-lock and failure feedback. swaylock fallback. |
| **Dmon Notify** | mako, themed; accent reserved for critical/progress. |
| **Dmon Shell** | Sway with an accent focus border, restrained accent halo on swayfx, Super+Space launcher. |
| **Dmon Jarvis** | A Wayland voice assistant with local speech, a “Jarvis” wake word, and the shared LocalMind conversation. |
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

### Window dragging and click ripple

Dmon SwayFX lets you drag a window from its top border and release it on a
Waybar workspace button. An underline marks the drop target as you drag. You
can also press a numbered workspace shortcut while
holding the drag and release the window on that workspace. The local SwayFX
build also adds an accent-coloured ripple on pointer presses. Deploy the
current Dmon checkout first. With the SwayFX 0.6.1 build dependencies installed,
run these from the checkout.

```bash
scripts/install-swayfx-click-ripple.sh
install -Dm755 nvidia/swayfx-session "$HOME/.local/bin/swayfx-session"
```

Select **Dmon Desktop (SwayFX · hybrid GPU)** at your next sign-in.

### Notification banners

The Dmon Mako build adds slide-in animations and a close button to each banner.
Run `scripts/install-mako-slide-in.sh` from the checkout and sign in again to load it.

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
| Tap left `Super` / `Super + Space` | Dmon Command Hub · also opens from the panel monogram |
| `Super + d` | Application launcher (Wofi) |
| `Super + a` / `Super + Alt + j` | Dmon Jarvis |
| `Super + e` | Dmon Files with a places sidebar, grid and list views, and folder search |
| `Super + b` | Firefox |
| `Super + w` | Wallpaper picker · `Ctrl + Alt + w` random wallpaper |
| `Super + v` | Clipboard history |
| `Super + h` | Searchable list of all shortcuts |
| `Super + Escape` / `Super + Ctrl + l` | Lock |
| `Super + q` | Close window |
| `Super + f` | Fullscreen · `Super + Shift + Space` floating |
| `Super + t` / `Super + s` | Tabbed / stacking layout · `Super + Shift + f` toggle split |
| `Super + 1..5` / `Super + Shift + 1..5` | Workspace / move window there |
| `Super + Tab` | Search open windows across workspaces |
| `Super + Ctrl + Left/Right` | Switch to the previous or next workspace on this display |
| `Super + Shift + h` | Hotspot popup |
| ``Super + ` `` / `Ctrl + Shift + Space` | OpenWhispr dictation / agent |
| `Super + Shift + n` | Dismiss notifications |
| `Print` / `Shift + Print` / `Super + Shift + s` | Screenshot full / area / area to clipboard |
| `Super + Shift + c` | Reload · `Super + Shift + e` exit |

## Documentation

- [Design system](docs/design-system.md) - tokens, themes, typography, spacing, motion (Dmon Flow), logo usage
- [CLI reference](docs/cli.md)
- [Dmon Command Hub](docs/command-hub.md)
- [Dmon Jarvis](docs/jarvis.md)
- [Dmon Gaming Hub](docs/gaming-hub.md)
- [Dmon Genesis](boot/grub/genesis/README.md) — GRUB theme, preview, and recovery
- [Dmon Awakening](docs/boot-splash.md) — Plymouth splash, preview, and uninstall
- [Dmon Gate](docs/sddm.md) — SDDM greeter, customization, and recovery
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

## Author & Connect

<div align="center">

<a href="https://github.com/ravindran-dev">
  <img src="https://github.com/ravindran-dev.png?size=160" width="92" height="92" alt="Ravindran S" />
</a>

### Ravindran S

<strong>Software Development Engineer</strong> · <strong>Systems, Edge AI &amp; Linux Craft</strong><br />
<sub>Engineering sub-1 GFLOP Edge AI models, low-level Linux systems, and keyboard-first Wayland environments.</sub>

<br /><br />

<a href="https://ravindran-dev.github.io">
  <img src="https://img.shields.io/badge/Portfolio-ravindran--dev.github.io-B8F53D?style=for-the-badge&logo=vercel&logoColor=090B0E" alt="Portfolio" />
</a>
<a href="https://github.com/ravindran-dev">
  <img src="https://img.shields.io/badge/GitHub-@ravindran--dev-181D24?style=for-the-badge&logo=github&logoColor=F4F6F8" alt="GitHub" />
</a>
<a href="https://www.linkedin.com/in/ravindran-s-982702327">
  <img src="https://img.shields.io/badge/LinkedIn-Ravindran%20S-0A66C2?style=for-the-badge&logo=linkedin&logoColor=white" alt="LinkedIn" />
</a>
<a href="https://leetcode.com/u/ravindrans_dev/">
  <img src="https://img.shields.io/badge/LeetCode-ravindrans__dev-FFA116?style=for-the-badge&logo=leetcode&logoColor=090B0E" alt="LeetCode" />
</a>
<a href="mailto:ravindrans.dev@gmail.com">
  <img src="https://img.shields.io/badge/Email-ravindrans.dev@gmail.com-EA4335?style=for-the-badge&logo=gmail&logoColor=white" alt="Email" />
</a>

<br /><br />

| Domain | Focus |
| :---: | :--- |
| **Linux &amp; Systems** | Wayland compositors, desktop tooling, Arch provisioning &amp; kernel-level security |
| **Edge AI &amp; ML** | Sub-1 GFLOP vision models, local LLM agents &amp; offline inference runtimes |
| **Full-Stack** | FastAPI, TypeScript / Next.js, native Kotlin &amp; hackathon-grade product builds |
| **Neovim (`R NVIM`)** | Minimal, fast, keyboard-first personal Neovim distribution |

</div>

## License

This project is licensed under the [MIT License](LICENSE).
