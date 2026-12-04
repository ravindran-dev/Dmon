#!/usr/bin/env bash
################################################################################
# GRAPHITE autosetup - a fresh Arch + sway install -> this swayfx desktop.
#
#   ./setup.sh               full setup (asks for your sudo password once)
#   ./setup.sh --nvidia      also add the NVIDIA hybrid-GPU layer + login entry
#   ./setup.sh --dry-run     print every step without changing anything
#   ./setup.sh --no-dotfiles skip cloning ~/dotfiles (hotspot rofi, OpenWhispr)
#
# Steps
#   1. packages (official repos)       6. desktop config  (install-graphite.sh)
#   2. swayfx from the AUR             7. AI usage monitor (user service)
#   3. system + user services          8. root: hotspot helpers, power daemon
#   4. ~/dotfiles companion repo       9. default apps, GPU env, optional NVIDIA
#   5. wallpaper folder
#
# Safe to re-run: packages use --needed, configs are backed up to
# ~/.config/graphite-backup-<time>/ before being replaced, and the Hyprland
# setup (~/.config/hypr, ~/.config/waybar) is never touched.
################################################################################
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
DOTFILES="${DOTFILES:-$HOME/dotfiles}"
DOTFILES_URL="${DOTFILES_URL:-https://github.com/ravindran-dev/dotfiles.git}"
NVIDIA=0 DRY=0 WANT_DOTFILES=1
for a in "$@"; do
  case $a in
    --nvidia) NVIDIA=1 ;;
    --dry-run) DRY=1 ;;
    --no-dotfiles) WANT_DOTFILES=0 ;;
    -h|--help) sed -n '2,20p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "unknown option: $a (see --help)"; exit 2 ;;
  esac
done

c_hi=$'\e[1;38;5;255m'; c_ok=$'\e[38;5;250m'; c_dim=$'\e[38;5;242m'; c_warn=$'\e[38;5;223m'; c_off=$'\e[0m'
step=0
head_() { step=$((step + 1)); printf '\n%s[%d/9] %s%s\n' "$c_hi" "$step" "$*" "$c_off"; }
say()   { printf '%s  %s%s\n' "$c_ok" "$*" "$c_off"; }
note()  { printf '%s  %s%s\n' "$c_dim" "$*" "$c_off"; }
warn()  { printf '%s  ! %s%s\n' "$c_warn" "$*" "$c_off"; }
run()   { if ((DRY)); then printf '%s  $ %s%s\n' "$c_dim" "$*" "$c_off"; else "$@"; fi; }

# ------------------------------------------------------------------ preflight
printf '%sGRAPHITE · swayfx developer desktop - autosetup%s\n' "$c_hi" "$c_off"
[[ -f /etc/arch-release ]] || { echo "This setup is for Arch Linux (pacman)."; exit 1; }
[[ $EUID -ne 0 ]] || { echo "Run as your normal user, not root - it asks for sudo when needed."; exit 1; }
if ((!DRY)); then
  sudo -v || { echo "sudo is required for packages and services."; exit 1; }
  # keep the sudo timestamp alive while the long steps run
  while true; do sudo -n true; sleep 50; kill -0 "$$" 2>/dev/null || exit; done 2>/dev/null &
  KEEPALIVE=$!; trap 'kill $KEEPALIVE 2>/dev/null || true' EXIT
fi

# ------------------------------------------------------------------ 1. packages
head_ "packages (official repositories)"
PKGS=(
  # compositor stack (swayfx itself comes from the AUR in step 2)
  scenefx swayidle swaybg swaylock hyprlock awww xorg-xwayland
  xdg-desktop-portal-wlr xdg-desktop-portal-gtk polkit polkit-kde-agent
  # power profiles (battery saving)
  power-profiles-daemon upower
  # bar, notifications, launchers, terminals
  waybar mako wofi rofi kitty foot xdg-terminal-exec btop
  # popups / helper scripts (Python GTK3 + layer-shell)
  python python-gobject gtk3 gtk-layer-shell libnm libnotify jq
  # network, hotspot, bluetooth
  networkmanager dnsmasq hostapd iw nftables bluez bluez-utils
  # audio (PipeWire) and media
  pipewire pipewire-pulse wireplumber pavucontrol playerctl cava
  # screen, clipboard, screenshots, wallpaper tools
  brightnessctl wl-clipboard cliphist grim slurp imagemagick
  # files and viewers
  thunar thunar-volman tumbler gvfs imv evince
  # fonts and build tools for the AUR step
  ttf-jetbrains-mono-nerd git base-devel
)
# pipewire-pulse replaces pulseaudio; pacman asks before swapping them.
run sudo pacman -Syu --needed "${PKGS[@]}"

# ------------------------------------------------------------------ 2. swayfx
head_ "swayfx (AUR - replaces sway, adds blur / rounded corners / shadows)"
if sway --version 2>/dev/null | grep -qi swayfx; then
  say "already installed: $(sway --version)"
