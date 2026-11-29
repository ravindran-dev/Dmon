#!/bin/sh
# Runs before system sleep: save brightness, flush external SSD buffers, and lock.
brightnessctl get > /tmp/.brightness-before-sleep 2>/dev/null || true
sync
exec "$HOME/.config/sway/lock.sh"
