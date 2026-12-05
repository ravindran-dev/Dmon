#!/bin/sh
# Confirm the lock before bringing the display back after a lid close.
S="${XDG_CONFIG_HOME:-$HOME/.config}/sway"
R="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
if [ -f "$R/graphite-lid-close-ts" ]; then
  "$S/lock.sh" || exit 1
  rm -f "$R/graphite-lid-close-ts"
fi
exec "$S/resume-fix.sh"
