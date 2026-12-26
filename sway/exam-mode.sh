#!/bin/bash
# Dmon Exam mode: keep the browser's fullscreen exam from being interrupted.
#   exam-mode.sh on | off | status | log | reapply
# on : no window may steal focus (a focus change makes Firefox leave fullscreen
#      and the exam site sees a "tab switch"), notifications muted, auto-lock
#      off, and every focus change is logged so a culprit can be named.
# off: everything restored.
# reapply: run by sway at sign-in and after each reload, which resets the focus
#      rule. After a restart in the middle of an exam it puts auto-lock back.
#
# Focus mode uses a lighter form: `on focus` keeps auto-lock and logs nothing,
# and `off focus` leaves an exam alone that was started in the meantime.
S="${XDG_CONFIG_HOME:-$HOME/.config}/sway"
ST="${XDG_STATE_HOME:-$HOME/.local/state}/dmon"
RT="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/dmon-exam"
LOG="$ST/exam-focus.log"
PAUSED="$ST/exam-autolock-paused"   # outlives a crash or restart during an exam
DMON="$(command -v dmon || printf '%s' "$HOME/.local/bin/dmon")"
mkdir -p "$ST"
kind=exam autolock=off muted=no
# shellcheck source=/dev/null
# the Hub, the timer and the keyboard may all switch it: one at a time. What is
# started below must not keep the lock (9>&-): swayidle outlives this script
exec 9>"$RT.lock"
flock -w 10 9 || { echo "exam mode is being changed" >&2; exit 1; }
saved() { sed -n "s/^$1=//p" "$RT" | head -n 1; }   # read, never run, the file
if [ -f "$RT" ]; then kind="$(saved kind)" autolock="$(saved autolock)" muted="$(saved muted)"; fi

case "$1" in
on)
  want=exam
  [ "$2" = focus ] && want=focus
  if [ -f "$RT" ] && { [ "$kind" = exam ] || [ "$want" = focus ]; }; then
    echo "$kind mode already on"
    exit 0
  fi
  # notifications the user muted before stay muted afterwards
  [ -f "$RT" ] || { makoctl mode 2>/dev/null | grep -qx do-not-disturb && muted=yes; }
  [ "$want" = exam ] && autolock=$("$DMON" autolock status 2>/dev/null || echo off)
  printf 'kind=%s\nautolock=%s\nmuted=%s\n' "$want" "$autolock" "$muted" > "$RT"
  swaymsg 'focus_on_window_activation none' >/dev/null
  command -v makoctl >/dev/null && makoctl mode -a do-not-disturb >/dev/null 2>&1
  if [ "$want" = focus ]; then
    echo "focus mode ON: focus-steal blocked, notifications muted"
    exit 0
  fi
  [ "$autolock" = on ] && : > "$PAUSED" && "$DMON" autolock off >/dev/null 2>&1 9>&-
  setsid -f sh -c 'echo $$ > "$2"; exec "$0" exam-log "$1"' "$S/dmon-run.sh" "$LOG" "$RT.pid" >/dev/null 2>&1 9>&-
  echo "exam mode ON: focus-steal blocked, notifications muted, auto-lock off (log: $LOG)"
  ;;
off)
  [ -f "$RT" ] || { echo "exam mode is not on"; exit 0; }
  [ "$2" = focus ] && [ "$kind" != focus ] && { echo "exam mode stays on"; exit 0; }
  swaymsg 'focus_on_window_activation focus' >/dev/null
  [ "$muted" = yes ] || { command -v makoctl >/dev/null && makoctl mode -r do-not-disturb >/dev/null 2>&1; }
  [ "$autolock" = on ] && "$DMON" autolock on >/dev/null 2>&1 9>&- && rm -f "$PAUSED"
  [ -f "$RT.pid" ] && kill "$(cat "$RT.pid")" 2>/dev/null || true   # our logger only
  rm -f "$RT" "$RT.pid"
  echo "$kind mode OFF"
  ;;
reapply)
  if [ -f "$RT" ]; then
    swaymsg 'focus_on_window_activation none' >/dev/null
  elif [ -e "$PAUSED" ]; then
    # only the setting: sway starts idle.sh right after this
    "$DMON" config set lock.autolock true >/dev/null 2>&1 9>&- && rm -f "$PAUSED"
  fi
  ;;
status) if [ -f "$RT" ] && [ "$kind" = exam ]; then echo on; else echo off; fi ;;
log) tail -n "${2:-40}" "$LOG" ;;
*) echo "usage: exam-mode.sh on|off|status|log|reapply" >&2; exit 2 ;;
esac
