#!/bin/sh
# Start the warm bar popups: one Rust host for the ported ones, when it is
# installed, and a Python server for each of the others. popup.sh talks to both
# the same way.
W="${XDG_CONFIG_HOME:-$HOME/.config}/sway/waybar"
bin='' ported='' rust=''
for b in "${DMON_POPUPS:-}" "$HOME/.local/lib/dmon/dmon-popups" /usr/lib/dmon/dmon-popups; do
  if [ -n "$b" ] && [ -x "$b" ] && ported="$("$b" list)"; then bin=$b; break; fi
done
for p in wifi bluetooth volume calendar hotspot wallpaper notifications media power netspeed hub launcher gpu clipboard; do
  [ "$p" = gpu ] && ! grep -qs '^0x10de$' /sys/bus/pci/devices/*/vendor && continue
  case " $ported " in
    *" $p "*) rust="$rust ${p}_popup" ;;
    *) python3 "$W/$p-popup/${p}_popup.py" --serve & ;;
  esac
done
# shellcheck disable=SC2086  # one argument per popup name
[ -n "$rust" ] && "$bin" serve $rust &
exit 0
