#!/usr/bin/env bash
# AI Usage Monitor - user-level install (no root needed).
#   scripts/install.sh            install / update + start the service
# Installs to ~/.local/share/ai-usage, launchers to ~/.local/bin, a user
# systemd unit (starts at login), and prints the Waybar / compositor snippets.
set -euo pipefail
SRC="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DEST="${AI_USAGE_HOME:-$HOME/.local/share/ai-usage}"
BIN="$HOME/.local/bin"
UNIT_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"

need() { command -v "$1" >/dev/null || { echo "missing dependency: $1 ($2)"; MISSING=1; }; }
MISSING=0
need python3 "python"
need notify-send "libnotify"
need waybar "waybar"
python3 -c 'import gi; gi.require_version("Gtk","3.0"); gi.require_version("GtkLayerShell","0.1")' 2>/dev/null \
  || { echo "missing: python-gobject + gtk-layer-shell (sudo pacman -S --needed python-gobject gtk-layer-shell)"; MISSING=1; }
[[ $MISSING == 0 ]] || exit 1

echo "==> installing to $DEST"
mkdir -p "$DEST" "$BIN" "$UNIT_DIR"
for d in collectors config daemon icons notifications popup waybar-module waybar scripts; do
  rm -rf "${DEST:?}/$d"; cp -r "$SRC/$d" "$DEST/$d"
done
cp "$SRC/common.py" "$SRC/waybar_text.py" "$SRC/README.md" "$DEST/"
find "$DEST" -name __pycache__ -prune -exec rm -rf {} +
chmod 755 "$DEST/daemon/daemon.py" "$DEST/waybar-module/module.py" "$DEST/popup/ai_usage_popup.py"
install -m755 "$SRC/scripts/ai-usage-popup" "$BIN/ai-usage-popup"
install -m755 "$SRC/scripts/ai-usage-refresh" "$BIN/ai-usage-refresh"

echo "==> user service"
install -m644 "$SRC/systemd/ai-usage.service" "$UNIT_DIR/ai-usage.service"
systemctl --user daemon-reload
systemctl --user enable ai-usage.service >/dev/null
systemctl --user restart ai-usage.service
sleep 1
systemctl --user is-active --quiet ai-usage.service && echo "    ai-usage.service running (starts at every login)" \
  || { echo "    service failed - journalctl --user -u ai-usage"; exit 1; }

# refresh a warm popup instance so it runs the new code
for p in $(pgrep -f -- "ai_usage_popup.py --serve" || true); do
  [[ "$(cat /proc/$p/comm 2>/dev/null)" == python3 ]] && kill "$p" 2>/dev/null || true
done
if [[ -n ${WAYLAND_DISPLAY:-} ]]; then (setsid "$BIN/ai-usage-popup" --serve >/dev/null 2>&1 &); fi

cat <<MSG

==> Waybar: add the module to your config and "custom/ai-usage" to a modules list:
$(sed 's/^/    /' "$SRC/waybar/module.jsonc")

==> Waybar CSS (append to style.css):
$(sed "s/^/    /; s|/home/ravi/.local/share/ai-usage|$DEST|g" "$SRC/waybar/style.css")

==> Compositor autostart for an instant popup (optional; it also works cold):
    sway:     exec_always ~/.local/bin/ai-usage-popup --serve
    Hyprland: see $DEST/waybar/hyprland.conf

Reload waybar afterwards (pkill -SIGUSR2 waybar).
MSG
