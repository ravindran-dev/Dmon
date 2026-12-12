# Architecture

```
branding/      logo.py (geometry), themes/*.json (tokens), templates/ (per-component)
assets/brand/  generated logo system        scripts/build-brand.py
boot/          Dmon Awakening Plymouth theme + distro-aware installer
cli/           shell completions for the dmon command
core/          Dmon Gaming Hub (core/lib, core/gaming-engine); dmon_theme.py (tokens for Python apps)
sway/          Dmon Shell: sway config, swayfx.conf, helper scripts
rust/          dmon-cli (the dmon command, Google account, cursor theme, Firefox helper)
               dmon-daemon (background services, bar modules, AI usage monitor)
               dmon-popups (bar popups, toasts and on-screen displays, GTK3 + layer-shell)
waybar/        Dmon Panel config and the popups' stylesheets
lock/          Dmon Lock (hyprlock)        wofi/  Dmon Launch
tests/         Python tests; each Rust crate has its own (temp homes, never the live session)
```

Theme flow: `themes/<id>.json` → `dmon theme set` → templates rendered into
each app's own config format → components reloaded (sway IPC, SIGUSR2 to
waybar, `makoctl reload`, SIGUSR1 to kitty; popups read the colours each time they open). GTK
stylesheets keep `@token` names and `@import "dmon-colors.css"`, so switching
theme never edits them.

Scripts and configs start the Rust programs through `sway/dmon-run.sh`.
