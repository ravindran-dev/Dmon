#!/bin/sh
# Small, cheap readers for the GRAPHITE lock screen (hyprlock cmd labels).
# Each runs a few times a minute at most; only /sys and /proc are read.
case "$1" in
battery)
  b=$(ls -d /sys/class/power_supply/BAT* 2>/dev/null | head -n1)
  [ -n "$b" ] || exit 0
  cap=$(cat "$b/capacity"); st=$(cat "$b/status")
  if [ "$st" = Charging ] || [ "$st" = Full ] || [ "$(cat /sys/class/power_supply/ADP*/online 2>/dev/null | head -n1)" = 1 ]; then
    icon="󰂄"; note="plugged in"
  else
    i=$(( cap / 10 )); set -- 󰂎 󰁺 󰁻 󰁼 󰁽 󰁾 󰁿 󰂀 󰂁 󰂂 󰁹; shift "$i"; icon=$1; note="on battery"
  fi
  echo "$icon  $cap%  ·  $note" ;;
uptime)
  s=$(cut -d. -f1 /proc/uptime); h=$(( s / 3600 )); m=$(( s % 3600 / 60 ))
  echo "󰔟  up ${h}h ${m}m" ;;
network)
  ssid=$(iwgetid -r 2>/dev/null || nmcli -t -f active,ssid dev wifi 2>/dev/null | sed -n 's/^yes://p' | head -n1)
  [ -n "$ssid" ] && echo "󰖩  $ssid" || echo "󰖪  offline" ;;
status)
  printf '%s    %s\n' "$("$0" battery)" "$("$0" network)" |
    sed 's/&/\&amp;/g; s/</\&lt;/g; s/>/\&gt;/g' ;;
greeting)
  h=$(date +%H)
  if [ "$h" -lt 12 ]; then g="Good morning"; elif [ "$h" -lt 17 ]; then g="Good afternoon"; else g="Good evening"; fi
  echo "$g, $(id -un)" ;;
esac
