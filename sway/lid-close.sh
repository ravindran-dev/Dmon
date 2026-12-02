#!/bin/sh
# Lid-close handler: record timestamp, flush external USB SSD buffers cleanly,
# save brightness, lock the session, and turn off the panel while systemd-logind enters sleep.
date +%s > /tmp/.lid-close-ts
brightnessctl get > /tmp/.brightness-before-sleep 2>/dev/null || true
sync
/home/ravi/.config/sway/lock.sh
swaymsg 'output * power off'
