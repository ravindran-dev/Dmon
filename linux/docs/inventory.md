# Implementation inventory (repository audit)

Audit of the existing Dmon Desktop repository (`~/dmon`, formerly `~/swayfx`; origin
`github.com/ravindran-dev/Dmon`) made before building Dmon Linux, and how each
part is packaged. Date: 2026-12-11.

## What existed

| Area | Location | State before Dmon Linux |
| --- | --- | --- |
| Desktop config (SwayFX) | `sway/config`, `sway/swayfx.conf`, ~35 helper scripts | Deployed into `~/.config/sway` by `install-dmon.sh` |
| Dmon Panel | `waybar/` (config, CSS, 13 GTK popups incl. Hub, launcher, wifi, bluetooth, volume, media) | Deployed to `~/.config/sway/waybar` |
| Dmon Hub | `waybar/hub-popup/` (Super / Super+Space) | Same |
| Dmon Pulse (launch loader) | `dmon-popups launch-toast` | Same |
| Dmon Lock | `lock/` (hyprlock + Quickshell animated lock) | Same |
| Design tokens / themes | `branding/themes/*.json` (8), `branding/templates/*` | Copied to `~/.local/share/dmon` |
| Dmon CLI | `rust/dmon-cli` (theme, status, doctor, reload, backup, restore, boot, wallpaper, ...) | `~/.local/bin/dmon` |
| Gaming Hub | `core/gaming-engine` | `~/.local/share/dmon/lib/dmon-gaming-engine` |
| Theme library for extensions | `linux/sdk/rust` (`dmon-sdk` crate) | `/usr/share/dmon/sdk/rust` |
| Dmon Genesis (GRUB) | `boot/grub/genesis/` (builder, validator, built `theme/` and `theme-spotlight/`) | Manual `sudo install.sh` |
| Dmon Awakening (Plymouth) | `boot/plymouth/` (built `dmon/`) | `dmon boot install` (sudo) |
| Dmon Gate (SDDM) | `session/sddm/dmon-gate`, `session/sddm/dmon-lofi` | Manual `sudo install.sh` |
| Root pieces | `install-root.sh`, `hotspot/`, `system/graphite-powerd` | Installed into `/usr/local`; packaged as `dmon-system` |
| Tests | `#[cfg(test)]` and `tests/` in each Rust crate | run with `make test` |

## Findings

**Hardcoded paths.** `/home/ravi` appears in `sway/config` (37 lines),
`sway/swayfx.conf`, `sway/power-menu.sh`, `waybar/style.css`,
`waybar/network-popup.css`, `wofi/style.css`, `applications/wofi/style.css`,
`nvidia/*`, `ai-usage/*`. *Packaging:* `dmon-build stage` replaces it with `@HOME@`;
`dmon-seed` substitutes the logged-in user's home. A package `check()` fails
the build if any remain.

**Author-specific integrations** (stripped from packaged defaults, kept in the
repo): AI usage widgets (`ai-usage/`, needs the author's accounts), OpenWhispr
dictation (`/opt/openwhispr`, `~/dotfiles/openwhispr`), the NVIDIA
hybrid layer (`nvidia/`, specific to an Intel + RTX 4050 laptop), and the
Firefox new-tab add-on (`browser/`).

**Privileged scripts.** `install-root.sh`, `boot/install-boot-splash.sh`,
`boot/grub/genesis/install.sh`, `session/sddm/*/install.sh` all write system
files with sudo. *Packaging:* system files are package-owned instead; nothing
runs privileged scripts at install time. The scripts stay for Dmon Desktop
users who install from the repo.

**Overwrites user data.** `install-dmon.sh` overwrites `~/.config/sway`,
`~/.config/wofi` and others (after backing them up). *Packaging:* replaced by
`dmon-seed`, which never overwrites a file the user edited.

**Services.** `graphite-powerd` (root daemon) is in `dmon-system` and is
switched on by the installer. `dmon-voice-mic.service` (user) is not packaged.
The runtime power rules for every PCI and I2C device that `install-root.sh`
adds stay out of the package: they have only been tried on one computer.

**Dependencies.** Every runtime dependency is in the official Arch
repositories except **SwayFX** (AUR). Dmon ships SwayFX as its own audited,
pinned binary package. `scenefx` and `wlroots0.20` come from `extra`.

**Licensing gaps.** The repository is MIT (`LICENSE`). Inter and Orbitron
fonts are OFL (licences included). The `dmon-lofi` SDDM theme and the
`theme-spotlight` GRUB variant use the author's lofi wallpaper, whose licence
is unknown, so it is **not** redistributed: packages ship an original
generated gradient instead, and `theme-spotlight` is not packaged.

## Package map

| Package | Contents (from `rust/dmon-build/src/stage.rs`) |
| --- | --- |
| `dmon-core` | `dmon` CLI, `/usr/share/dmon` (themes, templates, profiles, brand assets, libs, schemas), `dmon-core` IPC service + user unit, completions, icons. Provides `dmon-cli dmon-themes dmon-icons dmon-cursors` |
| `dmon-shell` | Desktop defaults (`/usr/share/dmon/desktop/config`, MANIFEST), `dmon-session`, `dmon-seed`, session entry, fallback session. Provides `dmon-session dmon-panel dmon-hub dmon-control dmon-notify dmon-pulse dmon-lock` |
| `dmon-system` | Helpers that run as root through polkit, in `/usr/lib/dmon`: firewall, website blocking, restore points (with their pacman hook), hotspot, NVIDIA power, and the power service |
| `dmon-wallpapers` | Generated wallpapers in 3 sizes |
| `dmon-grub-theme` | Dmon Genesis + `/boot` sync hook |
| `dmon-plymouth` | Dmon Awakening |
| `dmon-sddm-theme` | Dmon Lofi (default) and Dmon Gate |
| `dmon-branding` | `os-release` (Dmon Linux only), defaults, logo |
| `dmon-keyring` / `dmon-mirrorlist` | Signing keys / repository servers |
| `dmon-installer` / `dmon-recovery` / `dmon-sdk` | Tools of the same name |
| `dmon-base`, `dmon-desktop`, `dmon-minimal`, `dmon-developer` | Metapackages (`dmon-base` also ships these docs) |
| `dmon-camera` | Dmon Camera: camera, video recorder and document scanner (`rust/dmon-camera`, `apps/dmon-camera`) |
| `dmon-clock` | Dmon Clock: clock, alarms, stopwatch and countdown timer (`rust/dmon-clock`, `apps/dmon-clock`) |
| `archon` | Archon app store, command and install helper, from a pinned commit of its own repository |
| `swayfx` | Third-party, pinned 0.6.1 |

Not built because no implementation exists yet, and the spec forbids empty
packages: `dmon-studio` (Theme Studio app), `dmon-welcome` (onboarding app).
The spec allows consolidation, so `dmon-session`, `dmon-panel`, `dmon-hub`,
`dmon-control`, `dmon-notify`, `dmon-pulse` and `dmon-lock` are virtual names
provided by `dmon-shell`; `dmon-themes`, `dmon-icons` and `dmon-cursors` are
provided by `dmon-core`.
