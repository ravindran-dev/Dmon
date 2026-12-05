# Architecture

```
branding/      logo.py (geometry), themes/*.json (tokens), templates/ (per-component)
assets/brand/  generated logo system        scripts/build-brand.py
boot/          Dmon Awakening Plymouth theme + distro-aware installer
cli/           dmon (python, stdlib only) + completions
core/lib/      dmon_theme.py (tokens for Python components)
sway/          Dmon Shell: sway config, swayfx.conf, helper scripts
waybar/        Dmon Panel + popups (GTK3 + layer-shell)
lock/          Dmon Lock (hyprlock)        wofi/  Dmon Launch
tests/         unittest suite (temp XDG dirs, never touches the live session)
```

Theme flow: `themes/<id>.json` → `dmon theme set` → templates rendered into
each app's own config format → components reloaded (sway IPC, SIGUSR2 to
waybar, `makoctl reload`, SIGUSR1 to kitty, popup servers restarted). GTK
stylesheets keep `@token` names and `@import "dmon-colors.css"`, so switching
theme never edits them.

No new daemons were added: Dmon Core is the CLI plus generated files. Event
sources are the existing ones (waybar modules, sway IPC subscriptions in the
popup/workspace scripts).
