#!/usr/bin/env bash
# Dmon Desktop - deploy Dmon (a desktop experience powered by Sway) from this repo.
#
#   ./install-dmon.sh              deploy (backs up everything it touches first)
#   ./install-dmon.sh --check      only report missing packages / compositor state
#   ./install-dmon.sh --uninstall  remove Dmon's own files (keeps your backups)
#
# Never runs sudo. If packages are missing it prints the exact command to run;
# the optional boot splash is a separate, explicit step (`dmon boot install`).
# Everything it overwrites is copied to ~/.config/dmon-backup-<timestamp>/
# first. The Hyprland setup (~/.config/hypr, ~/.config/waybar) is never touched:
# the sway bar is installed to ~/.config/sway/waybar instead.
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
DOTFILES="${DOTFILES:-$HOME/dotfiles}"
CFG="$HOME/.config"
STAMP="$(date +%Y%m%d-%H%M%S)"
BACKUP="$CFG/dmon-backup-$STAMP"
DATA="${XDG_DATA_HOME:-$HOME/.local/share}/dmon"
WALLPAPER_SRC="${GRAPHITE_WALLPAPER:-$HOME/Pictures/wallpapers/Night monochrome.jpg}"

c_ok=$'\e[38;2;184;245;61m'; c_dim=$'\e[38;5;244m'; c_hi=$'\e[1;38;5;255m'; c_off=$'\e[0m'
say()  { printf '%s  %s%s\n' "$c_ok" "$*" "$c_off"; }
note() { printf '%s  %s%s\n' "$c_dim" "$*" "$c_off"; }
head_() { printf '\n%s%s%s\n' "$c_hi" "$*" "$c_off"; }

# ---------------------------------------------------------------- packages
REPO_PKGS=(polkit-kde-agent power-profiles-daemon upower scenefx waybar mako wofi rofi swaylock swayidle swaybg hyprlock quickshell awww kitty btop
           thunar tumbler gvfs hostapd iw nftables rust pkgconf
           wl-clipboard cliphist grim slurp tesseract tesseract-data-eng jq playerctl cava brightnessctl
           gtk3 sqlite gtk-layer-shell libsecret curl libnm libpulse networkmanager dnsmasq
           bluez bluez-utils pavucontrol libnotify libayatana-appindicator imagemagick
           bubblewrap ffmpeg poppler ghostscript python python-gobject
           ttf-jetbrains-mono-nerd fastfetch xdg-desktop-portal-wlr xdg-desktop-portal-gtk librsvg)
OPT_PKGS=(plymouth gamemode mangohud)

# ---------------------------------------------------------------- uninstall
if [[ ${1:-} == --uninstall ]]; then
  head_ "dmon · uninstall"
  rm -f "$HOME/.local/bin/dmon"
  rm -f "$HOME/.local/bin/dmon-jarvis" "${XDG_DATA_HOME:-$HOME/.local/share}/applications/org.dmon.Jarvis.desktop"
  rm -f "${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/256x256/apps/dmon-jarvis.png"
  rm -f "${XDG_DATA_HOME:-$HOME/.local/share}/applications/org.dmon.Gaming.desktop"
  rm -f "${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/256x256/apps/dmon-gaming.png"
  service="${XDG_DATA_HOME:-$HOME/.local/share}/dbus-1/services/org.gnome.NautilusPreviewer.service"
  if grep -qs dmon-popups "$service"; then rm -f "$service"; fi
  rm -rf "$DATA" "$CFG/dmon/theme"
  [[ $(readlink "$CFG/fastfetch/config.jsonc") == dmon.jsonc ]] && rm -f "$CFG/fastfetch/config.jsonc"
  rm -f "$CFG/sway/dmon-theme.conf" "$CFG/sway/dmon-theme-fx.conf" "$CFG/kitty/dmon-theme.conf" \
        "$CFG/foot/dmon-theme.ini" "$CFG/btop/themes/dmon.theme" "$CFG/fastfetch/dmon.jsonc" \
        "$HOME/.local/share/bash-completion/completions/dmon" "$HOME/.local/share/zsh/site-functions/_dmon" \
        "$CFG/fish/completions/dmon.fish"
  find "$CFG/sway/waybar" "$CFG/wofi" -name dmon-colors.css -type l -delete 2>/dev/null || true
  for s in 16 22 24 32 48 64 128 256 512; do rm -f "$HOME/.local/share/icons/hicolor/${s}x${s}/apps/dmon.png"; done
  rm -f "$HOME/.local/share/icons/hicolor/scalable/apps/dmon.svg" "$HOME/.local/share/icons/hicolor/symbolic/apps/dmon-symbolic.svg"
  say "removed the dmon CLI, data, generated theme files and icons"
  note "config files that include them still load (the includes are non-fatal)."
  note "to return to your previous setup, copy back a backup:"
  ls -1d "$CFG"/dmon-backup-* "$CFG"/graphite-backup-* 2>/dev/null | tail -3 | sed 's/^/    /'
  note "the boot splash is separate: dmon boot uninstall (if you installed it)"
  exit 0
