#!/bin/sh
# GRAPHITE lock: hyprlock (clock, date, battery, network, circular password
# ring - ~/.config/sway/graphite/hyprlock.conf). If hyprlock is missing or
# crashes, swaylock (same grey ring) takes over so the session is never left
# without a working locker. Returns once the screen is confirmed locked, so
# swayidle -w (before-sleep) and lid-close.sh don't block until unlock and
# don't let the machine sleep unlocked.
R="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
log="$R/graphite-lock.log"
exec 9>"$R/graphite-lock.lock"
# a second caller waits here until the first one has the screen locked
flock -w 5 9 || exit 1
pgrep -x hyprlock >/dev/null || pgrep -x swaylock >/dev/null && exit 0
(umask 077; : > "$log")
(
  # 9>&- : only this script holds the lock, never the long-running locker
  if command -v hyprlock >/dev/null; then
    hyprlock -c "$HOME/.config/sway/graphite/hyprlock.conf" >"$log" 2>&1 9>&- && exit 0
  fi
  # -f returns once locked
  swaylock -f -C "$HOME/.config/swaylock/config" 9>&- && echo onLockLocked >>"$log"
) >/dev/null 2>&1 9>&- &
# hyprlock prints onLockLocked when the compositor confirms the lock
n=0
while [ "$n" -lt 80 ]; do
  grep -q onLockLocked "$log" 2>/dev/null && exit 0
  sleep 0.05
  n=$((n + 1))
done
echo "lock.sh: no lock confirmation within 4 s" >&2
exit 1
