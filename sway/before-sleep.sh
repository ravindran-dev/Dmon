#!/bin/sh
# Runs before system sleep: save brightness and flush external SSD buffers.
# Does NOT lock here — lock screen only appears via Super+L or long lid-close.
brightnessctl get > /tmp/.brightness-before-sleep 2>/dev/null || true
sync
