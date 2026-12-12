#!/bin/sh
# dmon-run.sh <command> <python-fallback> [args...]
# Runs the Rust program when it is installed, else the Python original.
cmd=$1 py=$2
shift 2
case "$cmd" in
  hotspot-toggle) name=dmon-popups chosen=${DMON_POPUPS:-} ;;
  *) name=dmon-daemon chosen=${DMON_DAEMON:-} ;;
esac
for bin in "$chosen" "$HOME/.local/lib/dmon/$name" "/usr/lib/dmon/$name"; do
  [ -n "$bin" ] && [ -x "$bin" ] && exec "$bin" "$cmd" "$@"
done
exec python3 "$py" "$@"
