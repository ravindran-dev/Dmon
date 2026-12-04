#!/usr/bin/env bash
# GRAPHITE - deploy the developer-edition swayfx desktop from this repo.
#
#   ./install-graphite.sh            deploy configs (backs up everything first)
#   ./install-graphite.sh --check    only report missing packages
#
# Never runs sudo. If packages are missing it prints the exact command to run.
# Everything it overwrites is copied to ~/.config/graphite-backup-<timestamp>/
# first. The Hyprland setup (~/.config/hypr, ~/.config/waybar) is never touched:
# the sway bar is installed to ~/.config/sway/waybar instead.
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
DOTFILES="${DOTFILES:-$HOME/dotfiles}"
CFG="$HOME/.config"
STAMP="$(date +%Y%m%d-%H%M%S)"
BACKUP="$CFG/graphite-backup-$STAMP"
WALLPAPER_SRC="${GRAPHITE_WALLPAPER:-$HOME/Pictures/wallpapers/Night monochrome.jpg}"

c_ok=$'\e[38;5;250m'; c_dim=$'\e[38;5;242m'; c_hi=$'\e[1;38;5;255m'; c_off=$'\e[0m'
say()  { printf '%s  %s%s\n' "$c_ok" "$*" "$c_off"; }
note() { printf '%s  %s%s\n' "$c_dim" "$*" "$c_off"; }
head_() { printf '\n%s%s%s\n' "$c_hi" "$*" "$c_off"; }

# ---------------------------------------------------------------- packages
REPO_PKGS=(polkit-kde-agent power-profiles-daemon upower scenefx waybar mako wofi rofi swaylock swayidle swaybg hyprlock awww kitty btop
           thunar tumbler gvfs hostapd iw nftables
           wl-clipboard cliphist grim slurp jq playerctl cava brightnessctl
           python-gobject gtk-layer-shell libnm networkmanager dnsmasq
           bluez bluez-utils pavucontrol libnotify imagemagick
           ttf-jetbrains-mono-nerd xdg-desktop-portal-wlr xdg-desktop-portal-gtk)

head_ "GRAPHITE · developer edition"
missing=()
for p in "${REPO_PKGS[@]}"; do
  # waybar-git etc. satisfy "waybar"
  pacman -Qq "$p" >/dev/null 2>&1 || pacman -Qqs "^$p(-git)?\$" >/dev/null 2>&1 || missing+=("$p")
done
compositor="vanilla sway"
sway --version 2>/dev/null | grep -qi swayfx && compositor="swayfx"
# What's RUNNING can differ from what's installed: right after `pacman -U
# swayfx` the live session is still the old sway binary until you re-login.
running="none"
if [[ -n ${SWAYSOCK:-} ]] && swaymsg -t get_version >/dev/null 2>&1; then
  running="vanilla sway"
  # Both report variant "sway"; the VERSION tells them apart: swayfx's
  # server reports its own (0.x), vanilla sway reports 1.x. Right after
  # `pacman -U swayfx` the live server is still the old binary until re-login.
  # (/proc/<pid>/exe is root-owned under SDDM, so it can't be inspected.)
  running_ver="$(swaymsg -t get_version 2>/dev/null | jq -r .human_readable)"
  installed_ver="$(sway --version 2>/dev/null | awk '{print $3}')"
  if [[ $compositor == swayfx && -n $running_ver && $installed_ver == "$running_ver"* ]]; then
    running="swayfx"
  fi
fi

