#!/bin/sh
# GRAPHITE lock: hyprlock (clock, date, battery, network, circular password
# ring - ~/.config/sway/graphite/hyprlock.conf). If hyprlock is missing or
# crashes, swaylock (same grey ring) takes over so the session is never left
# without a working locker. Returns once the lock is up, so swayidle -w
# (before-sleep) and lid-close.sh don't block until unlock.
pgrep -x hyprlock >/dev/null || pgrep -x swaylock >/dev/null && exit 0
(
  if command -v hyprlock >/dev/null; then
    hyprlock -c "$HOME/.config/sway/graphite/hyprlock.conf" && exit 0
  fi
  exec swaylock -C "$HOME/.config/swaylock/config"
) >/dev/null 2>&1 &
sleep 0.6
