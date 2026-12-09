#!/bin/sh
# launch.sh NAME ICON MATCH cmd args...  - show the Dmon Launch toast, then run the app.
name=$1 icon=$2 match=$3
shift 3
toast="${XDG_CONFIG_HOME:-$HOME/.config}/sway/launch-toast.py"
[ -f "$toast" ] && setsid -f python3 "$toast" "$name" --icon "$icon" --match "$match" >/dev/null 2>&1
exec "$@"