if ((${#missing[@]})); then
  note "missing packages: ${missing[*]}"
  note "install with:  sudo pacman -S --needed ${missing[*]}"
else
  say "all repo packages present"
fi
if [[ $compositor != swayfx ]]; then
  pkg="$(ls -t "$HOME"/.cache/swayfx-build/swayfx/swayfx-[0-9]*.pkg.tar.zst 2>/dev/null | head -1 || true)"
  note "compositor is vanilla sway - swayfx effects (blur/corners/shadows) stay off until you install swayfx:"
  if [[ -n $pkg ]]; then
    note "  sudo pacman -S --needed scenefx && sudo pacman -U $pkg"
  else
    note "  yay -S swayfx      (replaces the sway package)"
  fi
else
  say "compositor: $(sway --version)"
fi
[[ ${1:-} == --check ]] && exit 0

# ---------------------------------------------------------------- helpers
backup() { # backup <path...>
  local p
  for p in "$@"; do
    [[ -e $p || -L $p ]] || continue
    local rel="${p#"$CFG"/}"
    mkdir -p "$BACKUP/$(dirname "$rel")"
    cp -a "$p" "$BACKUP/$rel"
  done
}
put() { # put <src> <dst> [mode]
  install -Dm"${3:-644}" "$1" "$2"
}

head_ "backing up -> $BACKUP"
backup "$CFG/sway" "$CFG/mako" "$CFG/swaylock" "$CFG/wofi" "$CFG/foot/foot.ini" "$CFG/open-whispr/.env" \
       "$CFG/kitty/kitty.conf" "$CFG/btop/btop.conf" "$CFG/rofi/hotspot.rasi"
[[ -d $BACKUP ]] && say "saved" || note "nothing to back up"

# ---------------------------------------------------------------- sway
head_ "sway"
put "$REPO/sway/config"      "$CFG/sway/config"
# swayfx directives hard-error on vanilla sway; the include is non-fatal when
# the file is absent, so only ship it when swayfx is the compositor.
if [[ $compositor == swayfx ]]; then
  put "$REPO/sway/swayfx.conf" "$CFG/sway/swayfx.conf"
else
  rm -f "$CFG/sway/swayfx.conf"
  note "vanilla sway: swayfx.conf withheld - rerun this script after installing swayfx"
fi
for s in idle.sh lock.sh power-mode.sh power-mode.py wifi-smart-switch.py screenshot.sh screenshot-toast.py show_keybindings.sh before-sleep.sh clipboard-popup.sh \
         lid-close.sh lid-open.sh power-menu.sh resume-fix.sh volume-osd.sh volume-osd-gtk.py \
         volume-osd-daemon.sh brightness.sh session-cleanup.sh workspace-renumber.py workspace-renumber-daemon.sh autotiling.py animations.py sni-watcher.py; do
  put "$REPO/sway/$s" "$CFG/sway/$s" 755
done
say "config, swayfx.conf, helper scripts"

# ---------------------------------------------------------------- waybar (sway-only copy)
head_ "waybar -> ~/.config/sway/waybar"
W="$CFG/sway/waybar"
put "$REPO/waybar/config"                    "$W/config"
put "$REPO/waybar/style.css"                 "$W/style.css"
put "$REPO/waybar/network-popup.css"         "$W/network-popup.css"
put "$REPO/waybar/hotspot.rasi"              "$W/hotspot.rasi"
put "$REPO/waybar/media-visualizer-cava.conf" "$W/media-visualizer-cava.conf"
for s in "$REPO"/waybar/scripts/*; do [[ -f $s ]] && put "$s" "$W/scripts/$(basename "$s")" 755; done
for d in wifi-popup bluetooth-popup volume-popup calendar-popup hotspot-popup wallpaper-popup notifications-popup media-popup power-popup; do
  for f in "$REPO/waybar/$d"/*.py "$REPO/waybar/$d"/styles.css; do
    [[ -f $f ]] || continue
    put "$f" "$W/$d/$(basename "$f")"
  done
  chmod 755 "$W/$d/"*_popup.py
done
say "bar, popups, media visualizer"

# ---------------------------------------------------------------- hotspot (dotfiles)
head_ "hotspot suite (from $DOTFILES/hotspot)"
if [[ -f $DOTFILES/hotspot/hotspot.py ]]; then
  put "$DOTFILES/hotspot/hotspot.py"   "$W/scripts/hotspot.py" 755
  put "$DOTFILES/hotspot/hotspot.rasi" "$CFG/rofi/hotspot.rasi"
  say "hotspot.py -> waybar module + \$mod+Shift+h; graphite rofi theme"
else
  note "skipped: $DOTFILES/hotspot not found"
fi
stale=0
for pair in hotspot/graphite-hotspot-helper:graphite-hotspot-helper hotspot/graphite-hotspot-helper:graphite-hotspot-ap system/graphite-powerd:graphite-powerd; do
  cmp -s "$REPO/${pair%:*}" "/usr/local/bin/${pair#*:}" || stale=1
done
if ((stale)); then
  note "root pieces (hotspot helpers, power daemon) missing or outdated - install with:"
  note "  sudo $REPO/install-root.sh"
fi

# ---------------------------------------------------------------- mako / swaylock / wofi
head_ "mako, swaylock, wofi"
put "$REPO/mako/config"          "$CFG/mako/config"
put "$REPO/swaylock/config"      "$CFG/swaylock/config"      # fallback locker
put "$REPO/lock/hyprlock.conf"   "$CFG/sway/graphite/hyprlock.conf"
put "$REPO/lock/lockinfo.sh"     "$CFG/sway/graphite/lockinfo.sh" 755
put "$REPO/wofi/config"          "$CFG/wofi/config"
put "$REPO/wofi/clipboard-config" "$CFG/wofi/clipboard-config"
put "$REPO/wofi/power-config"     "$CFG/wofi/power-config"
put "$REPO/wofi/style.css"       "$CFG/wofi/style.css"
say "done"

# ---------------------------------------------------------------- kitty / btop
head_ "kitty, btop"
put "$REPO/kitty/graphite.conf" "$CFG/kitty/graphite.conf"
[[ -f $CFG/kitty/kitty.conf ]] || : > "$CFG/kitty/kitty.conf"     # fresh install
if ! grep -q '^include graphite.conf' "$CFG/kitty/kitty.conf"; then
  printf '\n# GRAPHITE theme (swayfx repo) - keep last so it overrides earlier colours\ninclude graphite.conf\n' >> "$CFG/kitty/kitty.conf"
fi
put "$REPO/btop/graphite.theme" "$CFG/btop/themes/graphite.theme"
[[ -f $CFG/btop/btop.conf ]] || printf 'color_theme = "graphite"\ntheme_background = true\n' > "$CFG/btop/btop.conf"
if [[ -f $CFG/btop/btop.conf ]]; then
  sed -i 's|^color_theme = .*|color_theme = "graphite"|; s|^theme_background = .*|theme_background = true|' "$CFG/btop/btop.conf"
fi
say "kitty includes graphite.conf; btop color_theme = graphite"

# ---------------------------------------------------------------- wallpaper picker (awww)
put "$REPO/wallpaper/wallpaper.py" "$CFG/sway/wallpaper/wallpaper.py" 755

# ---------------------------------------------------------------- file manager
# Thunar in neutral dark GTK wherever it is launched from (xdg "open folder")
put "$REPO/applications/thunar.desktop" "$HOME/.local/share/applications/thunar.desktop"
update-desktop-database "$HOME/.local/share/applications" 2>/dev/null || true

# ---------------------------------------------------------------- default terminal
put "$REPO/xdg-terminals.list" "$CFG/xdg-terminals.list"   # xdg-terminal-exec -> kitty

# ---------------------------------------------------------------- foot
head_ "foot (terminal)"
put "$REPO/foot/foot.ini" "$CFG/foot/foot.ini"
say "graphite colours, select-to-copy (new foot windows)"

# ---------------------------------------------------------------- openwhispr (dotfiles)
head_ "openwhispr (from $DOTFILES/openwhispr)"
if [[ -f $DOTFILES/openwhispr/open-whispr.env ]]; then
  put "$DOTFILES/openwhispr/open-whispr.env" "$CFG/open-whispr/.env"
  [[ -f $DOTFILES/openwhispr/open-whispr-flags.conf ]] && put "$DOTFILES/openwhispr/open-whispr-flags.conf" "$CFG/open-whispr-flags.conf"
  if [[ -d $DOTFILES/openwhispr/waybar/fonts ]]; then
    mkdir -p "$HOME/.local/share/fonts"
    cp -n "$DOTFILES/openwhispr/waybar/fonts/"* "$HOME/.local/share/fonts/" 2>/dev/null || true
    fc-cache -f "$HOME/.local/share/fonts" >/dev/null 2>&1 || true
  fi
  say "env (corner pill auto-hides), bar button, Super+\` / Ctrl+Shift+Space"
  [[ -x /opt/openwhispr/open-whispr ]] || note "OpenWhispr app not found in /opt/openwhispr - button stays dim"
else
  note "skipped: $DOTFILES/openwhispr not found"
fi

# ---------------------------------------------------------------- pipewire clean mic
# WebRTC echo-cancel/noise-suppress "Clean Mic" source (used by OpenWhispr)
put "$REPO/pipewire-clean-mic.conf" "$CFG/pipewire/pipewire.conf.d/60-graphite-clean-mic.conf"

# ---------------------------------------------------------------- paths
# The repo files name the author's home; point them at this user's.
if [[ $HOME != /home/ravi ]]; then
  grep -rlI /home/ravi "$CFG/sway" "$CFG/swaylock" "$CFG/mako" "$CFG/wofi" 2>/dev/null \
    | xargs -r sed -i "s|/home/ravi|$HOME|g"
  say "paths rewritten for $HOME"
fi

# ---------------------------------------------------------------- wallpaper
head_ "wallpaper"
G="$CFG/sway/graphite"; mkdir -p "$G"
if command -v magick >/dev/null && [[ -f $WALLPAPER_SRC ]]; then
  # greyscale, pulled down ~35% so lamps never glare, slight vignette
  magick "$WALLPAPER_SRC" -colorspace Gray -resize '2560x1600^' -gravity center -extent 2560x1600 \
         -level 0%,140% -modulate 65 \
         \( +clone -fill black -colorize 100 -fill white -draw 'ellipse 1280,800 1500,1000 0,360' -blur 0x220 \) \
         -compose multiply -composite "$G/wallpaper.png"
  # keep the lock screen made from a wallpaper picked with Super+W
  [[ -f $G/wallpaper.json ]] || magick "$G/wallpaper.png" -blur 0x28 -modulate 55 "$G/lockscreen.png"
  say "$G/wallpaper.png, lockscreen.png"
elif command -v magick >/dev/null; then
  magick -size 2560x1600 radial-gradient:'#19191b-#0a0a0b' "$G/wallpaper.png"
  cp "$G/wallpaper.png" "$G/lockscreen.png"
  note "source image not found - generated a plain graphite gradient"
else
  note "imagemagick missing - sway falls back to a flat #0a0a0b background"
fi

# ---------------------------------------------------------------- nvidia (if opted in)
# Redeploying the bar config would drop the injected custom/gpu module, so
# re-apply the NVIDIA layer whenever it was installed before.
if [[ -f $CFG/sway/nvidia.conf && -x $REPO/nvidia/install-nvidia.sh ]]; then
  head_ "nvidia layer (previously installed)"
  GRAPHITE_NO_RELOAD=1 "$REPO/nvidia/install-nvidia.sh" | grep -E '^  (installed|waybar)' || true
fi

# ---------------------------------------------------------------- warm popups
# Restart the pre-imported popup servers so they run the code just installed.
for p in $(pgrep -f -- "_popup.py --serve" || true); do
  [[ "$(cat /proc/$p/comm 2>/dev/null)" == python3 ]] && kill "$p" 2>/dev/null || true
done
if [[ -n ${SWAYSOCK:-} ]]; then
  for p in wifi bluetooth volume calendar hotspot wallpaper notifications media power; do
    (setsid python3 "$W/$p-popup/${p}_popup.py" --serve >/dev/null 2>&1 &)
  done
  [[ -x $HOME/.local/bin/ai-usage-popup ]] && (setsid "$HOME/.local/bin/ai-usage-popup" --serve >/dev/null 2>&1 &)
fi

# ---------------------------------------------------------------- apply
head_ "apply"
if [[ -n ${SWAYSOCK:-} ]] && swaymsg -t get_version >/dev/null 2>&1; then
  if [[ $compositor == swayfx && $running != swayfx ]]; then
    note "swayfx is installed but this session still runs the old sway binary -"
    note "NOT reloading (it would reject swayfx.conf). Log out and pick"
    note "\"SwayFX (Graphite · hybrid GPU)\" at the login screen."
    pkill -USR2 -x waybar 2>/dev/null && say "waybar reloaded (bar changes are live)"
  elif sway --validate -c "$CFG/sway/config" 2>&1 | grep -q 'ERROR'; then
    note "config validation reported errors - NOT reloading:"
    sway --validate -c "$CFG/sway/config" 2>&1 | grep ERROR | sed 's/^/    /'
  else
    swaymsg reload >/dev/null && say "sway reloaded"
  fi
  if command -v mako >/dev/null; then
    pkill -x swaync 2>/dev/null || true
    pgrep -x mako >/dev/null && makoctl reload || (setsid mako >/dev/null 2>&1 &)
    say "mako active"
  fi
else
  note "not inside sway - log into the sway session to see it"
fi
printf '\n%sGRAPHITE installed.%s  backup: %s\n' "$c_hi" "$c_off" "$BACKUP"
