#!/bin/bash
# Persist manual notification mute and Do Not Disturb states across reboots.
#   notify-state.sh restore | toggle-dnd
# Only manual toggles update these files; temporary modes from exam-mode.sh
# or meeting DND call `makoctl` directly and do not overwrite saved prefs.
ST="${XDG_STATE_HOME:-$HOME/.local/state}/dmon"
MUTED_FLAG="$ST/notifications-muted"
DND_FLAG="$ST/do-not-disturb"
MUTED_MODE="dmon-notifications-muted"
DND_MODE="do-not-disturb"

command -v makoctl >/dev/null || exit 0
mkdir -p "$ST"

case "${1:-}" in
restore)
  # mako may still be starting up right after login.
  for _ in $(seq 1 30); do
    makoctl mode >/dev/null 2>&1 && break
    sleep 0.1
  done
  makoctl mode >/dev/null 2>&1 || exit 0
  [ -e "$MUTED_FLAG" ] && makoctl mode -a "$MUTED_MODE" >/dev/null 2>&1 || true
  [ -e "$DND_FLAG" ] && makoctl mode -a "$DND_MODE" >/dev/null 2>&1 || true
  ;;
toggle-dnd)
  makoctl mode -t "$DND_MODE" >/dev/null 2>&1 || exit 1
  if makoctl mode 2>/dev/null | grep -qx "$DND_MODE"; then
    : > "$DND_FLAG"
  else
    rm -f "$DND_FLAG"
  fi
  ;;
*)
  echo "usage: notify-state.sh restore|toggle-dnd" >&2
  exit 2
  ;;
esac
