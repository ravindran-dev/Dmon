#!/bin/sh
# launch.sh NAME ICON MATCH cmd args...  - show the Dmon Launch toast, then run the app.
name=$1 icon=$2 match=$3
shift 3
toast="${XDG_CONFIG_HOME:-$HOME/.config}/sway/launch-toast.py"
before_ids=""
if command -v swaymsg >/dev/null 2>&1 && command -v jq >/dev/null 2>&1; then
  before_ids="$(swaymsg -t get_tree 2>/dev/null | jq -r '[.. | objects | select(.type=="con" or .type=="floating_con") | .id] | join(",")' 2>/dev/null || true)"
fi
[ -f "$toast" ] && setsid -f python3 "$toast" "$name" --icon "$icon" --match "$match" --before-ids "$before_ids" >/dev/null 2>&1
exec "$@"