fi

head_ "dmon · own your space."
missing=()
for p in "${REPO_PKGS[@]}"; do
  # waybar-git etc. satisfy "waybar"
  pacman -Qq "$p" >/dev/null 2>&1 || pacman -Qqs "^$p(-git)?\$" >/dev/null 2>&1 || missing+=("$p")
done
compositor="vanilla sway"
grep -qi swayfx <<<"$(sway --version 2>/dev/null)" && compositor="swayfx"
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
optmiss=()
for p in "${OPT_PKGS[@]}"; do pacman -Qq "$p" >/dev/null 2>&1 || optmiss+=("$p"); done
((${#optmiss[@]})) && note "optional: ${optmiss[*]}  (plymouth: boot splash, gamemode/mangohud: Gaming Hub)"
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

# Dmon's own programs are built first: if that fails, nothing has been touched.
head_ "building the Rust programs"
command -v cargo >/dev/null && command -v pkg-config >/dev/null || {
  note "cargo and pkg-config are needed:  sudo pacman -S --needed rust pkgconf"
  exit 1
}
BUILD="${XDG_CACHE_HOME:-$HOME/.cache}/dmon"
for crate in dmon-daemon dmon-popups dmon-cli dmon-build; do
  CARGO_TARGET_DIR="$BUILD/$crate-build" cargo build --release --locked --manifest-path "$REPO/rust/$crate/Cargo.toml" || {
    note "$crate could not be built - nothing was installed"
    exit 1
  }
done
CARGO_TARGET_DIR="$BUILD/gaming-build" cargo build --release --locked --manifest-path "$REPO/core/gaming-engine/Cargo.toml" || {
  note "the Gaming Hub could not be built (needs gtk3 and sqlite) - nothing was installed"
  exit 1
}
bash "$REPO/waybar/build-file-drop.sh" "$BUILD/waybar-file-drop.so"
bash "$REPO/files/build.sh" "$BUILD/libdmon-files.so"
say "built"

head_ "backing up -> $BACKUP"
backup "$CFG/sway" "$CFG/mako" "$CFG/swaylock" "$CFG/wofi" "$CFG/foot/foot.ini" "$CFG/open-whispr/.env" \
       "$CFG/kitty/kitty.conf" "$CFG/btop/btop.conf" "$CFG/rofi/hotspot.rasi" "$CFG/dmon/config.toml"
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
for s in idle.sh lock.sh lock-power.sh autolock-enabled.sh screenshot.sh text-grab.sh launch.sh exam-mode.sh show_keybindings.sh before-sleep.sh clipboard-popup.sh \
         lid-close.sh lid-open.sh power-menu.sh resume-fix.sh volume-osd.sh \
         brightness.sh dmon-run.sh popups-serve.sh session-cleanup.sh waybar-run.sh polkit-agent.sh polkit-center.sh appearance.sh notify-state.sh; do
  put "$REPO/sway/$s" "$CFG/sway/$s" 755
done
say "config, swayfx.conf, helper scripts"
for crate in dmon-daemon dmon-popups; do
  put "$BUILD/$crate-build/release/$crate" "$HOME/.local/lib/dmon/$crate" 755
done
say "Rust programs -> ~/.local/lib/dmon"

# ---------------------------------------------------------------- waybar (sway-only copy)
head_ "waybar -> ~/.config/sway/waybar"
W="$CFG/sway/waybar"
put "$BUILD/waybar-file-drop.so" "$HOME/.local/lib/dmon/waybar-file-drop.so"
put "$REPO/waybar/config"                    "$W/config"
put "$REPO/waybar/style.css"                 "$W/style.css"
put "$REPO/waybar/popup.css"                 "$W/popup.css"
put "$REPO/waybar/network-popup.css"         "$W/network-popup.css"
put "$REPO/waybar/hotspot.rasi"              "$W/hotspot.rasi"
put "$REPO/waybar/media-visualizer-cava.conf" "$W/media-visualizer-cava.conf"
for i in "$REPO"/waybar/icons/*.svg; do put "$i" "$W/icons/$(basename "$i")"; done
for s in "$REPO"/waybar/scripts/*; do [[ -f $s ]] && put "$s" "$W/scripts/$(basename "$s")" 755; done
POPUPS=(wifi-popup bluetooth-popup volume-popup calendar-popup hotspot-popup wallpaper-popup notifications-popup media-popup power-popup netspeed-popup hub-popup launcher-popup gpu-popup clipboard-popup profile-popup battery-popup shield-popup focus-popup tools-popup themes-popup switcher-popup recorder-popup)
for d in "${POPUPS[@]}"; do
  put "$REPO/waybar/$d/styles.css" "$W/$d/styles.css"
done
say "bar, popups, media visualizer"

# ---------------------------------------------------------------- root pieces
stale=0
"$REPO/rust/dmon-root/build.sh" >/dev/null || stale=1
for pair in hotspot/graphite-hotspot-helper:graphite-hotspot-helper hotspot/graphite-hotspot-helper:graphite-hotspot-ap rust/dmon-root/target/release/graphite-powerd:graphite-powerd; do
  cmp -s "$REPO/${pair%:*}" "/usr/local/bin/${pair#*:}" || stale=1
done
cmp -s "$REPO/hotspot/90-graphite-hotspot.conf" /etc/NetworkManager/conf.d/90-graphite-hotspot.conf || stale=1
for helper in dmon-shield dmon-focus-sites; do cmp -s "$REPO/shield/$helper" "/usr/local/libexec/$helper" || stale=1; done
cmp -s "$REPO/rust/dmon-root/target/release/dmon-restore" /usr/local/libexec/dmon-restore || stale=1
cmp -s "$REPO/restore/05-dmon-restore.hook" /etc/pacman.d/hooks/05-dmon-restore.hook || stale=1
if ((stale)); then
  note "root pieces (hotspot, firewall and focus helpers, restore points, power daemon) missing or outdated - install with:"
  note "  sudo $REPO/install-root.sh"
fi

# ---------------------------------------------------------------- lock / wofi
# mako, swaylock, btop and terminal colours are rendered from the active
# theme by `dmon` further down (branding/templates/).
head_ "Dmon Lock, Dmon Launch (wofi)"
put "$REPO/lock/hyprlock.conf"   "$CFG/sway/graphite/hyprlock.conf"
put "$REPO/lock/lockinfo.sh"     "$CFG/sway/graphite/lockinfo.sh" 755
# Quickshell lock shares the greeter's native animation.
for f in shell.qml Controller.qml Greeter.qml Petals.qml preview.qml Orbitron.ttf Orbitron-OFL.txt; do
  put "$REPO/lock/quickshell/$f" "$CFG/quickshell/dmon-lock/$f"
done
[[ -f /usr/share/sddm/themes/dmon-lofi/wallpaper.png ]] &&
  put /usr/share/sddm/themes/dmon-lofi/wallpaper.png "$CFG/quickshell/dmon-lock/wallpaper.png"
# The lock mirrors the SDDM dmon-lofi greeter: same Orbitron face and wallpaper.
put "$REPO/session/sddm/dmon-lofi/Orbitron.ttf" "${XDG_DATA_HOME:-$HOME/.local/share}/fonts/Orbitron.ttf"
command -v fc-cache >/dev/null && fc-cache -f "${XDG_DATA_HOME:-$HOME/.local/share}/fonts" >/dev/null 2>&1 || :
if [[ -f /usr/share/sddm/themes/dmon-lofi/wallpaper.png ]]; then
  lock_wallpaper=$(mktemp)
  if "$BUILD/dmon-build-build/release/dmon-build" lock-wallpaper /usr/share/sddm/themes/dmon-lofi/wallpaper.png "$lock_wallpaper"; then
    put "$lock_wallpaper" "$CFG/sway/graphite/lock-lofi.png"
  else
    put /usr/share/sddm/themes/dmon-lofi/wallpaper.png "$CFG/sway/graphite/lock-lofi.png"
  fi
  rm -f "$lock_wallpaper"
fi
put "$REPO/wofi/config"          "$CFG/wofi/config"
put "$REPO/wofi/style.css"       "$CFG/wofi/style.css"
put "$REPO/portal/wlr-sway.conf" "$CFG/xdg-desktop-portal-wlr/sway"
put "$REPO/linux/packages/swayfx/sway-portals.conf" "$CFG/xdg-desktop-portal/sway-portals.conf"
rm -f "$CFG/xdg-desktop-portal-wlr/dmon-share-picker.py"   # now in dmon-popups
say "done"

# ---------------------------------------------------------------- kitty / btop
head_ "kitty, btop"
put "$REPO/kitty/dmon.conf" "$CFG/kitty/dmon.conf"
[[ -f $CFG/kitty/kitty.conf ]] || : > "$CFG/kitty/kitty.conf"     # fresh install
# migrate the old GRAPHITE include to Dmon's
sed -i '/^# GRAPHITE theme (swayfx repo)/d; s/^include graphite\.conf$/include dmon.conf/' "$CFG/kitty/kitty.conf"
if ! grep -q '^include dmon.conf' "$CFG/kitty/kitty.conf"; then
  printf '\n# Dmon (keep last so it overrides earlier colours)\ninclude dmon.conf\n' >> "$CFG/kitty/kitty.conf"
fi
rm -f "$CFG/kitty/graphite.conf"
mkdir -p "$CFG/btop"
[[ -f $CFG/btop/btop.conf ]] || printf 'color_theme = "dmon"\ntheme_background = true\n' > "$CFG/btop/btop.conf"
sed -i 's|^color_theme = .*|color_theme = "dmon"|; s|^theme_background = .*|theme_background = true|' "$CFG/btop/btop.conf"
say "kitty includes dmon.conf; btop color_theme = dmon"

# ---------------------------------------------------------------- file manager
# Dmon Files uses the existing folder association and Thunar's transfer dialogs.
put "$REPO/files/dmon-files" "$HOME/.local/bin/dmon-files" 755
put "$BUILD/libdmon-files.so" "$HOME/.local/lib/dmon/libdmon-files.so"
for file in main.py files_model.py style.css; do
  put "$REPO/files/$file" "$DATA/files/$file"
done
mkdir -p "${XDG_DATA_HOME:-$HOME/.local/share}/icons/DmonFiles"
cp -r "$REPO/files/icons/." "${XDG_DATA_HOME:-$HOME/.local/share}/icons/DmonFiles/"
gtk-update-icon-cache -q -f -t "${XDG_DATA_HOME:-$HOME/.local/share}/icons/DmonFiles" 2>/dev/null || true
put "$REPO/files/icons/scalable/apps/dmon-files.svg" "${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/scalable/apps/dmon-files.svg"
sh "$REPO/files/install-nautilus-icons.sh"
put "$REPO/applications/org.dmon.Files.desktop" "$DATA/applications/org.dmon.Files.desktop"
xdg-mime default org.dmon.Files.desktop inode/directory
put "$REPO/applications/thunar.desktop" "$HOME/.local/share/applications/thunar.desktop"
put "$REPO/applications/org.dmon.Gaming.desktop" "${XDG_DATA_HOME:-$HOME/.local/share}/applications/org.dmon.Gaming.desktop"
put "$REPO/applications/org.dmon.FormatWheel.desktop" "${XDG_DATA_HOME:-$HOME/.local/share}/applications/org.dmon.FormatWheel.desktop"
# Space in Files opens Dmon's quick look (D-Bus files know no $HOME)
quicklook="$(mktemp)"
sed "s|^Exec=.*|Exec=$HOME/.local/lib/dmon/dmon-popups quick-look|" "$REPO/applications/dbus/org.gnome.NautilusPreviewer.service" >"$quicklook"
put "$quicklook" "${XDG_DATA_HOME:-$HOME/.local/share}/dbus-1/services/org.gnome.NautilusPreviewer.service" 644
rm -f "$quicklook"
put "$REPO/apps/dmon-jarvis/dmon-jarvis" "$HOME/.local/bin/dmon-jarvis" 755
put "$REPO/applications/org.dmon.Jarvis.desktop" "${XDG_DATA_HOME:-$HOME/.local/share}/applications/org.dmon.Jarvis.desktop"
for file in "$REPO/apps/dmon-jarvis/orb/"*; do
  put "$file" "$DATA/jarvis/orb/${file##*/}"
done
put "$REPO/apps/dmon-jarvis/orb/dmon-jarvis.png" "${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/256x256/apps/dmon-jarvis.png"
python3 "$REPO/scripts/install-format-wheel-action.py"
update-desktop-database "$HOME/.local/share/applications" 2>/dev/null || true

# ---------------------------------------------------------------- default terminal
put "$REPO/xdg-terminals.list" "$CFG/xdg-terminals.list"   # xdg-terminal-exec -> kitty

# ---------------------------------------------------------------- foot
head_ "foot (terminal)"
put "$REPO/foot/foot.ini" "$CFG/foot/foot.ini"
say "theme colours via dmon-theme.ini, select-to-copy (new foot windows)"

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

# ---------------------------------------------------------------- PipeWire microphone profiles
# Optional WebRTC noise-suppressed source for dictation and manual selection.
put "$REPO/pipewire-clean-mic.conf" "$CFG/pipewire/pipewire.conf.d/60-graphite-clean-mic.conf"   # name kept: pipewire node ids depend on it
# Optional voice EQ runs as a separate client when enabled by the user.
put "$REPO/pipewire/voice-mic.conf" "$CFG/pipewire/dmon-voice-mic.conf"
put "$REPO/pipewire/dmon-voice-mic.service" "$CFG/systemd/user/dmon-voice-mic.service"

# ---------------------------------------------------------------- Dmon Core: CLI, data, icons
head_ "Dmon Core (dmon CLI, themes, brand assets)"
mkdir -p "$DATA"
rm -rf "${DATA:?}/branding" "${DATA:?}/assets" "${DATA:?}/boot" "${DATA:?}/core" "${DATA:?}/cli"
mkdir -p "$DATA/branding" "$DATA/assets" "$DATA/boot/plymouth" "$DATA/cli" "$DATA/lib"
cp -r "$REPO/branding/themes" "$REPO/branding/templates" "$DATA/branding/"
cp -r "$REPO/assets/brand" "$DATA/assets/"
[[ -d $REPO/assets/sounds ]] && cp -r "$REPO/assets/sounds" "$DATA/assets/"
cp -r "$REPO/cli/completions" "$DATA/cli/"
cp "$REPO/boot/"{install-boot-splash.sh,install-boot-roar.sh,dmon-boot-roar.py,dmon-boot-roar.service} "$DATA/boot/"
cp -r "$REPO/boot/plymouth/dmon" "$DATA/boot/plymouth/"
put "$BUILD/gaming-build/release/dmon-gaming-engine" "$DATA/lib/dmon-gaming-engine" 755
# the Python hub this replaces
rm -f "$DATA"/lib/dmon_gaming*.py
rm -rf "$DATA/lib/__pycache__" "$DATA"/lib/dmon_{theme,ipc}.py
put "$REPO/assets/gaming/dashboard.css" "$DATA/assets/gaming/dashboard.css"
put "$REPO/assets/gaming/expedition.jpg" "$DATA/assets/gaming/expedition.jpg"
put "$REPO/assets/gaming/gamepad-master.png" "$DATA/assets/gaming/gamepad-master.png"
put "$REPO/assets/gaming/dmon-gaming.png" "${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/256x256/apps/dmon-gaming.png"
rm -f "$DATA"/lib/dmon_{app_theme,account,google,cursor,launch,progress}.py   # now inside the dmon command
put "$BUILD/dmon-cli-build/release/dmon" "$HOME/.local/bin/dmon" 755
# Dmon New Tab for Firefox: helper + manifests (the add-on itself needs one sudo, see its output)
[[ -f "$REPO/browser/install.sh" ]] && bash "$REPO/browser/install.sh" | sed 's/^/  /' || :
put "$REPO/cli/completions/dmon.bash" "$HOME/.local/share/bash-completion/completions/dmon"
put "$REPO/cli/completions/_dmon" "$HOME/.local/share/zsh/site-functions/_dmon"
[[ -d $CFG/fish ]] && put "$REPO/cli/completions/dmon.fish" "$CFG/fish/completions/dmon.fish"
ICONS="$HOME/.local/share/icons/hicolor"
for s in 16 24 32 48 64 128 256 512; do
  put "$REPO/assets/brand/png/app-icon/dmon-$s.png" "$ICONS/${s}x${s}/apps/dmon.png"
done
put "$REPO/assets/brand/svg/dmon-app-icon.svg" "$ICONS/scalable/apps/dmon.svg"
put "$REPO/assets/brand/svg/dmon-symbolic.svg" "$ICONS/symbolic/apps/dmon-symbolic.svg"
gtk-update-icon-cache -q -f -t "$ICONS" 2>/dev/null || true
say "dmon -> ~/.local/bin, data -> $DATA, icons -> hicolor"
case ":$PATH:" in *":$HOME/.local/bin:"*) ;; *) note "add ~/.local/bin to PATH to use the dmon command" ;; esac
grep -qs 'site-functions' "$HOME/.zshrc" || note "zsh completion: add  fpath=(~/.local/share/zsh/site-functions \$fpath)  before compinit"

