#!/bin/sh
# Lid-open handler: wake panel cleanly and lock if lid was closed >= 5 minutes.
LONG_CLOSE_SECONDS=300

/home/ravi/.config/sway/resume-fix.sh

if [ -f $XDG_RUNTIME_DIR/graphite-lid-close-ts ]; then
  closed_at=$(cat $XDG_RUNTIME_DIR/graphite-lid-close-ts 2>/dev/null || echo 0)
  rm -f $XDG_RUNTIME_DIR/graphite-lid-close-ts
  now=$(date +%s)
  if [ "$closed_at" -gt 0 ] 2>/dev/null && [ $((now - closed_at)) -ge "$LONG_CLOSE_SECONDS" ]; then
    /home/ravi/.config/sway/lock.sh
  fi
fi
