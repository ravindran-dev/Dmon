#!/bin/sh
# brightness.sh dim|undim|save|restore
#   dim/undim     idle dimming (never raises an already darker panel)
#   save/restore  around sleep and lid close
R="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
DIM="$R/graphite-brightness-before-dim"
SLEEP="$R/graphite-brightness-before-sleep"
case "${1:-}" in
  dim)
    cur="$(brightnessctl get)" max="$(brightnessctl max)"
    if [ "$cur" -gt $((max / 4)) ]; then
      echo "$cur" > "$DIM"
      brightnessctl -q set 25%
    fi ;;
  undim)
    [ -f "$DIM" ] && brightnessctl -q set "$(cat "$DIM")"
    rm -f "$DIM" ;;
  save)
    # while dimmed, the value to come back to is the pre-dim one
    if [ -f "$DIM" ]; then cat "$DIM" > "$SLEEP"; else brightnessctl get > "$SLEEP"; fi ;;
  restore)
    [ -f "$SLEEP" ] && brightnessctl -q set "$(cat "$SLEEP")" ;;
  *) echo "usage: brightness.sh dim|undim|save|restore" >&2; exit 2 ;;
esac