# ---------------------------------------------------------------- Dmon wallpapers
WP="$HOME/Pictures/wallpapers/Dmon"
if [[ ! -d $WP ]] && command -v rsvg-convert >/dev/null; then
  "$BUILD/dmon-build-build/release/dmon-build" wallpapers "$WP" | sed 's/^/  /'
  note "pick one with Super+W or: dmon wallpaper set <name>  (your current wallpaper is unchanged)"
fi

# ---------------------------------------------------------------- paths
# The repo files name the author's home; point them at this user's.
if [[ $HOME != /home/ravi ]]; then
  grep -rlI /home/ravi "$CFG/sway" "$CFG/wofi" 2>/dev/null \
    | xargs -r sed -i "s|/home/ravi|$HOME|g"
  say "paths rewritten for $HOME"
fi

# ---------------------------------------------------------------- wallpaper
head_ "wallpaper"
G="$CFG/sway/graphite"; mkdir -p "$G"
if command -v magick >/dev/null && [[ -f $WALLPAPER_SRC ]]; then
  # dimmed ~35% so lamps never glare, slight vignette (Dmon Mono look)
  magick "$WALLPAPER_SRC" -colorspace Gray -resize '2560x1600^' -gravity center -extent 2560x1600 \
         -level 0%,140% -modulate 65 \
         \( +clone -fill black -colorize 100 -fill white -draw 'ellipse 1280,800 1500,1000 0,360' -blur 0x220 \) \
         -compose multiply -composite "$G/wallpaper.png"
  # keep the lock screen made from a wallpaper picked with Super+W
  [[ -f $G/wallpaper.json ]] || magick "$G/wallpaper.png" -blur 0x28 -modulate 55 "$G/lockscreen.png"
  say "$G/wallpaper.png, lockscreen.png"
