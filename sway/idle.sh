#!/bin/sh
# GRAPHITE idle / power plan:
#   4:30  dim the panel to 25%           (any input restores it immediately)
#   5:00  lock screen and turn panel off (any input wakes to lockscreen)
#   any time locked: panel off after 30 s without input
L=/home/ravi/.config/sway/lock.sh
B=/home/ravi/.config/sway/brightness.sh
exec swayidle -w \
  timeout 270 "$B dim" resume "$B undim" \
  timeout 300 '/home/ravi/.config/sway/lock.sh && swaymsg "output * power off"' resume 'swaymsg "output * power on"' \
  timeout 30 '(pgrep -x hyprlock >/dev/null || pgrep -x swaylock >/dev/null) && swaymsg "output * power off"' \
     resume 'swaymsg "output * power on"' \
  before-sleep "/home/ravi/.config/sway/before-sleep.sh" \
  lock "$L"
