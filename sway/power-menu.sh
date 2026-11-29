#!/usr/bin/env bash
# GRAPHITE session / power menu for $mod+Shift+e and $mod+Shift+Escape.
set -euo pipefail

popup_match="wofi --conf.*power-config"
if pgrep -u "$USER" -f "$popup_match" >/dev/null; then
  pkill -u "$USER" -f "$popup_match"
  exit 0
fi

choice="$(printf '%s\n' \
  '󰌾  Lock' \
  '󰍃  Logout' \
  '󰤄  Suspend' \
  '󰜉  Reboot' \
  '󰐥  Shutdown' \
  | wofi --conf "$HOME/.config/wofi/power-config" --style "$HOME/.config/wofi/style.css" || true)"

case "$choice" in
  *Lock*)     exec /home/ravi/.config/sway/lock.sh ;;
  *Logout*)   exec swaymsg exit ;;
  *Suspend*)  sync && exec systemctl suspend ;;
  *Reboot*)   exec systemctl reboot ;;
  *Shutdown*) exec systemctl poweroff ;;
esac