elif command -v magick >/dev/null; then
  magick -size 2560x1600 radial-gradient:'#151b22-#090b0e' "$G/wallpaper.png"
  cp "$G/wallpaper.png" "$G/lockscreen.png"
  note "source image not found - generated a plain Dmon Void gradient"
else
  note "imagemagick missing - sway falls back to a flat background"
fi

# ---------------------------------------------------------------- nvidia (if opted in)
# Redeploying the bar config would drop the injected custom/gpu module, so
# re-apply the NVIDIA layer whenever it was installed before.
if [[ -f $CFG/sway/nvidia.conf && -x $REPO/nvidia/install-nvidia.sh ]]; then
  head_ "nvidia layer (previously installed)"
  GRAPHITE_NO_RELOAD=1 "$REPO/nvidia/install-nvidia.sh" | grep -E '^  (installed|waybar)' || true
fi

# ---------------------------------------------------------------- theme
# Render the active Dmon theme into every component (sway colours, GTK
# tokens + dmon-colors.css links, mako, kitty, foot, btop, hyprlock, swaylock).
head_ "Dmon theme"
"$HOME/.local/bin/dmon" init | sed -n 's/^  //p' | sed 's/^/  /'

# ---------------------------------------------------------------- warm popups
# Stop what an earlier version left running: the sway reload below and the
# lines here start the new programs. Only this user's Dmon processes match.
old_sway='autotiling|device-monitor|exam-focus-log|file-progress|keybindings-list|launch-toast|open-watch|power-mode|power-osd|screenshot-toast|sni-watcher|volume-osd-gtk|wifi-smart-switch|workspace-renumber'
old_bar='gpu-status|hub-button|media_island|media-visualizer|openwhispr-ctl|window-title|animations|bar_anchor|popup_motion|popup_warm|[a-z]*_popup'
for p in $(pgrep -u "$(id -u)" -f -- "(/\.config/sway/([^ ]*/)?($old_sway|$old_bar)\.py( |\$)|/dmon-popups (serve|volume-osd|brightness-osd|file-progress)|/dmon-daemon (power-mode|power-status|sni-watcher|wifi-smart-switch|device-monitor|open-watch|workspace-renumber|autotiling|openwhispr|audio-mixer watch)|/bin/dmon account watch)" || true); do
  case "$(cat "/proc/$p/comm" 2>/dev/null)" in python3|dmon*) kill "$p" 2>/dev/null || true ;; esac
