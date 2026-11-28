#!/bin/sh
# GRAPHITE idle / power plan (no suspend - see lid-close.sh):
#   4:30  dim the panel to 25%           (any input restores it)
#   5:00  lock (hyprlock)
#   5:30  panel off while still idle
#   any time locked: panel off after 30 s without input
L=/home/ravi/.config/sway/lock.sh
exec swayidle -w \
  timeout 270 'brightnessctl -s set 25% >/dev/null' resume 'brightnessctl -r >/dev/null' \
  timeout 300 "$L" \
  timeout 330 'swaymsg "output * power off"' resume "/home/ravi/.config/sway/resume-fix.sh" \
  timeout 30 'pgrep -x hyprlock >/dev/null || pgrep -x swaylock >/dev/null && swaymsg "output * power off"' \
     resume 'swaymsg "output * power on"' \
  before-sleep "/home/ravi/.config/sway/before-sleep.sh" \
  lock "$L"
