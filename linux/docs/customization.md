# Customisation

## Themes

    dmon theme list
    dmon theme apply cyberpunk        # cyberpunk, void, aurora, carbon, frost, amoled, ember, dusk, dune, minimal, ... (or Super+S)
    dmon theme preview frost

Themes are JSON token files (`/usr/share/dmon/themes`, schema
`/usr/share/dmon/schemas/theme-v1.json`). Your own go in
`~/.config/dmon/themes/<id>.json` or are made with `dmon sdk new theme`.

## Profiles

    dmon profile list
    dmon profile apply focus          # default, focus, battery, presentation

A profile sets theme, motion and lock behaviour in one step.

## Configuration layers

Lowest to highest priority:

1. `/usr/share/dmon/desktop/config` - package defaults (never edit)
2. `/etc/dmon/defaults.toml`, `/etc/dmon/sway.d/*` - system administrator
3. `~/.config/sway`, `~/.config/dmon/config.toml` - you

The sway config includes `/usr/share/dmon/sway.d/*` and `/etc/dmon/sway.d/*`,
so system snippets work without editing your config.

When a package update changes a default you edited, your file stays as it is
and the new default goes to `~/.local/state/dmon/pending/` (`dmon repair`
lists them). `dmon repair --reset-desktop` restores all defaults after a backup.