done
# The Python programs they replace; scripts of your own stay.
find "$CFG/sway" -maxdepth 1 -type f -regextype posix-extended -regex ".*/($old_sway)\.py" -delete
find "$W/scripts" -maxdepth 1 -type f -regextype posix-extended -regex ".*/($old_bar)\.py" -delete
for d in "${POPUPS[@]}"; do rm -rf "$W/$d/"*.py "$W/$d/__pycache__"; done
rm -rf "$W/scripts/__pycache__"
rm -f "$CFG/sway/wallpaper/wallpaper.py" "$CFG/sway/"{power-mode,volume-osd-daemon,workspace-renumber-daemon}.sh
if [[ -n ${SWAYSOCK:-} ]]; then
  # not started by a reload
  (setsid "$CFG/sway/dmon-run.sh" sni-watcher >/dev/null 2>&1 &)
fi
# the AI usage monitor is optional: update it only where it is installed
if [[ -x $HOME/.local/bin/ai-usage-popup ]]; then
  if "$REPO/ai-usage/scripts/install.sh" >/dev/null; then say "AI usage monitor updated"; else note "AI usage monitor not updated"; fi
fi

# ---------------------------------------------------------------- apply
head_ "apply"
if [[ -n ${SWAYSOCK:-} ]] && swaymsg -t get_version >/dev/null 2>&1; then
  if [[ $compositor == swayfx && $running != swayfx ]]; then
    note "swayfx is installed but this session still runs the old sway binary -"
    note "NOT reloading (it would reject swayfx.conf). Log out and pick"
    note "\"Dmon Desktop (SwayFX · hybrid GPU)\" at the login screen."
    pkill -USR2 -x waybar 2>/dev/null && say "waybar reloaded (bar changes are live)"
  elif grep -q 'ERROR' <<<"$(sway --validate -c "$CFG/sway/config" 2>&1)"; then
    note "config validation reported errors - NOT reloading:"
    sway --validate -c "$CFG/sway/config" 2>&1 | grep ERROR | sed 's/^/    /'
  else
    if swaymsg reload >/dev/null; then
      say "sway reloaded"
      swaymsg exec '"${XDG_CONFIG_HOME:-$HOME/.config}/sway/polkit-agent.sh"' >/dev/null
    fi
  fi
  if command -v mako >/dev/null; then
    pkill -x swaync 2>/dev/null || true
    notify_daemon=mako
    if [[ -x $HOME/.local/libexec/dmon/mako ]]; then
      notify_daemon=$HOME/.local/libexec/dmon/mako
    fi
    pgrep -x mako >/dev/null && makoctl reload || (setsid "$notify_daemon" >/dev/null 2>&1 &)
    say "mako active"
  fi
else
  note "not inside sway - log into the sway session to see it"
fi
printf '\n%sDmon installed.%s  backup: %s\n' "$c_hi" "$c_off" "$BACKUP"
note "next: dmon doctor  ·  dmon theme list  ·  optional boot splash: dmon boot install"
