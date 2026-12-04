#!/bin/sh
# Runs before system sleep: save brightness, flush external SSD buffers, and lock.
/home/ravi/.config/sway/brightness.sh save 2>/dev/null || true
sync
exec "$HOME/.config/sway/lock.sh"
