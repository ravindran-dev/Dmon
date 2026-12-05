#!/bin/sh
# Capture a screenshot with grim (+ slurp for area) and show the Dmon Capture
# interactive toast with clickable Copy and Delete buttons.
set -u

mode="${1:-full}"
dir="$HOME/Pictures"
mkdir -p "$dir"
ts="$(date +%F-%H-%M-%S)"

case "$mode" in
  full)
    file="$dir/screenshot-$ts.png"
    grim "$file" || exit 1
    ;;
  area)
    geom="$(slurp 2>/dev/null)" || exit 0
    file="$dir/area-$ts.png"
    grim -g "$geom" "$file" || exit 1
    ;;
  area-copy)
    geom="$(slurp 2>/dev/null)" || exit 0
    file="$dir/area-$ts.png"
    grim -g "$geom" "$file" || exit 1
    wl-copy < "$file"
    ;;
  clip)
    geom="$(slurp 2>/dev/null)" || exit 0
    grim -g "$geom" - | wl-copy || exit 1
    notify-send -a "Screenshot" -t 2500 "Screenshot copied" "Copied selection to clipboard"
    exit 0
    ;;
  *)
    exit 1
    ;;
esac

python3 "$(dirname "$0")/screenshot-toast.py" "$file" >/dev/null 2>&1 &
