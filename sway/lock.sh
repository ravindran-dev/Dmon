#!/bin/sh
# GRAPHITE lock: hyprlock (clock, date, battery, network, circular password
# ring - ~/.config/sway/graphite/hyprlock.conf). If hyprlock is missing or
# crashes, swaylock (same grey ring) takes over so the session is never left
# without a working locker. Returns once the lock is up, so swayidle -w
# (before-sleep) and lid-close.sh don't block until unlock.
pgrep -x hyprlock >/dev/null || pgrep -x swaylock >/dev/null && exit 0
exec 9>"${XDG_RUNTIME_DIR:-/tmp}/graphite-lock.lock"
# another call is starting the locker: give it the same time to come up
flock -n 9 || { sleep 0.6; exit 0; }
(
  if command -v hyprlock >/dev/null; then
    # 9>&- : only this wrapper holds the lock, never a child that might linger
    hyprlock -c "$HOME/.config/sway/graphite/hyprlock.conf" 9>&- && exit 0
  fi
  swaylock -C "$HOME/.config/swaylock/config" 9>&-
) >/dev/null 2>&1 &
sleep 0.6
