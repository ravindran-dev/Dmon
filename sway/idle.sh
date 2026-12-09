#!/bin/sh
# GRAPHITE idle / power plan (when autolock is enabled):
#   4:30  dim the panel to 25%           (any input restores it immediately)
#   5:00  lock screen and turn panel off (any input wakes panel)
#   any time locked: panel off after 30 s without input
# When autolock is disabled, idle dimming and idle power-off are skipped so
# the display stays awake.
S="${XDG_CONFIG_HOME:-$HOME/.config}/sway"
L="$S/lock.sh"
B="$S/brightness.sh"

if "$S/autolock-enabled.sh"; then
  exec swayidle -w \
    timeout 270 "$B dim" resume "$B undim" \
    timeout 300 "$L && swaymsg \"output * power off\"" resume 'swaymsg "output * power on"' \
    timeout 30 '(pgrep -x hyprlock >/dev/null || pgrep -x swaylock >/dev/null || pgrep -f 'quickshell -c dmon-lock' >/dev/null) && swaymsg "output * power off"' \
       resume 'swaymsg "output * power on"' \
    before-sleep "$S/before-sleep.sh" \
    lock "$L"
else
  exec swayidle -w \
    timeout 30 '(pgrep -x hyprlock >/dev/null || pgrep -x swaylock >/dev/null || pgrep -f 'quickshell -c dmon-lock' >/dev/null) && swaymsg "output * power off"' \
       resume 'swaymsg "output * power on"' \
    before-sleep "$S/before-sleep.sh" \
    lock "$L"
fi
