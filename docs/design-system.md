# Dmon Design System

## Tokens
Every colour on every Dmon surface comes from one theme file in
`branding/themes/<id>.json`. `dmon theme set <id>` renders
`branding/templates/*` into each component (see [architecture](architecture.md)).

| Token | Role | Void |
|---|---|---|
| `bg0` | primary background, terminal background | `#090B0E` |
| `bg1` | secondary background, glass panels (`alpha(@bg1, glass)`) | `#101419` |
| `surface` | cards, inputs | `#181D24` |
| `elevated` | raised surfaces, unfocused borders | `#222831` |
| `border` | hairlines, rings | `#2A323C` |
| `faint` | disabled, tracks, inactive meters | `#46505C` |
| `fg` / `fg2` / `fg3` | primary / secondary / muted text | `#F4F6F8` `#A4ADB8` `#9AA1AA` |
| `accent` / `accent_hover` / `on_accent` | signature accent, hover, text on accent | `#B8F53D` `#CCFF65` `#0B1003` |
| `success` `warning` `error` `info` | status | `#48D597` `#F5C451` `#F87171` `#79AAFF` |
| `magenta` `cyan` | terminal palette only | |
| `overlay` / `shadow` | white (dark themes) or black (Frost) for hairlines; shadows | |

GTK surfaces use the names directly (`@accent`, `alpha(@overlay, 0.06)`);
SDK extensions call `dmon_sdk::theme::rgb("accent")`.

**Accent rule:** the accent marks *state*: focused window, active workspace,
checked switches, sliders, the selected launcher row, progress. Never
decoration, never body text.

## Themes
Void (default) · Frost (light; lime deepened to `#4F7A00` for contrast on
white) · AMOLED (true black) · Aurora (night blue, aurora green) · Carbon
(neutral graphite, lime) · Ember (warm, orange) · Mono (monochrome; the former
GRAPHITE look).

The bundled themes provide at least 4.5:1 contrast for text and status
colours on `bg0`, `bg1`, `surface`, and `elevated`. The `on_accent` colour
meets the same target on `accent` and `accent_hover`. Use `fg3` for muted
text and reserve `faint` for decoration and disabled controls. The palette
checks in `rust/dmon-cli/tests/design.rs` cover solid colours. Check tinted
or translucent controls on their actual backgrounds.
[WCAG contrast guidance](https://www.w3.org/WAI/WCAG22/Understanding/contrast-minimum.html)

## Typography
- UI, panel and popups: JetBrains Mono Nerd Font (the original GRAPHITE face,
  kept by choice).
- Icons: JetBrains Mono Nerd Font. In waybar/GTK markup the glyph **and its
  trailing space** sit inside `<span font_family='JetBrainsMono Nerd Font'
  fgalpha='78%'>`: the UI font's narrow space lets the wide glyph collide
  with the value otherwise. No hardcoded icon colours: alpha follows the theme.
- Terminal: JetBrains Mono. Sizes: panel 13 px, popups 12-13 px, clock 124 px.

## Spacing, radius, elevation
4 px grid (paddings 4/8/12/16). Radius: bar and launcher 14, capsules and
popup cards 10-12, notifications 12, windows 8 (swayfx). Elevation comes from a
1 px `border` hairline plus a soft shadow; blur only on swayfx and
desaturated (`blur_saturation 0`).

Waybar's right side uses shared `surface` capsules for connectivity, system
status, and clock and power. Each control uses `elevated` on hover. The
Power menu uses the same tokens for its tiles. Popup frames share
`waybar/popup.css`. The panel
monogram preserves the small SVG master's geometry and uses the active
`fg` and `accent` tokens.

## Motion: Dmon Flow
| Interaction | Duration |
|---|---|
| hover / press | 80-120 ms |
| small transitions (capsules, rows) | 120-200 ms |
| popovers | 150-220 ms |
| window open/close/move (swayfx) | 220 ms |
| workspace switch (Dmon SwayFX) | ~125 ms |
| boot intro | ~1.85 s; loader loop 1.4 s |

`dmon motion full|reduced|off` sets `appearance.motion` and applies swayfx
`animation_duration_ms` live (0 for reduced/off). The boot splash has its own
static variant (`dmon boot install --static`) because Plymouth cannot read
user settings.

Dmon's Waybar popups choose an output and calculate their position before
becoming visible. SwayFX supplies the bar's current dimensions through IPC.
On standard Sway, the default bar spacing supplies the fallback. Anchored
popups fade in and slide down from the bar by up to 6 logical pixels over
180 ms. Native panel buttons and popup controls show an inset shadow during
a press. Reduced motion and GTK's disabled animations setting show popups
at their final position immediately.
The bar stays clickable while a popup is open. Selecting another module
closes the previous popup before the next one appears. Network Speed opens
under the Network control and starts only on demand.

## Logo
Source of truth: `rust/dmon-build/src/logo.rs` (geometry traced from the reference art
and redrawn as clean vectors). `rust/dmon-build/run.sh brand` builds everything in
`assets/brand/`:

- `svg/dmon-mark*.svg`: dark, light, white, black, accent, small (16-32 px:
  heavier stroke, single accent tile)
- `svg/dmon-symbolic.svg`: one colour (`currentColor`), for icon themes and the tray
- `svg/dmon-lockup-{horizontal,vertical}[-light].svg`, `dmon-lockup-vertical-tagline.svg`, `dmon-wordmark*.svg`
- `svg/dmon-app-icon.svg`, `favicon.svg`, `favicon.ico`, `svg/dmon-awakening.svg` (animated, honours reduced motion)
- `png/{app-icon,mark,mark-light}/…-{16…1024}.png`, `png/tray/`, `png/mono/`, `png/lockup/`
- `ascii/dmon.txt`, `ascii/dmon-fastfetch.txt`: generated from the vector, not hand-drawn

Do: keep clear space of one tile around the mark; use the light variant on
light backgrounds; use the small mark below 48 px. Don't: recolour the tab
outside the theme accent, add glow/neon outlines, rotate or skew, or put the
mark on every notification.