elif command -v paru >/dev/null; then
  run paru -S --needed swayfx
elif command -v yay >/dev/null; then
  run yay -S --needed swayfx
else
  # no AUR helper: build it with makepkg (same PKGBUILD the helpers use)
  B="$HOME/.cache/swayfx-build"
  run rm -rf "$B"; run mkdir -p "$B"
  run git clone --depth 1 https://aur.archlinux.org/swayfx.git "$B/swayfx"
  if ((DRY)); then note "$ (cd $B/swayfx && makepkg -si)"; else (cd "$B/swayfx" && makepkg -si); fi
fi

# ------------------------------------------------------------------ 3. services
head_ "services"
run sudo systemctl enable --now NetworkManager.service
run sudo systemctl enable --now bluetooth.service
run sudo systemctl enable --now power-profiles-daemon.service
run systemctl --user enable --now pipewire.socket pipewire-pulse.socket wireplumber.service
say "NetworkManager, bluetooth, PipeWire"

# ------------------------------------------------------------------ 4. dotfiles
head_ "companion repo ~/dotfiles (hotspot rofi menu, OpenWhispr env)"
if ((!WANT_DOTFILES)); then
  note "skipped (--no-dotfiles) - those two pieces are left out"
elif [[ -d $DOTFILES/.git ]]; then
  run git -C "$DOTFILES" pull --ff-only || warn "could not update $DOTFILES (local changes?) - using it as is"
else
  run git clone "$DOTFILES_URL" "$DOTFILES" || warn "clone failed - hotspot rofi menu / OpenWhispr env are skipped"
fi

# ------------------------------------------------------------------ 5. wallpapers
head_ "wallpapers"
run mkdir -p "$HOME/Pictures/wallpapers"
if compgen -G "$HOME/Pictures/wallpapers/*.[jJpP][pPnN]*" >/dev/null; then
  say "found $(ls "$HOME/Pictures/wallpapers" | wc -l) in ~/Pictures/wallpapers (Super+W to pick)"
else
  note "~/Pictures/wallpapers is empty - a plain graphite gradient is used until you add images"
fi

# ------------------------------------------------------------------ 6. desktop
head_ "desktop config (sway, bar, popups, lock screen, notifications, themes)"
run bash "$REPO/install-graphite.sh"

# ------------------------------------------------------------------ 7. ai usage
head_ "AI usage monitor (Claude Code + Codex limits in the bar)"
run bash "$REPO/ai-usage/scripts/install.sh"

# ------------------------------------------------------------------ 8. hotspot helper
head_ "root pieces (hotspot helpers, power daemon)"
run sudo bash "$REPO/install-root.sh"

# ------------------------------------------------------------------ 9. apps, GPU
head_ "default apps, GPU environment"
A="$HOME/.local/share/applications"
[[ -f $HOME/.config/mimeapps.list ]] && run cp -a "$HOME/.config/mimeapps.list" "$HOME/.config/mimeapps.list.bak-$(date +%Y%m%d-%H%M%S)"
run install -Dm644 "$REPO/applications/mimeapps.list" "$HOME/.config/mimeapps.list"
run install -Dm644 "$REPO/applications/imv-image-viewer.desktop" "$A/imv-image-viewer.desktop"
run update-desktop-database "$A" || true
if lspci 2>/dev/null | grep -qi nvidia; then
  # plain `sway` refuses to start on the proprietary driver without this
  case ${SHELL##*/} in zsh) f="$HOME/.zprofile" ;; *) f="$HOME/.bash_profile" ;; esac
  grep -q SWAY_UNSUPPORTED_GPU "$f" 2>/dev/null || run sh -c "echo 'export SWAY_UNSUPPORTED_GPU=true' >> '$f'"
  say "NVIDIA GPU found - SWAY_UNSUPPORTED_GPU=true set in your login profile"
  if ((NVIDIA)); then
    run env GRAPHITE_SUDO_OK=1 bash "$REPO/nvidia/install-nvidia.sh"
  else
    note "for hybrid-GPU support (dGPU sleeps, nvidia-offload, GPU bar module): ./setup.sh --nvidia"
  fi
fi

printf '\n%sDone.%s Log out and choose %s at the login screen%s.\n' "$c_hi" "$c_off" \
  "$( ((NVIDIA)) && echo '"SwayFX (Graphite · hybrid GPU)"' || echo '"Sway"')" \
  "$( ((NVIDIA)) && echo '' || echo ' (it now runs swayfx)')"
note "Keys: Super+Enter kitty · Super+E files · Super+W wallpapers · Super+Esc lock · Super+H all shortcuts"
note "Not packaged here: the OpenWhispr app itself (install it to /opt/openwhispr for the dictation button)."
